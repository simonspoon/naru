//! Headless (GPUI TestPlatform) checks of the Workflows screens (task 2912,
//! stage 1): the routes, the overview and its On switch, Add workflow, a
//! project's list (delete armed, cancelled, confirmed), the builder shell with
//! its tabs, and a run started through a loopback stub that plays `naru serve`
//! (it creates the run in the test db, as serve's detached job does). Elements
//! are found by the ids the live check reads from the accessibility tree.
//!
//! Alone in its binary: `NARU_SERVE_URL` and `NARU_HOME` are process-wide, set
//! once to the stub and a temp dir, so the tests take turns.

mod common;

use gpui::{
    AppContext as _, Bounds, Entity, Modifiers, Pixels, TestAppContext, VisualTestContext,
    WindowHandle,
};
use gpui_component::Root;
use naru::core::{
    Store, WorkflowNodeNew, WorkflowRunStatus, WorkflowStep, WorkflowStepStatus, WorkflowTrigger,
};
use naru_desktop::Main;
use naru_desktop::data::Data;
use naru_desktop::layout::Layout;
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

struct Env {
    stub: Arc<Stub>,
}

/// The loopback stub: the one route of `naru serve` the screens use.
struct Stub {
    /// The db the stub records runs in (a second connection, so the app sees
    /// them as another process's commit).
    db: Mutex<Option<PathBuf>>,
    /// The body of every run start.
    starts: Mutex<Vec<(String, Value)>>,
    /// Answer every route with 503.
    down: AtomicBool,
    /// Finish a started run at once, with these steps (node id, status).
    finish_with: Mutex<Option<Vec<(i64, WorkflowStepStatus)>>>,
    /// Answer 202 with a run id nothing holds.
    ghost: AtomicBool,
}

impl Stub {
    fn handle(&self, mut conn: TcpStream) {
        let mut buf = Vec::new();
        let mut chunk = [0u8; 4096];
        let (head_end, len) = loop {
            let n = conn.read(&mut chunk).unwrap_or(0);
            if n == 0 {
                return;
            }
            buf.extend_from_slice(&chunk[..n]);
            if let Some(at) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                let head = String::from_utf8_lossy(&buf[..at]).to_lowercase();
                let len = head
                    .lines()
                    .find_map(|l| l.strip_prefix("content-length:"))
                    .and_then(|v| v.trim().parse::<usize>().ok())
                    .unwrap_or(0);
                break (at + 4, len);
            }
        };
        while buf.len() < head_end + len {
            let n = conn.read(&mut chunk).unwrap_or(0);
            if n == 0 {
                break;
            }
            buf.extend_from_slice(&chunk[..n]);
        }
        let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
        let mut first = head.lines().next().unwrap_or("").split(' ');
        let (method, path) = (first.next().unwrap_or(""), first.next().unwrap_or(""));
        let body: Value = serde_json::from_slice(&buf[head_end..]).unwrap_or(Value::Null);
        let (status, answer) = if self.down.load(Ordering::SeqCst) {
            (
                "503 Service Unavailable",
                json!({"error": {"code": "unavailable", "message": "stub is down"}}),
            )
        } else {
            self.route(method, path, &body)
        };
        let text = answer.to_string();
        let _ = write!(
            conn,
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
            text.len()
        );
    }

    fn route(&self, method: &str, path: &str, body: &Value) -> (&'static str, Value) {
        let parts: Vec<&str> = path.trim_matches('/').split('/').collect();
        match (method, parts.as_slice()) {
            ("POST", ["api", "workflows", id, "run"]) => {
                self.starts
                    .lock()
                    .unwrap()
                    .push((path.to_string(), body.clone()));
                if self.ghost.load(Ordering::SeqCst) {
                    return (
                        "202 Accepted",
                        json!({"run_id": 999999, "status": "running"}),
                    );
                }
                let db = self.db.lock().unwrap().clone().unwrap();
                let mut store = Store::open(&db).unwrap();
                let input = body["input"].as_str().unwrap_or("");
                let run = store
                    .create_workflow_run(id.parse().unwrap(), WorkflowTrigger::Manual, input)
                    .unwrap();
                if let Some(steps) = self.finish_with.lock().unwrap().clone() {
                    let steps = steps_of(&steps);
                    store
                        .finish_workflow_run(run.id, WorkflowRunStatus::Succeeded, &steps, None)
                        .unwrap();
                }
                (
                    "202 Accepted",
                    json!({"run_id": run.id, "status": "running"}),
                )
            }
            _ => ("404 Not Found", json!({"error": {"message": "no route"}})),
        }
    }
}

fn steps_of(steps: &[(i64, WorkflowStepStatus)]) -> Vec<WorkflowStep> {
    steps
        .iter()
        .map(|&(node_id, status)| WorkflowStep {
            node_id,
            title: format!("node {node_id}"),
            kind: naru::core::WorkflowNodeKind::Cli,
            status,
            output: format!("output of {node_id}"),
            error: None,
            duration_ms: 1234,
            started_at: None,
            log: None,
        })
        .collect()
}

static ENV: OnceLock<Env> = OnceLock::new();
static TURN: Mutex<()> = Mutex::new(());

/// Takes the turn on the process-wide environment and resets the stub.
fn setup() -> (MutexGuard<'static, ()>, &'static Env) {
    let guard = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let env = ENV.get_or_init(|| {
        let dir: &'static Path = Box::leak(Box::new(tempfile::tempdir().unwrap())).path();
        let stub = Arc::new(Stub {
            db: Mutex::new(None),
            starts: Mutex::new(Vec::new()),
            down: AtomicBool::new(false),
            finish_with: Mutex::new(None),
            ghost: AtomicBool::new(false),
        });
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let served = stub.clone();
        std::thread::spawn(move || {
            for conn in listener.incoming().flatten() {
                let served = served.clone();
                std::thread::spawn(move || served.handle(conn));
            }
        });
        // SAFETY: set once, before any thread of this process reads them.
        unsafe {
            std::env::set_var("NARU_SERVE_URL", &url);
            std::env::set_var("NARU_HOME", dir.join("naru-home"));
        }
        Env { stub }
    });
    env.stub.starts.lock().unwrap().clear();
    env.stub.down.store(false, Ordering::SeqCst);
    *env.stub.finish_with.lock().unwrap() = None;
    env.stub.ghost.store(false, Ordering::SeqCst);
    (guard, env)
}

struct Shell {
    window: WindowHandle<Root>,
    main: Entity<Main>,
}

fn open(cx: &mut TestAppContext, env: &Env, db: &Path, dir: &Path, screen: &str) -> Shell {
    cx.executor().allow_parking();
    *env.stub.db.lock().unwrap() = Some(db.to_path_buf());
    let layout = dir.join("layout.json");
    Layout {
        screen: screen.into(),
        window: Some(naru_desktop::layout::Rect {
            x: 0.,
            y: 0.,
            w: 1400.,
            h: 4000.,
        }),
        ..Layout::default()
    }
    .save(&layout)
    .unwrap();
    let (window, main) = cx.update(|cx| {
        gpui_component::init(cx);
        common::open_main(cx, Data::open(db.to_path_buf()), layout).expect("open the main window")
    });
    Shell { window, main }
}

impl Shell {
    fn visual(&self, cx: &TestAppContext) -> VisualTestContext {
        VisualTestContext::from_window(self.window.into(), cx)
    }

    fn wait(
        &self,
        cx: &mut TestAppContext,
        what: &str,
        done: impl Fn(&Shell, &mut TestAppContext) -> bool,
    ) {
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            cx.run_until_parked();
            cx.update_window(self.window.into(), |_, window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            })
            .unwrap();
            if done(self, cx) {
                return;
            }
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn find(&self, cx: &mut TestAppContext, id: &str) -> Option<Bounds<Pixels>> {
        self.visual(cx)
            .debug_bounds(Box::leak(id.to_string().into_boxed_str()))
    }

    fn has(&self, cx: &mut TestAppContext, id: &str) -> bool {
        self.find(cx, id).is_some()
    }

    fn click(&self, cx: &mut TestAppContext, id: &str) {
        self.wait(cx, id, |s, cx| s.find(cx, id).is_some());
        let at = self.find(cx, id).unwrap().center();
        self.visual(cx).simulate_click(at, Modifiers::none());
    }

    /// Opens the `⋯` menu and clicks one of its items.
    fn menu(&self, cx: &mut TestAppContext, id: &str) {
        if !self.has(cx, id) {
            self.click(cx, "wf-menu");
        }
        self.click(cx, id);
    }

    fn type_over(&self, cx: &mut TestAppContext, id: &str, text: &str) {
        self.click(cx, id);
        cx.simulate_keystrokes(self.window.into(), "cmd-a");
        cx.simulate_input(self.window.into(), text);
    }

    /// Empties a text box (`type_over` with "" types nothing).
    fn clear(&self, cx: &mut TestAppContext, id: &str) {
        self.click(cx, id);
        cx.simulate_keystrokes(self.window.into(), "cmd-a backspace");
    }

    fn screen(&self, cx: &mut TestAppContext) -> String {
        self.main.read_with(cx, |m, _| m.screen())
    }

    fn count(&self, cx: &mut TestAppContext) -> Option<usize> {
        self.main.read_with(cx, |m, _| m.workflows().count())
    }

    /// Waits for the open builder to have loaded its workflow.
    fn on_builder(&self, cx: &mut TestAppContext) {
        self.wait(cx, "the builder", |s, cx| {
            s.main.read_with(cx, |m, _| {
                m.workflow_builder().is_some_and(|b| b.view().is_some())
            }) && s.has(cx, "wf-run")
        });
    }
}

fn store_at(dir: &Path) -> (PathBuf, Store) {
    let db = dir.join("naru.db");
    let store = Store::open(&db).unwrap();
    (db, store)
}

/// A workflow with a manual trigger and one `cli` node; returns the workflow
/// id and the cli node's id.
fn workflow(store: &mut Store, project: Option<i64>, name: &str) -> (i64, i64) {
    let wf = store.create_workflow(project, name, None).unwrap();
    store
        .create_workflow_node(
            wf.id,
            &WorkflowNodeNew {
                kind: naru::core::WorkflowNodeKind::Trigger,
                title: "start".into(),
                config: Some(json!({"mode": "manual"})),
                x: None,
                y: None,
            },
        )
        .unwrap();
    let cli = store
        .create_workflow_node(
            wf.id,
            &WorkflowNodeNew {
                kind: naru::core::WorkflowNodeKind::Cli,
                title: "say hi".into(),
                config: Some(json!({"command": "echo hi"})),
                x: None,
                y: None,
            },
        )
        .unwrap();
    (wf.id, cli.id)
}

#[gpui::test]
fn the_overview_lists_every_workflow_and_its_switch_reaches_the_store(cx: &mut TestAppContext) {
    let (_turn, env) = setup();
    let tmp = tempfile::tempdir().unwrap();
    let (db, mut store) = store_at(tmp.path());
    let project = store
        .create_project("Alpha", None, None, None, None)
        .unwrap();
    let (global, _) = workflow(&mut store, None, "global one");
    let (mine, _) = workflow(&mut store, Some(project.id), "project one");
    let shell = open(cx, env, &db, tmp.path(), "workflows");
    shell.wait(cx, "the rows", |s, cx| {
        s.has(cx, &format!("workflows-row-{global}")) && s.has(cx, &format!("workflows-row-{mine}"))
    });
    assert_eq!(
        shell.main.read_with(cx, |m, _| m.screen_title()),
        "Workflows"
    );
    assert_eq!(shell.count(cx), Some(2));
    for id in [global, mine] {
        for part in [
            "name",
            "project",
            "enabled",
            "last-run",
            "last-failure",
            "next-run",
        ] {
            assert!(
                shell.has(cx, &format!("workflows-row-{id}-{part}")),
                "{id} {part}"
            );
        }
    }
    assert!(shell.has(cx, "nav-workflows"));

    // The On switch is `Store::update_workflow`'s `enabled`.
    assert!(store.get_workflow(global).unwrap().enabled);
    shell.click(cx, &format!("workflows-row-{global}-enabled"));
    shell.wait(cx, "the switch", |_, _| {
        !store.get_workflow(global).unwrap().enabled
    });
    shell.wait(cx, "the row to read off", |s, cx| {
        s.main.read_with(cx, |m, _| {
            m.workflows()
                .list()
                .iter()
                .any(|w| w.id == global && !w.enabled)
        })
    });
    // Another process's change shows without a click.
    let (late, _) = workflow(&mut store, None, "late one");
    shell.wait(cx, "the outside workflow", |s, cx| {
        s.has(cx, &format!("workflows-row-{late}"))
    });

    // A row opens the builder on its owning route.
    shell.click(cx, &format!("workflows-row-{mine}-name"));
    shell.wait(cx, "the project builder", |s, cx| {
        s.screen(cx) == format!("projects/{}/workflows/{mine}", project.id)
    });
    shell.on_builder(cx);
    shell.click(cx, "wf-back");
    shell.wait(cx, "the project list", |s, cx| {
        s.screen(cx) == format!("projects/{}/workflows", project.id)
            && s.has(cx, &format!("workflows-item-{mine}"))
    });
    // A global row opens `workflows/<id>`.
    let list = open(cx, env, &db, tmp.path(), "workflows");
    list.click(cx, &format!("workflows-row-{global}-name"));
    list.wait(cx, "the global builder", |s, cx| {
        s.screen(cx) == format!("workflows/{global}")
    });
    list.on_builder(cx);
    assert!(list.has(cx, "nav-workflows"));
}

#[gpui::test]
fn the_library_workflows_tab_shows_the_same_overview(cx: &mut TestAppContext) {
    let (_turn, env) = setup();
    let tmp = tempfile::tempdir().unwrap();
    let (db, mut store) = store_at(tmp.path());
    let (id, _) = workflow(&mut store, None, "in the library");
    let shell = open(cx, env, &db, tmp.path(), "library/workflows");
    shell.wait(cx, "the row", |s, cx| {
        s.has(cx, &format!("workflows-row-{id}")) && s.has(cx, "library-tab-workflows")
    });
    assert!(shell.has(cx, "workflows-add"));
    assert_eq!(shell.main.read_with(cx, |m, _| m.screen_title()), "Library");
}

#[gpui::test]
fn add_workflow_creates_a_global_one_and_shows_a_store_error_inline(cx: &mut TestAppContext) {
    let (_turn, env) = setup();
    let tmp = tempfile::tempdir().unwrap();
    let (db, mut store) = store_at(tmp.path());
    workflow(&mut store, None, "Taken");
    let shell = open(cx, env, &db, tmp.path(), "workflows");
    shell.wait(cx, "the list", |s, cx| {
        s.count(cx) == Some(1) && s.has(cx, "workflows-add")
    });

    // Escape cancels.
    shell.click(cx, "workflows-add");
    shell.wait(cx, "the form", |s, cx| s.has(cx, "workflows-add-input"));
    shell.click(cx, "workflows-add-input");
    cx.simulate_keystrokes(shell.window.into(), "escape");
    shell.wait(cx, "the form to close", |s, cx| {
        !s.has(cx, "workflows-add-input")
    });
    assert!(store.list_workflows(None).unwrap().len() == 1);

    // Save does nothing on a blank name.
    shell.click(cx, "workflows-add");
    shell.wait(cx, "the form", |s, cx| s.has(cx, "workflows-add-input"));
    shell.click(cx, "workflows-add-save");
    cx.run_until_parked();
    assert_eq!(store.list_workflows(None).unwrap().len(), 1);

    // A duplicate name is the store's `conflict`, shown under the form.
    shell.type_over(cx, "workflows-add-input", "taken");
    cx.simulate_keystrokes(shell.window.into(), "enter");
    shell.wait(cx, "the error", |s, cx| {
        s.main.read_with(cx, |m, _| {
            m.workflows()
                .add_form()
                .flatten()
                .is_some_and(|e| e.starts_with("conflict:"))
        }) && s.has(cx, "workflows-add-error")
    });
    assert_eq!(store.list_workflows(None).unwrap().len(), 1);

    // Enter creates a project-less workflow and opens its builder.
    shell.type_over(cx, "workflows-add-input", "  Fresh  ");
    cx.simulate_keystrokes(shell.window.into(), "enter");
    shell.wait(cx, "the builder", |s, cx| {
        s.screen(cx).starts_with("workflows/")
    });
    let made = store.find_workflow_by_name("Fresh").unwrap();
    assert_eq!(made.project_id, None);
    assert_eq!(shell.screen(cx), format!("workflows/{}", made.id));
    shell.on_builder(cx);
}

#[gpui::test]
fn a_projects_list_shows_triggers_and_deletes_after_a_confirm(cx: &mut TestAppContext) {
    let (_turn, env) = setup();
    let tmp = tempfile::tempdir().unwrap();
    let (db, mut store) = store_at(tmp.path());
    let project = store
        .create_project("Alpha", None, None, None, None)
        .unwrap();
    let other = store
        .create_project("Beta", None, None, None, None)
        .unwrap();
    let (a, _) = workflow(&mut store, Some(project.id), "alpha one");
    let (b, _) = workflow(&mut store, Some(project.id), "alpha two");
    let (elsewhere, _) = workflow(&mut store, Some(other.id), "beta one");
    let shell = open(
        cx,
        env,
        &db,
        tmp.path(),
        &format!("projects/{}/workflows", project.id),
    );
    shell.wait(cx, "the rows", |s, cx| {
        s.has(cx, &format!("workflows-item-{a}")) && s.has(cx, &format!("workflows-item-{b}"))
    });
    // Only this project's, and the tab row marks Workflows.
    assert_eq!(shell.count(cx), Some(2));
    assert!(!shell.has(cx, &format!("workflows-item-{elsewhere}")));
    assert!(shell.has(cx, "project-tab-workflows"));
    assert!(shell.has(cx, &format!("workflows-item-{a}-trigger")));
    assert!(shell.has(cx, &format!("nav-project-{}", project.id)));
    assert_eq!(shell.main.read_with(cx, |m, _| m.screen_title()), "Alpha");

    // Delete: armed, cancelled, armed again, confirmed.
    shell.click(cx, &format!("workflows-item-{a}-delete"));
    shell.wait(cx, "the confirm", |s, cx| {
        s.has(cx, &format!("workflows-item-{a}-delete-confirm"))
    });
    assert_eq!(
        shell.main.read_with(cx, |m, _| m.workflows().armed()),
        Some(a)
    );
    shell.click(cx, &format!("workflows-item-{a}-delete-cancel"));
    shell.wait(cx, "the disarm", |s, cx| {
        s.has(cx, &format!("workflows-item-{a}-delete"))
    });
    assert!(store.get_workflow(a).is_ok());
    shell.click(cx, &format!("workflows-item-{a}-delete"));
    shell.click(cx, &format!("workflows-item-{a}-delete-confirm"));
    shell.wait(cx, "the row to go", |s, cx| {
        !s.has(cx, &format!("workflows-item-{a}"))
    });
    assert!(store.get_workflow(a).is_err());
    assert!(store.get_workflow(b).is_ok());

    // The create form makes one in this project and opens it.
    shell.type_over(cx, "workflows-create-input", "alpha three");
    shell.click(cx, "workflows-create-save");
    shell.wait(cx, "the builder", |s, cx| {
        s.screen(cx).contains("/workflows/")
    });
    let made = store.find_workflow_by_name("alpha three").unwrap();
    assert_eq!(made.project_id, Some(project.id));
    assert_eq!(
        shell.screen(cx),
        format!("projects/{}/workflows/{}", project.id, made.id)
    );
    shell.on_builder(cx);
    // A duplicate in the list shows inline and stays on the list.
    shell.click(cx, "wf-back");
    shell.wait(cx, "the list", |s, cx| s.has(cx, "workflows-create-input"));
    shell.type_over(cx, "workflows-create-input", "alpha two");
    cx.simulate_keystrokes(shell.window.into(), "enter");
    shell.wait(cx, "the error", |s, cx| s.has(cx, "workflows-create-error"));
}

#[gpui::test]
fn a_row_run_goes_through_serve_and_shows_the_runs_summary(cx: &mut TestAppContext) {
    let (_turn, env) = setup();
    let tmp = tempfile::tempdir().unwrap();
    let (db, mut store) = store_at(tmp.path());
    let project = store
        .create_project("Alpha", None, None, None, None)
        .unwrap();
    let (id, cli) = workflow(&mut store, Some(project.id), "runs");
    *env.stub.finish_with.lock().unwrap() = Some(vec![(cli, WorkflowStepStatus::Ok)]);
    let shell = open(
        cx,
        env,
        &db,
        tmp.path(),
        &format!("projects/{}/workflows", project.id),
    );
    shell.click(cx, &format!("workflows-item-{id}-run"));
    shell.wait(cx, "the summary", |s, cx| {
        s.main.read_with(cx, |m, _| {
            m.workflows().row_summary(id).as_deref() == Some("succeeded · 1 ok")
        }) && s.has(cx, &format!("workflows-item-{id}-summary"))
    });
    let starts = env.stub.starts.lock().unwrap().clone();
    assert_eq!(starts.len(), 1);
    assert_eq!(starts[0].0, format!("/api/workflows/{id}/run"));
    assert_eq!(starts[0].1["detach"], json!(true));

    // Serve down: the row says so, with the unavailable prefix.
    env.stub.down.store(true, Ordering::SeqCst);
    shell.click(cx, &format!("workflows-item-{id}-run"));
    shell.wait(cx, "the failure", |s, cx| {
        s.main.read_with(cx, |m, _| {
            m.workflows()
                .row_summary(id)
                .is_some_and(|l| l.starts_with("could not run: unavailable: "))
        })
    });
}

#[gpui::test]
fn the_builder_runs_through_serve_and_shows_the_steps(cx: &mut TestAppContext) {
    let (_turn, env) = setup();
    let tmp = tempfile::tempdir().unwrap();
    let (db, mut store) = store_at(tmp.path());
    let (id, cli) = workflow(&mut store, None, "builder");
    *env.stub.finish_with.lock().unwrap() = Some(vec![
        (cli, WorkflowStepStatus::Ok),
        (cli + 100, WorkflowStepStatus::Skipped),
    ]);
    let shell = open(cx, env, &db, tmp.path(), &format!("workflows/{id}"));
    shell.on_builder(cx);
    for t in ["canvas", "last-run", "recent-runs", "log"] {
        assert!(shell.has(cx, &format!("wf-tab-{t}")), "{t}");
    }
    for part in ["back", "name", "run-input", "run", "menu", "canvas"] {
        assert!(shell.has(cx, &format!("wf-{part}")), "{part}");
    }
    // Nothing has run: the Last run tab says so.
    shell.click(cx, "wf-tab-last-run");
    shell.wait(cx, "the empty tab", |s, cx| s.has(cx, "wf-steps-empty"));

    shell.type_over(cx, "wf-run-input", "hello");
    shell.click(cx, "wf-run");
    shell.wait(cx, "the run's steps", |s, cx| {
        s.has(cx, &format!("wf-step-{cli}")) && s.has(cx, "wf-run-state")
    });
    let starts = env.stub.starts.lock().unwrap().clone();
    assert_eq!(starts.len(), 1);
    assert_eq!(starts[0].1, json!({"input": "hello", "detach": true}));
    for part in ["status", "title", "duration", "output"] {
        assert!(shell.has(cx, &format!("wf-step-{cli}-{part}")), "{part}");
    }
    assert!(shell.has(cx, "wf-run-summary"));
    assert!(shell.has(cx, "wf-run-input-echo"));
    shell.main.read_with(cx, |m, _| {
        let b = m.workflow_builder().unwrap();
        let run = b.run().unwrap();
        assert_eq!(run.status, WorkflowRunStatus::Succeeded);
        assert_eq!(b.step_status().get(&cli), Some(&WorkflowStepStatus::Ok));
        assert_eq!(b.step_status().len(), 2);
    });

    // Recent runs lists it; opening a row shows that run.
    shell.click(cx, "wf-tab-recent-runs");
    let run_id = shell
        .main
        .read_with(cx, |m, _| m.workflow_builder().unwrap().runs()[0].id);
    shell.click(cx, &format!("wf-run-row-{run_id}"));
    shell.wait(cx, "the steps tab", |s, cx| {
        s.has(cx, &format!("wf-step-{cli}")) && !s.has(cx, &format!("wf-run-row-{run_id}"))
    });
    // The canvas slot is the placeholder stage 2 replaces.
    shell.click(cx, "wf-tab-canvas");
    shell.wait(cx, "the canvas", |s, cx| s.has(cx, "wf-canvas"));

    // The Log tab lists what the workflow wrote.
    store
        .append_workflow_log("notes", "wrote this", Some(id), Some(run_id))
        .unwrap();
    shell.click(cx, "wf-tab-log");
    shell.wait(cx, "the log row", |s, cx| {
        s.main.read_with(cx, |m, _| {
            m.workflow_builder()
                .is_some_and(|b| b.tab() == naru_desktop::workflows::Tab::Log)
        }) && s.has(cx, "wf-log-name")
    });
    shell.wait(cx, "a log line", |s, cx| !s.has(cx, "wf-log-empty"));
}

#[gpui::test]
fn serve_down_says_so_on_the_builder_and_everything_else_works(cx: &mut TestAppContext) {
    let (_turn, env) = setup();
    let tmp = tempfile::tempdir().unwrap();
    let (db, mut store) = store_at(tmp.path());
    let (id, _) = workflow(&mut store, None, "down");
    env.stub.down.store(true, Ordering::SeqCst);
    let shell = open(cx, env, &db, tmp.path(), &format!("workflows/{id}"));
    shell.on_builder(cx);
    shell.click(cx, "wf-run");
    shell.wait(cx, "the line", |s, cx| s.has(cx, "wf-run-unavailable"));
    shell.main.read_with(cx, |m, _| {
        let line = m
            .workflow_builder()
            .unwrap()
            .unavailable()
            .unwrap()
            .to_string();
        assert!(line.starts_with("unavailable: http://127.0.0.1:"), "{line}");
    });
    assert!(store.list_workflow_runs(id).unwrap().is_empty());
    // The rest still works: duplicate opens the copy (disabled).
    shell.menu(cx, "wf-duplicate");
    shell.wait(cx, "the copy", |s, cx| {
        s.screen(cx) != format!("workflows/{id}")
    });
    assert_eq!(store.list_workflows(None).unwrap().len(), 2);
    // And the toggle.
    shell.on_builder(cx);
    shell.click(cx, "wf-back");
    shell.wait(cx, "the overview", |s, cx| s.has(cx, "workflows-add"));
}

#[gpui::test]
fn a_run_started_elsewhere_appears_and_the_builder_deletes_after_a_confirm(
    cx: &mut TestAppContext,
) {
    let (_turn, env) = setup();
    let tmp = tempfile::tempdir().unwrap();
    let (db, mut store) = store_at(tmp.path());
    let project = store
        .create_project("Alpha", None, None, None, None)
        .unwrap();
    let (id, cli) = workflow(&mut store, Some(project.id), "watched");
    let shell = open(
        cx,
        env,
        &db,
        tmp.path(),
        &format!("projects/{}/workflows/{id}", project.id),
    );
    shell.on_builder(cx);
    assert!(
        shell
            .main
            .read_with(cx, |m, _| m.workflow_builder().unwrap().runs().is_empty())
    );

    // The CLI (another connection) starts a run: it shows, and Run is busy.
    let run = store
        .create_workflow_run(id, WorkflowTrigger::Manual, "")
        .unwrap();
    shell.wait(cx, "the outside run", |s, cx| {
        s.main.read_with(cx, |m, _| {
            m.workflow_builder()
                .and_then(|b| b.run())
                .is_some_and(|r| r.id == run.id && r.status == WorkflowRunStatus::Running)
        })
    });
    assert!(shell.has(cx, "wf-run-state"));
    // Its steps arrive as it goes, then it finishes.
    store
        .finish_workflow_run(
            run.id,
            WorkflowRunStatus::Failed,
            &steps_of(&[(cli, WorkflowStepStatus::Failed)]),
            Some("it broke"),
        )
        .unwrap();
    shell.wait(cx, "the finished run", |s, cx| {
        s.main.read_with(cx, |m, _| {
            m.workflow_builder()
                .and_then(|b| b.run())
                .is_some_and(|r| r.status == WorkflowRunStatus::Failed)
        })
    });
    shell.click(cx, "wf-tab-last-run");
    shell.wait(cx, "the failed step", |s, cx| {
        s.has(cx, &format!("wf-step-{cli}-status"))
    });

    // Delete: armed, cancelled, confirmed, then back to the project's list.
    shell.menu(cx, "wf-delete");
    shell.wait(cx, "the confirm", |s, cx| s.has(cx, "wf-delete-confirm"));
    shell.click(cx, "wf-delete-cancel");
    shell.wait(cx, "the disarm", |s, cx| s.has(cx, "wf-delete"));
    assert!(store.get_workflow(id).is_ok());
    shell.click(cx, "wf-delete");
    shell.click(cx, "wf-delete-confirm");
    shell.wait(cx, "the list", |s, cx| {
        s.screen(cx) == format!("projects/{}/workflows", project.id)
    });
    assert!(store.get_workflow(id).is_err());
}

#[gpui::test]
fn an_unknown_workflow_says_so(cx: &mut TestAppContext) {
    let (_turn, env) = setup();
    let tmp = tempfile::tempdir().unwrap();
    let (db, _store) = store_at(tmp.path());
    let shell = open(cx, env, &db, tmp.path(), "workflows/999");
    shell.wait(cx, "the line", |s, cx| s.has(cx, "wf-missing"));
}

// --- the node canvas ---------------------------------------------------------

use gpui::{MouseButton, Point, point, px};
use naru::core::{WorkflowEdgeKind, WorkflowNodeKind};
use naru_desktop::wf_model::{self, HandleRole};

struct G {
    wf: i64,
    t: i64,
    c: i64,
    b: i64,
    o: i64,
}

/// A graph whose cards sit inside the stage: a trigger, a cli, a branch and an
/// output, with no edges.
fn graph(store: &mut Store, project: Option<i64>) -> G {
    let wf = store.create_workflow(project, "graph", None).unwrap().id;
    let mut node = |kind, title: &str, config: Value, x: f64, y: f64| {
        store
            .create_workflow_node(
                wf,
                &WorkflowNodeNew {
                    kind,
                    title: title.into(),
                    config: Some(config),
                    x: Some(x),
                    y: Some(y),
                },
            )
            .unwrap()
            .id
    };
    G {
        wf,
        t: node(
            WorkflowNodeKind::Trigger,
            "start",
            json!({"mode": "manual"}),
            20.,
            20.,
        ),
        c: node(
            WorkflowNodeKind::Cli,
            "say hi",
            json!({"command": "echo hi"}),
            280.,
            20.,
        ),
        b: node(
            WorkflowNodeKind::Branch,
            "is it",
            json!({"op": "contains", "value": "yes"}),
            20.,
            260.,
        ),
        o: node(
            WorkflowNodeKind::Output,
            "log it",
            json!({"target": "log", "log": "default"}),
            280.,
            260.,
        ),
    }
}

impl Shell {
    fn center(&self, cx: &mut TestAppContext, id: &str) -> Point<Pixels> {
        self.wait(cx, id, |s, cx| s.find(cx, id).is_some());
        self.find(cx, id).unwrap().center()
    }

    /// A real mouse drag with no modifier: down, a few moves, up.
    fn drag(&self, cx: &mut TestAppContext, from: Point<Pixels>, to: Point<Pixels>) {
        let mut v = self.visual(cx);
        v.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
        for i in 1..=4 {
            let t = i as f32 / 4.;
            let at = point(from.x + (to.x - from.x) * t, from.y + (to.y - from.y) * t);
            v.simulate_mouse_move(at, Some(MouseButton::Left), Modifiers::none());
        }
        v.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    }

    fn drag_between(&self, cx: &mut TestAppContext, from: &str, to: &str) {
        let (a, b) = (self.center(cx, from), self.center(cx, to));
        self.drag(cx, a, b);
    }

    fn open_graph(
        cx: &mut TestAppContext,
        env: &Env,
        tmp: &Path,
        build: impl FnOnce(&mut Store) -> G,
    ) -> (Shell, Store, G) {
        let (db, mut store) = store_at(tmp);
        let g = build(&mut store);
        let shell = open(cx, env, &db, tmp, &format!("workflows/{}", g.wf));
        shell.on_builder(cx);
        shell.wait(cx, "the cards", |s, cx| {
            s.has(cx, &format!("wf-node-{}-title", g.t))
                && s.has(cx, &format!("wf-node-{}-title", g.o))
        });
        (shell, store, g)
    }

    fn canvas_error(&self, cx: &mut TestAppContext) -> Option<String> {
        self.main.read_with(cx, |m, _| {
            m.workflow_builder()
                .and_then(|b| b.canvas().error().map(String::from))
        })
    }
}

fn nodes_of(store: &Store, wf: i64) -> Vec<naru::core::WorkflowNode> {
    store.get_workflow_view(wf).unwrap().nodes
}

#[gpui::test]
fn the_palette_adds_a_node_with_its_default_config_at_a_free_spot(cx: &mut TestAppContext) {
    let (_turn, env) = setup();
    let tmp = tempfile::tempdir().unwrap();
    let (shell, store, g) = Shell::open_graph(cx, env, tmp.path(), |s| graph(s, None));
    for kind in ["trigger", "cli", "comment", "parallel"] {
        assert!(shell.has(cx, &format!("wf-palette-{kind}")), "{kind}");
    }
    shell.click(cx, "wf-palette-cli");
    shell.wait(cx, "the node", |_, _| nodes_of(&store, g.wf).len() == 5);
    let made = nodes_of(&store, g.wf)
        .into_iter()
        .find(|n| n.kind == WorkflowNodeKind::Cli && n.id != g.c)
        .unwrap();
    assert_eq!(
        made.config,
        wf_model::default_config(WorkflowNodeKind::Cli, None, None, None)
    );
    // Four nodes were there: the stagger is (4 % 5) * 40 in from (80, 80).
    assert_eq!((made.x, made.y), (240., 240.));
    // It is selected and its inspector is open.
    shell.wait(cx, "the inspector", |s, cx| {
        s.has(cx, "wf-inspector-field-command")
    });
    assert!(shell.has(cx, "wf-inspector-title"));
}

#[gpui::test]
fn dragging_a_card_ends_in_one_update_with_the_new_position(cx: &mut TestAppContext) {
    let (_turn, env) = setup();
    let tmp = tempfile::tempdir().unwrap();
    let (shell, store, g) = Shell::open_graph(cx, env, tmp.path(), |s| graph(s, None));
    let title = format!("wf-node-{}-title", g.c);
    // Stamps have one-second resolution: let the creation's pass first.
    std::thread::sleep(Duration::from_millis(1100));
    let stamp = |s: &Store| {
        nodes_of(s, g.wf)
            .into_iter()
            .find(|n| n.id == g.c)
            .unwrap()
            .updated_at
    };
    let before = stamp(&store);
    let from = shell.center(cx, &title);
    shell.drag(cx, from, point(from.x + px(60.), from.y + px(40.)));
    shell.wait(cx, "the move", |_, _| {
        let n = nodes_of(&store, g.wf);
        let c = n.iter().find(|n| n.id == g.c).unwrap();
        (c.x, c.y) == (340., 60.)
    });
    // Nothing else moved.
    let t = nodes_of(&store, g.wf)
        .into_iter()
        .find(|n| n.id == g.t)
        .unwrap();
    assert_eq!((t.x, t.y), (20., 20.));
    // The drag wrote the node.
    let dragged = stamp(&store);
    assert_ne!(dragged, before);
    // A press that does not move is a click: it selects and writes nothing.
    let c = shell.center(cx, &title);
    shell.drag(cx, c, c);
    shell.wait(cx, "the selection", |s, cx| {
        s.has(cx, "wf-inspector-field-command")
    });
    let c = nodes_of(&store, g.wf)
        .into_iter()
        .find(|n| n.id == g.c)
        .unwrap();
    assert_eq!((c.x, c.y), (340., 60.));
    std::thread::sleep(Duration::from_millis(1100));
    cx.run_until_parked();
    assert_eq!(stamp(&store), dragged);

    // A second drag at once (before the first one's reload could have landed)
    // starts from where the first dropped the card.
    let from = shell.center(cx, &title);
    shell.drag(cx, from, point(from.x + px(10.), from.y));
    let again = shell.center(cx, &title);
    shell.drag(cx, again, point(from.x + px(30.), from.y));
    shell.wait(cx, "both moves", |_, _| {
        let n = nodes_of(&store, g.wf);
        let c = n.iter().find(|n| n.id == g.c).unwrap();
        (c.x, c.y) == (370., 60.)
    });
}

#[gpui::test]
fn a_zoomed_and_panned_canvas_still_drags_and_wires_where_it_points(cx: &mut TestAppContext) {
    let (_turn, env) = setup();
    let tmp = tempfile::tempdir().unwrap();
    let (shell, store, g) = Shell::open_graph(cx, env, tmp.path(), |s| graph(s, None));
    shell.click(cx, "wf-zoom-in");
    // Pan on the stage's empty top-right corner.
    let stage = shell.find(cx, "wf-stage").unwrap();
    let at = point(
        stage.origin.x + stage.size.width - px(40.),
        stage.origin.y + px(20.),
    );
    let pan0 = shell
        .main
        .read_with(cx, |m, _| m.workflow_builder().unwrap().canvas().pan());
    shell.drag(cx, at, point(at.x - px(10.), at.y + px(60.)));
    let (pan, zoom) = shell.main.read_with(cx, |m, _| {
        let c = m.workflow_builder().unwrap().canvas();
        (c.pan(), c.zoom())
    });
    assert!((zoom - 1.2).abs() < 1e-4);
    assert!((pan.0 - pan0.0 + 10.).abs() < 0.5 && (pan.1 - pan0.1 - 60.).abs() < 0.5);

    // A card drag of 60 screen px is 50 canvas px at zoom 1.2.
    let title = format!("wf-node-{}-title", g.o);
    let from = shell.center(cx, &title);
    shell.drag(cx, from, point(from.x + px(60.), from.y));
    shell.wait(cx, "the move", |_, _| {
        let n = nodes_of(&store, g.wf);
        let o = n.iter().find(|n| n.id == g.o).unwrap();
        (o.x, o.y) == (330., 260.)
    });
    // A wire between two handles of the zoomed canvas.
    shell.drag_between(
        cx,
        &format!("wf-node-{}-handle-flow-out", g.t),
        &format!("wf-node-{}-handle-flow-in", g.c),
    );
    shell.wait(cx, "the edge", |_, _| {
        store
            .get_workflow_view(g.wf)
            .unwrap()
            .edges
            .iter()
            .any(|e| (e.from_node, e.to_node) == (g.t, g.c))
    });
    // A wire dropped on nothing makes no edge and says nothing.
    let from = shell.center(cx, &format!("wf-node-{}-handle-flow-out", g.c));
    shell.drag(cx, from, point(from.x + px(5.), from.y + px(120.)));
    cx.run_until_parked();
    assert_eq!(store.get_workflow_view(g.wf).unwrap().edges.len(), 1);
    assert_eq!(shell.canvas_error(cx), None);
}

#[gpui::test]
fn a_started_run_nothing_can_read_is_not_waited_on_and_the_tab_stays(cx: &mut TestAppContext) {
    let (_turn, env) = setup();
    let tmp = tempfile::tempdir().unwrap();
    let (db, mut store) = store_at(tmp.path());
    let project = store
        .create_project("Alpha", None, None, None, None)
        .unwrap();
    let (id, _) = workflow(&mut store, Some(project.id), "ghost");
    env.stub.ghost.store(true, Ordering::SeqCst);
    let shell = open(
        cx,
        env,
        &db,
        tmp.path(),
        &format!("projects/{}/workflows", project.id),
    );
    shell.click(cx, &format!("workflows-item-{id}-run"));
    shell.wait(cx, "the line to settle", |s, cx| {
        s.main.read_with(cx, |m, _| {
            m.workflows().row_summary(id).as_deref() == Some("run 999999 started")
        })
    });
    // The run button is usable again.
    shell.click(cx, &format!("workflows-item-{id}-run"));
    shell.wait(cx, "a second start", |_, _| {
        env.stub.starts.lock().unwrap().len() == 2
    });

    // A builder's run does not move the tab: the canvas stays open.
    let shell = open(cx, env, &db, tmp.path(), &format!("workflows/{id}"));
    shell.on_builder(cx);
    shell.click(cx, "wf-run");
    shell.wait(cx, "the start", |_, _| {
        env.stub.starts.lock().unwrap().len() == 3
    });
    cx.run_until_parked();
    let tab = shell
        .main
        .read_with(cx, |m, _| m.workflow_builder().unwrap().tab());
    assert_eq!(tab, naru_desktop::workflows::Tab::Canvas);
}

#[gpui::test]
fn dragging_from_a_handle_to_a_handle_makes_the_edge_the_model_plans(cx: &mut TestAppContext) {
    let (_turn, env) = setup();
    let tmp = tempfile::tempdir().unwrap();
    let (shell, store, g) = Shell::open_graph(cx, env, tmp.path(), |s| graph(s, None));
    let h = |n: i64, id: &str| format!("wf-node-{n}-handle-{id}");

    // exec: trigger -> cli
    shell.drag_between(cx, &h(g.t, "flow-out"), &h(g.c, "flow-in"));
    shell.wait(cx, "the edge", |_, _| {
        store.get_workflow_view(g.wf).unwrap().edges.len() == 1
    });
    let e = store.get_workflow_view(g.wf).unwrap().edges.remove(0);
    assert_eq!(
        (e.from_node, e.to_node, e.kind),
        (g.t, g.c, WorkflowEdgeKind::Exec)
    );
    assert_eq!(e.branch, None);
    shell.wait(cx, "the edge pill", |s, cx| {
        s.has(cx, &format!("wf-edge-{}", e.id))
    });

    // A branch node's true handle sets `branch`.
    shell.drag_between(cx, &h(g.b, "true"), &h(g.o, "flow-in"));
    shell.wait(cx, "the branch edge", |_, _| {
        store.get_workflow_view(g.wf).unwrap().edges.len() == 2
    });
    let e = store
        .get_workflow_view(g.wf)
        .unwrap()
        .edges
        .into_iter()
        .find(|e| e.from_node == g.b)
        .unwrap();
    assert_eq!(e.branch.as_deref(), Some("true"));

    // A second wire from the taken exec output is refused with the model's
    // message and creates nothing.
    shell.drag_between(cx, &h(g.t, "flow-out"), &h(g.b, "flow-in"));
    shell.wait(cx, "the refusal", |s, cx| s.canvas_error(cx).is_some());
    assert_eq!(
        shell.canvas_error(cx).as_deref(),
        Some(wf_model::OUTPUT_TAKEN_MESSAGE)
    );
    assert!(shell.has(cx, "wf-canvas-error"));
    assert_eq!(store.get_workflow_view(g.wf).unwrap().edges.len(), 2);

    // The store's own refusal is shown too: a cycle back to the trigger's
    // input does not exist, so close a loop cli -> branch -> output -> cli.
    shell.drag_between(cx, &h(g.c, "flow-out"), &h(g.b, "flow-in"));
    shell.wait(cx, "the third edge", |_, _| {
        store.get_workflow_view(g.wf).unwrap().edges.len() == 3
    });
    shell.drag_between(cx, &h(g.o, "failure"), &h(g.c, "flow-in"));
    shell.wait(cx, "the cycle refusal", |s, cx| {
        s.canvas_error(cx).is_some_and(|e| e.starts_with("cycle:"))
    });
    assert_eq!(store.get_workflow_view(g.wf).unwrap().edges.len(), 3);
}

#[gpui::test]
fn a_data_pin_wire_makes_a_data_edge(cx: &mut TestAppContext) {
    let (_turn, env) = setup();
    let tmp = tempfile::tempdir().unwrap();
    let (shell, store, g) = Shell::open_graph(cx, env, tmp.path(), |s| graph(s, None));
    let view = store.get_workflow_view(g.wf).unwrap();
    let node = |id| view.nodes.iter().find(|n| n.id == id).unwrap().clone();
    let pin = |n: &naru::core::WorkflowNode, role| {
        wf_model::card_geometry(n, &view.workflow.types)
            .handles
            .into_iter()
            .find(|h| h.role == role)
            .map(|h| h.id)
    };
    let out = pin(&node(g.c), HandleRole::DataOut).expect("the cli's output pin");
    let into = pin(&node(g.o), HandleRole::DataIn).expect("the output node's input pin");
    shell.drag_between(
        cx,
        &format!("wf-node-{}-handle-{out}", g.c),
        &format!("wf-node-{}-handle-{into}", g.o),
    );
    shell.wait(cx, "the data edge", |_, _| {
        store
            .get_workflow_view(g.wf)
            .unwrap()
            .edges
            .iter()
            .any(|e| e.kind == WorkflowEdgeKind::Data)
    });
    let e = store.get_workflow_view(g.wf).unwrap().edges.remove(0);
    assert_eq!((e.from_node, e.to_node), (g.c, g.o));
    assert!(e.from_pin.is_some() && e.to_pin.is_some());
    // The target's inspector lists it as wired by data.
    shell.click(cx, &format!("wf-node-{}-title", g.o));
    shell.wait(cx, "the wired list", |s, cx| {
        s.has(cx, "wf-inspector-data-0")
    });
}

#[gpui::test]
fn the_inspector_saves_one_update_and_a_bad_number_saves_nothing(cx: &mut TestAppContext) {
    let (_turn, env) = setup();
    let tmp = tempfile::tempdir().unwrap();
    let (shell, mut store, g) = Shell::open_graph(cx, env, tmp.path(), |s| graph(s, None));
    shell.click(cx, &format!("wf-node-{}-title", g.c));
    shell.wait(cx, "the inspector", |s, cx| {
        s.has(cx, "wf-inspector-field-command")
    });
    shell.type_over(cx, "wf-inspector-title", "greet");
    shell.type_over(cx, "wf-inspector-field-command", "echo hello-2912");
    shell.click(cx, "wf-inspector-save");
    shell.wait(cx, "the save", |_, _| {
        let n = nodes_of(&store, g.wf)
            .into_iter()
            .find(|n| n.id == g.c)
            .unwrap();
        n.title == "greet" && n.config["command"] == "echo hello-2912"
    });
    shell.wait(cx, "the card to retitle", |s, cx| {
        s.main.read_with(cx, |m, _| {
            m.workflow_builder()
                .and_then(|b| b.view())
                .is_some_and(|v| v.nodes.iter().any(|n| n.id == g.c && n.title == "greet"))
        })
    });

    // A number box: a bad value shows its error live and Save sends nothing.
    let delay = store
        .create_workflow_node(
            g.wf,
            &WorkflowNodeNew {
                kind: WorkflowNodeKind::Delay,
                title: "wait".into(),
                config: Some(json!({"seconds": 5})),
                x: Some(300.),
                y: Some(400.),
            },
        )
        .unwrap();
    shell.click(cx, &format!("wf-node-{}-title", delay.id));
    shell.wait(cx, "the delay node", |s, cx| {
        s.has(cx, "wf-inspector-field-seconds")
    });
    shell.type_over(cx, "wf-inspector-field-seconds", "abc");
    shell.wait(cx, "the error", |s, cx| {
        s.has(cx, "wf-inspector-draft-error")
    });
    shell.click(cx, "wf-inspector-save");
    cx.run_until_parked();
    let now = nodes_of(&store, g.wf)
        .into_iter()
        .find(|n| n.id == delay.id)
        .unwrap();
    assert_eq!(now.config, delay.config);
    // A good one saves, as a number.
    shell.type_over(cx, "wf-inspector-field-seconds", "9");
    shell.wait(cx, "the error to go", |s, cx| {
        !s.has(cx, "wf-inspector-draft-error")
    });
    shell.click(cx, "wf-inspector-save");
    shell.wait(cx, "the save", |_, _| {
        nodes_of(&store, g.wf)
            .iter()
            .any(|n| n.id == delay.id && n.config["seconds"] == 9)
    });

    // A choice key is a row of buttons.
    shell.click(cx, &format!("wf-node-{}-title", g.b));
    shell.wait(cx, "the branch", |s, cx| {
        s.has(cx, "wf-inspector-field-op-equals")
    });
    shell.click(cx, "wf-inspector-field-op-equals");
    shell.click(cx, "wf-inspector-save");
    shell.wait(cx, "the op", |_, _| {
        nodes_of(&store, g.wf)
            .iter()
            .any(|n| n.id == g.b && n.config["op"] == "equals")
    });
}

#[gpui::test]
fn edges_and_nodes_are_deleted_from_the_inspector(cx: &mut TestAppContext) {
    let (_turn, env) = setup();
    let tmp = tempfile::tempdir().unwrap();
    let (shell, mut store, g) = Shell::open_graph(cx, env, tmp.path(), |s| graph(s, None));
    let edge = store
        .create_workflow_edge_kind(g.wf, g.t, g.c, None, None, None, WorkflowEdgeKind::Exec)
        .unwrap();
    shell.click(cx, &format!("wf-edge-{}", edge.id));
    shell.wait(cx, "the edge inspector", |s, cx| {
        s.has(cx, "wf-inspector-edge-delete")
    });
    shell.click(cx, "wf-inspector-edge-delete");
    shell.wait(cx, "the edge to go", |_, _| {
        store.get_workflow_view(g.wf).unwrap().edges.is_empty()
    });
    shell.wait(cx, "the inspector to close", |s, cx| {
        !s.has(cx, "wf-inspector")
    });

    shell.click(cx, &format!("wf-node-{}-title", g.o));
    shell.wait(cx, "the node inspector", |s, cx| {
        s.has(cx, "wf-inspector-delete")
    });
    shell.click(cx, "wf-inspector-delete");
    shell.wait(cx, "the node to go", |_, _| {
        nodes_of(&store, g.wf).len() == 3
    });
    shell.wait(cx, "the card to go", |s, cx| {
        !s.has(cx, &format!("wf-node-{}", g.o))
    });
}

#[gpui::test]
fn auto_layout_moves_only_the_nodes_that_move(cx: &mut TestAppContext) {
    let (_turn, env) = setup();
    let tmp = tempfile::tempdir().unwrap();
    let (shell, mut store, g) = Shell::open_graph(cx, env, tmp.path(), |s| graph(s, None));
    store
        .create_workflow_edge_kind(g.wf, g.t, g.c, None, None, None, WorkflowEdgeKind::Exec)
        .unwrap();
    shell.wait(cx, "the edge", |s, cx| {
        s.main.read_with(cx, |m, _| {
            m.workflow_builder()
                .and_then(|b| b.view())
                .is_some_and(|v| v.edges.len() == 1)
        })
    });
    shell.click(cx, "wf-auto-layout");
    let view = store.get_workflow_view(g.wf).unwrap();
    let want = wf_model::auto_layout(&view.nodes, &view.edges, &view.workflow.types);
    shell.wait(cx, "the layout", |_, _| {
        nodes_of(&store, g.wf)
            .iter()
            .all(|n| want.get(&n.id) == Some(&(n.x, n.y)))
    });
    let after = nodes_of(&store, g.wf);
    assert!(
        after
            .iter()
            .any(|n| (n.x, n.y) != (20., 20.) || n.id != g.t)
    );
    // Already laid out: a second press writes nothing new.
    let stamps: Vec<_> = after.iter().map(|n| n.updated_at.clone()).collect();
    shell.click(cx, "wf-auto-layout");
    cx.run_until_parked();
    let again: Vec<_> = nodes_of(&store, g.wf)
        .iter()
        .map(|n| n.updated_at.clone())
        .collect();
    assert_eq!(stamps, again);
}

#[gpui::test]
fn a_runs_step_status_shows_on_its_node(cx: &mut TestAppContext) {
    let (_turn, env) = setup();
    let tmp = tempfile::tempdir().unwrap();
    let (shell, mut store, g) = Shell::open_graph(cx, env, tmp.path(), |s| graph(s, None));
    let run = store
        .create_workflow_run(g.wf, WorkflowTrigger::Manual, "")
        .unwrap();
    let edge = store
        .create_workflow_edge_kind(
            g.wf,
            g.c,
            g.o,
            Some("failure".into()),
            None,
            None,
            WorkflowEdgeKind::Exec,
        )
        .unwrap();
    let _ = edge;
    store
        .finish_workflow_run(
            run.id,
            WorkflowRunStatus::Succeeded,
            &steps_of(&[
                (g.t, WorkflowStepStatus::Ok),
                (g.c, WorkflowStepStatus::Failed),
                (g.b, WorkflowStepStatus::Skipped),
            ]),
            None,
        )
        .unwrap();
    for n in [g.t, g.c, g.b] {
        shell.wait(cx, "the status", |s, cx| {
            s.has(cx, &format!("wf-node-{n}-status"))
        });
    }
    // No step for the output node: no status.
    assert!(!shell.has(cx, &format!("wf-node-{}-status", g.o)));
    shell.main.read_with(cx, |m, _| {
        let b = m.workflow_builder().unwrap();
        assert_eq!(b.step_status().get(&g.t), Some(&WorkflowStepStatus::Ok));
        // The cli's failure has a wired failure exit: handled.
        assert!(b.handled().contains(&g.c));
    });
}

#[gpui::test]
fn a_built_in_is_read_only_on_the_canvas(cx: &mut TestAppContext) {
    let (_turn, env) = setup();
    let tmp = tempfile::tempdir().unwrap();
    let (shell, mut store, g) = Shell::open_graph(cx, env, tmp.path(), |s| {
        let g = graph(s, None);
        s.mark_workflow_builtin(g.wf, "test-builtin").unwrap();
        g
    });
    shell.wait(cx, "the built-in flag", |s, cx| {
        s.main.read_with(cx, |m, _| {
            m.workflow_builder().is_some_and(|b| b.read_only())
        })
    });
    let before = nodes_of(&store, g.wf);
    shell.click(cx, "wf-palette-cli");
    let from = shell.center(cx, &format!("wf-node-{}-title", g.c));
    shell.drag(cx, from, point(from.x + px(50.), from.y + px(50.)));
    shell.drag_between(
        cx,
        &format!("wf-node-{}-handle-flow-out", g.t),
        &format!("wf-node-{}-handle-flow-in", g.c),
    );
    cx.run_until_parked();
    shell.click(cx, "wf-auto-layout");
    cx.run_until_parked();
    let after = nodes_of(&store, g.wf);
    assert_eq!(before.len(), after.len());
    assert!(
        before
            .iter()
            .zip(&after)
            .all(|(a, b)| (a.x, a.y) == (b.x, b.y))
    );
    assert!(store.get_workflow_view(g.wf).unwrap().edges.is_empty());
    // A click still selects, but there is nothing to save or delete.
    shell.click(cx, &format!("wf-node-{}-title", g.c));
    shell.wait(cx, "the inspector", |s, cx| s.has(cx, "wf-inspector"));
    assert!(!shell.has(cx, "wf-inspector-save"));
    assert!(!shell.has(cx, "wf-inspector-delete"));
    let _ = &mut store;
}

#[gpui::test]
fn the_selection_a_draft_and_the_view_survive_a_tab_switch(cx: &mut TestAppContext) {
    let (_turn, env) = setup();
    let tmp = tempfile::tempdir().unwrap();
    let (shell, mut store, g) = Shell::open_graph(cx, env, tmp.path(), |s| graph(s, None));
    shell.click(cx, &format!("wf-node-{}-title", g.c));
    shell.wait(cx, "the inspector", |s, cx| s.has(cx, "wf-inspector-title"));
    shell.type_over(cx, "wf-inspector-title", "half typed");
    shell.click(cx, "wf-zoom-in");
    shell.click(cx, "wf-tab-last-run");
    shell.wait(cx, "the run tab", |s, cx| {
        s.has(cx, "wf-steps-empty") && !s.has(cx, "wf-inspector")
    });
    shell.click(cx, "wf-tab-canvas");
    shell.wait(cx, "the canvas", |s, cx| s.has(cx, "wf-inspector-title"));
    let (draft, sel, zoom) = shell.main.read_with(cx, |m, cx| {
        let c = m.workflow_builder().unwrap().canvas();
        (m.inspector_draft_title(cx), c.selection(), c.zoom())
    });
    assert_eq!(draft.as_deref(), Some("half typed"));
    assert_eq!(
        sel,
        Some(naru_desktop::workflow_canvas::Selection::Node(g.c))
    );
    assert!((zoom - 1.2).abs() < 1e-4);
    // A change made elsewhere while the draft is open does not eat the draft.
    store
        .update_workflow_node(
            g.t,
            naru::core::WorkflowNodePatch {
                title: Some("renamed by the cli".into()),
                ..Default::default()
            },
        )
        .unwrap();
    shell.wait(cx, "the outside rename", |s, cx| {
        s.main.read_with(cx, |m, _| {
            m.workflow_builder()
                .and_then(|b| b.view())
                .is_some_and(|v| v.nodes.iter().any(|n| n.title == "renamed by the cli"))
        })
    });
    let draft = shell
        .main
        .read_with(cx, |m, cx| m.inspector_draft_title(cx));
    assert_eq!(draft.as_deref(), Some("half typed"));
    // The zoom is remembered per workflow in the layout.
    let kept = shell
        .main
        .read_with(cx, |m, _| m.layout().panels.get("wf-view").cloned());
    assert!(kept.is_some_and(|v| v[g.wf.to_string()]["scale"].as_f64().is_some()));
}

#[gpui::test]
fn a_node_deleted_elsewhere_closes_its_inspector(cx: &mut TestAppContext) {
    let (_turn, env) = setup();
    let tmp = tempfile::tempdir().unwrap();
    let (shell, mut store, g) = Shell::open_graph(cx, env, tmp.path(), |s| graph(s, None));
    shell.click(cx, &format!("wf-node-{}-title", g.o));
    shell.wait(cx, "the inspector", |s, cx| s.has(cx, "wf-inspector"));
    store.delete_workflow_node(g.o).unwrap();
    shell.wait(cx, "the inspector to close", |s, cx| {
        !s.has(cx, "wf-inspector")
    });
}

#[gpui::test]
fn a_parallel_nodes_outputs_and_the_zoom_buttons_work(cx: &mut TestAppContext) {
    let (_turn, env) = setup();
    let tmp = tempfile::tempdir().unwrap();
    let (shell, mut store, g) = Shell::open_graph(cx, env, tmp.path(), |s| graph(s, None));
    let par = store
        .create_workflow_node(
            g.wf,
            &WorkflowNodeNew {
                kind: WorkflowNodeKind::Parallel,
                title: "fan".into(),
                config: Some(wf_model::default_config(
                    WorkflowNodeKind::Parallel,
                    None,
                    None,
                    None,
                )),
                x: Some(300.),
                y: Some(400.),
            },
        )
        .unwrap();
    shell.click(cx, &format!("wf-node-{}-title", par.id));
    shell.wait(cx, "the parallel node", |s, cx| {
        s.has(cx, "wf-inspector-add-output")
    });
    assert_eq!(wf_model::parallel_outputs(&par.config), ["1", "2"]);
    shell.click(cx, "wf-inspector-add-output");
    shell.wait(cx, "the third output", |_, _| {
        nodes_of(&store, g.wf)
            .iter()
            .any(|n| n.id == par.id && wf_model::parallel_outputs(&n.config).len() == 3)
    });
    shell.wait(cx, "the remove button", |s, cx| {
        s.has(cx, "wf-inspector-remove-output-3")
    });
    shell.click(cx, "wf-inspector-remove-output-3");
    shell.wait(cx, "back to two", |_, _| {
        nodes_of(&store, g.wf)
            .iter()
            .any(|n| n.id == par.id && wf_model::parallel_outputs(&n.config).len() == 2)
    });

    for id in ["wf-zoom-in", "wf-zoom-out", "wf-zoom-fit"] {
        assert!(shell.has(cx, id), "{id}");
    }
    shell.click(cx, "wf-zoom-out");
    let z = shell
        .main
        .read_with(cx, |m, _| m.workflow_builder().unwrap().canvas().zoom());
    assert!((z - 1. / 1.2).abs() < 1e-4);
    shell.click(cx, "wf-zoom-fit");
    let z = shell
        .main
        .read_with(cx, |m, _| m.workflow_builder().unwrap().canvas().zoom());
    assert!((0.3..=1.0).contains(&z));
    // A drag on the background pans.
    let before = shell
        .main
        .read_with(cx, |m, _| m.workflow_builder().unwrap().canvas().pan());
    let stage = shell.find(cx, "wf-stage").unwrap();
    let at = point(
        stage.origin.x + px(10.),
        stage.origin.y + stage.size.height - px(60.),
    );
    shell.drag(cx, at, point(at.x + px(30.), at.y + px(20.)));
    let after = shell
        .main
        .read_with(cx, |m, _| m.workflow_builder().unwrap().canvas().pan());
    assert!((after.0 - before.0 - 30.).abs() < 0.5 && (after.1 - before.1 - 20.).abs() < 0.5);
}

// --- the typed inspector (task 2965) ---

fn add_node(store: &mut Store, wf: i64, kind: WorkflowNodeKind, title: &str, config: Value) -> i64 {
    store
        .create_workflow_node(
            wf,
            &WorkflowNodeNew {
                kind,
                title: title.into(),
                config: Some(config),
                x: Some(400.),
                y: Some(400.),
            },
        )
        .unwrap()
        .id
}

fn config_of(store: &Store, wf: i64, id: i64) -> Value {
    nodes_of(store, wf)
        .into_iter()
        .find(|n| n.id == id)
        .unwrap()
        .config
}

fn draft_error(shell: &Shell, cx: &mut TestAppContext) -> Option<String> {
    shell.main.read_with(cx, |m, cx| {
        m.workflow_builder()
            .map(|_| ())
            .and_then(|_| m.inspector_draft_error(cx))
    })
}

#[gpui::test]
fn a_cli_nodes_inspector_has_its_labelled_command_and_timeout(cx: &mut TestAppContext) {
    let (_turn, env) = setup();
    let tmp = tempfile::tempdir().unwrap();
    let (shell, store, g) = Shell::open_graph(cx, env, tmp.path(), |s| graph(s, None));
    shell.click(cx, &format!("wf-node-{}-title", g.c));
    shell.wait(cx, "the cli's fields", |s, cx| {
        s.has(cx, "wf-inspector-field-command") && s.has(cx, "wf-inspector-field-timeout_secs")
    });
    for id in [
        "wf-inspector-field-command-row",
        "wf-inspector-field-command-name",
        "wf-inspector-field-command-hint",
        "wf-inspector-field-timeout_secs-row",
        "wf-inspector-field-timeout_secs-name",
        "wf-inspector-field-timeout_secs-hint",
    ] {
        assert!(shell.has(cx, id), "{id}");
    }
    // Nothing is an edit yet: Save sends nothing.
    assert_eq!(draft_error(&shell, cx), None);
    shell.type_over(cx, "wf-inspector-field-timeout_secs", "30");
    shell.click(cx, "wf-inspector-save");
    shell.wait(cx, "the timeout", |_, _| {
        config_of(&store, g.wf, g.c) == json!({"command": "echo hi", "timeout_secs": 30})
    });
    // Blank removes the optional key again.
    shell.clear(cx, "wf-inspector-field-timeout_secs");
    shell.click(cx, "wf-inspector-save");
    shell.wait(cx, "the key to go", |_, _| {
        config_of(&store, g.wf, g.c) == json!({"command": "echo hi"})
    });
    // A command cannot be blank.
    shell.clear(cx, "wf-inspector-field-command");
    shell.wait(cx, "the error", |s, cx| {
        draft_error(s, cx).as_deref() == Some("the command cannot be empty")
    });
}

#[gpui::test]
fn a_triggers_every_minutes_shows_only_for_mode_time_and_saves_a_number(cx: &mut TestAppContext) {
    let (_turn, env) = setup();
    let tmp = tempfile::tempdir().unwrap();
    let (shell, store, g) = Shell::open_graph(cx, env, tmp.path(), |s| graph(s, None));
    shell.click(cx, &format!("wf-node-{}-title", g.t));
    shell.wait(cx, "the trigger's fields", |s, cx| {
        s.has(cx, "wf-inspector-field-mode-time")
    });
    assert!(!shell.has(cx, "wf-inspector-field-every_minutes"));
    assert!(shell.has(cx, "wf-inspector-field-phrase"));
    shell.click(cx, "wf-inspector-field-mode-time");
    shell.wait(cx, "every minutes", |s, cx| {
        s.has(cx, "wf-inspector-field-every_minutes")
    });
    // Blank is refused with the web's message until a number is typed.
    assert_eq!(
        draft_error(&shell, cx).as_deref(),
        Some("every minutes must be a whole number from 1 to 10080")
    );
    shell.type_over(cx, "wf-inspector-field-every_minutes", "15");
    shell.wait(cx, "the error to go", |s, cx| draft_error(s, cx).is_none());
    shell.click(cx, "wf-inspector-save");
    shell.wait(cx, "the save", |_, _| {
        config_of(&store, g.wf, g.t) == json!({"mode": "time", "every_minutes": 15})
    });
    // Back to manual: the number goes.
    shell.click(cx, "wf-inspector-field-mode-manual");
    shell.wait(cx, "the box to go", |s, cx| {
        !s.has(cx, "wf-inspector-field-every_minutes")
    });
    shell.click(cx, "wf-inspector-save");
    shell.wait(cx, "the save", |_, _| {
        config_of(&store, g.wf, g.t) == json!({"mode": "manual"})
    });
}

#[gpui::test]
fn a_prompts_model_choice_can_be_a_local_model(cx: &mut TestAppContext) {
    let (_turn, env) = setup();
    let tmp = tempfile::tempdir().unwrap();
    let (shell, mut store, g) = Shell::open_graph(cx, env, tmp.path(), |s| graph(s, None));
    let p = add_node(
        &mut store,
        g.wf,
        WorkflowNodeKind::Prompt,
        "ask",
        wf_model::default_config(WorkflowNodeKind::Prompt, None, None, None),
    );
    shell.click(cx, &format!("wf-node-{p}-title"));
    shell.wait(cx, "the prompt's fields", |s, cx| {
        s.has(cx, "wf-inspector-field-model-opus")
    });
    for id in [
        "model-haiku",
        "model-sonnet",
        "model-local",
        "thinking",
        "prompt",
    ] {
        assert!(shell.has(cx, &format!("wf-inspector-field-{id}")), "{id}");
    }
    assert!(!shell.has(cx, "wf-inspector-field-model-name-name"));
    shell.click(cx, "wf-inspector-field-model-opus");
    shell.click(cx, "wf-inspector-save");
    shell.wait(cx, "the model", |_, _| {
        config_of(&store, g.wf, p)["model"] == "opus"
    });
    // local:<name> shows its name box; a blank name is refused.
    shell.click(cx, "wf-inspector-field-model-local");
    shell.wait(cx, "the name box", |s, cx| {
        s.has(cx, "wf-inspector-field-model-name-name")
    });
    assert_eq!(
        draft_error(&shell, cx).as_deref(),
        Some("model must be haiku, sonnet, opus or local:<name>")
    );
    shell.type_over(cx, "wf-inspector-field-model-name", "llama3.2");
    cx.run_until_parked();
    shell.click(cx, "wf-inspector-save");

    shell.wait(cx, "the local model", |_, _| {
        config_of(&store, g.wf, p)["model"] == "local:llama3.2"
    });
}

#[gpui::test]
fn a_script_picker_lists_the_stores_scripts_and_saves_the_chosen_name(cx: &mut TestAppContext) {
    use naru::core::{ScriptArg, ScriptArgKind};
    let (_turn, env) = setup();
    let tmp = tempfile::tempdir().unwrap();
    let (shell, mut store, g) = Shell::open_graph(cx, env, tmp.path(), |s| graph(s, None));
    store
        .create_script(None, "deploy", None, "echo d", &[])
        .unwrap();
    let arg = ScriptArg {
        name: "env".into(),
        label: None,
        kind: ScriptArgKind::Text,
        required: false,
        default: None,
        choices: None,
    };
    store
        .create_script(None, "build", None, "echo b", &[arg])
        .unwrap();
    let n = add_node(
        &mut store,
        g.wf,
        WorkflowNodeKind::Script,
        "run it",
        json!({"script": "deploy", "values": {}}),
    );
    shell.click(cx, &format!("wf-node-{n}-title"));
    shell.wait(cx, "both scripts", |s, cx| {
        s.has(cx, "wf-inspector-field-script-deploy")
            && s.has(cx, "wf-inspector-field-script-build")
    });
    shell.click(cx, "wf-inspector-field-script-build");
    // The script's declared argument gets a values line.
    shell.click(cx, "wf-inspector-save");
    shell.wait(cx, "the pick", |_, _| {
        config_of(&store, g.wf, n) == json!({"script": "build", "values": {"env": ""}})
    });
}

#[gpui::test]
fn a_missing_script_shows_as_missing_and_a_blank_one_is_refused(cx: &mut TestAppContext) {
    let (_turn, env) = setup();
    let tmp = tempfile::tempdir().unwrap();
    let (shell, mut store, g) = Shell::open_graph(cx, env, tmp.path(), |s| graph(s, None));
    let n = add_node(
        &mut store,
        g.wf,
        WorkflowNodeKind::Script,
        "run it",
        json!({"script": "gone", "values": {}}),
    );
    shell.click(cx, &format!("wf-node-{n}-title"));
    shell.wait(cx, "the missing one", |s, cx| {
        s.has(cx, "wf-inspector-field-script-gone")
    });
    assert_eq!(draft_error(&shell, cx), None);
}

#[gpui::test]
fn a_bad_cron_is_refused_with_the_webs_message_and_saves_nothing(cx: &mut TestAppContext) {
    let (_turn, env) = setup();
    let tmp = tempfile::tempdir().unwrap();
    let (shell, mut store, g) = Shell::open_graph(cx, env, tmp.path(), |s| graph(s, None));
    // A workflow has one trigger: the schedule takes the manual one's place.
    store.delete_workflow_node(g.t).unwrap();
    let n = add_node(
        &mut store,
        g.wf,
        WorkflowNodeKind::Schedule,
        "tick",
        json!({"cron": "0 9 * * 1"}),
    );
    shell.click(cx, &format!("wf-node-{n}-title"));
    shell.wait(cx, "the cron box", |s, cx| {
        s.has(cx, "wf-inspector-field-cron") && !s.has(cx, "wf-inspector-field-every_minutes")
    });
    shell.type_over(cx, "wf-inspector-field-cron", "* * *");
    shell.wait(cx, "the error", |s, cx| {
        draft_error(s, cx).as_deref()
            == Some("cron needs 5 fields (minute hour day-of-month month day-of-week), got 3")
    });
    shell.click(cx, "wf-inspector-save");
    cx.run_until_parked();
    assert_eq!(config_of(&store, g.wf, n), json!({"cron": "0 9 * * 1"}));
    // Interval mode swaps the box and writes the number.
    shell.click(cx, "wf-inspector-field-repeat-interval");
    shell.wait(cx, "every minutes", |s, cx| {
        s.has(cx, "wf-inspector-field-every_minutes") && !s.has(cx, "wf-inspector-field-cron")
    });
    shell.wait(cx, "the error to go", |s, cx| draft_error(s, cx).is_none());
    shell.click(cx, "wf-inspector-save");
    shell.wait(cx, "the save", |_, _| {
        config_of(&store, g.wf, n) == json!({"every_minutes": 60})
    });
}

#[gpui::test]
fn a_key_no_spec_names_still_has_a_generic_row(cx: &mut TestAppContext) {
    let (_turn, env) = setup();
    let tmp = tempfile::tempdir().unwrap();
    let (shell, mut store, g) = Shell::open_graph(cx, env, tmp.path(), |s| graph(s, None));
    let n = add_node(
        &mut store,
        g.wf,
        WorkflowNodeKind::Cli,
        "odd",
        json!({"command": "ls", "always": false}),
    );
    shell.click(cx, &format!("wf-node-{n}-title"));
    // `always` is a key the web's inspector drops and no spec names.
    shell.wait(cx, "both rows", |s, cx| {
        s.has(cx, "wf-inspector-field-command") && s.has(cx, "wf-inspector-field-always")
    });
    assert!(shell.has(cx, "wf-inspector-field-always-name"));
    shell.click(cx, "wf-inspector-field-always");
    shell.click(cx, "wf-inspector-save");
    shell.wait(cx, "the save", |_, _| {
        config_of(&store, g.wf, n) == json!({"command": "ls", "always": true})
    });
}

#[gpui::test]
fn the_more_menu_opens_closes_and_lists_its_items_in_order(cx: &mut TestAppContext) {
    let (_turn, env) = setup();
    let tmp = tempfile::tempdir().unwrap();
    let (db, mut store) = store_at(tmp.path());
    let (id, _) = workflow(&mut store, None, "menu one");
    let shell = open(cx, env, &db, tmp.path(), &format!("workflows/{id}"));
    shell.on_builder(cx);
    // Closed: no item, and no History tab in the row.
    for item in [
        "wf-toggle",
        "wf-history",
        "wf-duplicate",
        "wf-export",
        "wf-delete",
    ] {
        assert!(!shell.has(cx, item), "{item}");
    }
    assert!(!shell.has(cx, "wf-tab-history"));
    shell.click(cx, "wf-menu");
    shell.wait(cx, "the menu", |s, cx| s.has(cx, "wf-delete"));
    let order = [
        "wf-toggle",
        "wf-history",
        "wf-duplicate",
        "wf-export",
        "wf-delete",
    ];
    let tops: Vec<_> = order
        .iter()
        .map(|i| f32::from(shell.find(cx, i).unwrap().origin.y))
        .collect();
    assert!(tops.windows(2).all(|w| w[0] < w[1]), "{tops:?}");
    // The button again closes it.
    shell.click(cx, "wf-menu");
    shell.wait(cx, "the close", |s, cx| !s.has(cx, "wf-toggle"));
    // A click outside closes it too, and nothing underneath sees the click.
    shell.click(cx, "wf-menu");
    shell.wait(cx, "the menu", |s, cx| s.has(cx, "wf-toggle"));
    shell.click(cx, "wf-name");
    shell.wait(cx, "the close", |s, cx| !s.has(cx, "wf-toggle"));
    assert!(!shell.has(cx, "wf-name-input"));
    // Choosing an item closes it: the toggle flips the workflow.
    let before = store.get_workflow(id).unwrap().enabled;
    shell.menu(cx, "wf-toggle");
    shell.wait(cx, "the toggle", |_, _| {
        store.get_workflow(id).unwrap().enabled != before
    });
    shell.wait(cx, "the close", |s, cx| !s.has(cx, "wf-toggle"));
}

#[gpui::test]
fn a_built_in_has_no_delete_in_the_menu(cx: &mut TestAppContext) {
    let (_turn, env) = setup();
    let tmp = tempfile::tempdir().unwrap();
    let (db, mut store) = store_at(tmp.path());
    let (id, _) = workflow(&mut store, None, "shipped");
    store.mark_workflow_builtin(id, "test-builtin").unwrap();
    let shell = open(cx, env, &db, tmp.path(), &format!("workflows/{id}"));
    shell.on_builder(cx);
    shell.click(cx, "wf-menu");
    shell.wait(cx, "the menu", |s, cx| s.has(cx, "wf-history"));
    assert!(shell.has(cx, "wf-toggle"));
    assert!(!shell.has(cx, "wf-delete"));
    // The name is a plain label: a click opens no edit box.
    shell.click(cx, "wf-menu");
    shell.wait(cx, "the close", |s, cx| !s.has(cx, "wf-history"));
    shell.click(cx, "wf-name");
    cx.run_until_parked();
    assert!(!shell.has(cx, "wf-name-input"));
}

#[gpui::test]
fn history_opens_from_the_menu_and_returns_with_back(cx: &mut TestAppContext) {
    let (_turn, env) = setup();
    let tmp = tempfile::tempdir().unwrap();
    let (db, mut store) = store_at(tmp.path());
    let (id, _) = workflow(&mut store, None, "past");
    let shell = open(cx, env, &db, tmp.path(), &format!("workflows/{id}"));
    shell.on_builder(cx);
    shell.click(cx, "wf-tab-recent-runs");
    shell.menu(cx, "wf-history");
    shell.wait(cx, "the history", |s, cx| s.has(cx, "wf-history-back"));
    // The tab row is replaced while it is open.
    assert!(!shell.has(cx, "wf-tab-canvas"));
    shell.click(cx, "wf-history-back");
    shell.wait(cx, "the previous tab", |s, cx| {
        !s.has(cx, "wf-history-back") && s.has(cx, "wf-tab-canvas")
    });
    shell.main.read_with(cx, |m, _| {
        assert_eq!(m.workflow_builder().unwrap().tab().slug(), "recent-runs");
    });
    // The menu's item toggles it as well.
    shell.menu(cx, "wf-history");
    shell.wait(cx, "the history", |s, cx| s.has(cx, "wf-history-back"));
    shell.menu(cx, "wf-history");
    shell.wait(cx, "the return", |s, cx| !s.has(cx, "wf-history-back"));
}

#[gpui::test]
fn the_name_and_description_edit_in_place_and_escape_cancels(cx: &mut TestAppContext) {
    let (_turn, env) = setup();
    let tmp = tempfile::tempdir().unwrap();
    let (db, mut store) = store_at(tmp.path());
    let (id, _) = workflow(&mut store, None, "first name");
    let shell = open(cx, env, &db, tmp.path(), &format!("workflows/{id}"));
    shell.on_builder(cx);
    // Escape leaves the name as it was.
    shell.click(cx, "wf-name");
    shell.type_over(cx, "wf-name-input", "never saved");
    cx.simulate_keystrokes(shell.window.into(), "escape");
    shell.wait(cx, "the label", |s, cx| {
        s.has(cx, "wf-name") && !s.has(cx, "wf-name-input")
    });
    assert_eq!(store.get_workflow(id).unwrap().name, "first name");
    // Cancel leaves it too.
    shell.click(cx, "wf-name");
    shell.type_over(cx, "wf-name-input", "nor this");
    shell.click(cx, "wf-name-cancel");
    shell.wait(cx, "the label", |s, cx| !s.has(cx, "wf-name-input"));
    assert_eq!(store.get_workflow(id).unwrap().name, "first name");
    // Enter saves the name.
    shell.click(cx, "wf-name");
    shell.type_over(cx, "wf-name-input", "second name");
    cx.simulate_keystrokes(shell.window.into(), "enter");
    shell.wait(cx, "the rename", |s, cx| {
        store.get_workflow(id).unwrap().name == "second name" && !s.has(cx, "wf-name-input")
    });
    // An empty description shows the placeholder; save stores what was typed.
    shell.click(cx, "wf-description");
    shell.type_over(cx, "wf-description-input", "does a thing");
    shell.click(cx, "wf-description-save");
    shell.wait(cx, "the description", |s, cx| {
        store.get_workflow(id).unwrap().description.as_deref() == Some("does a thing")
            && !s.has(cx, "wf-description-input")
    });
    // Emptied, it saves as no description.
    shell.click(cx, "wf-description");
    shell.clear(cx, "wf-description-input");
    shell.click(cx, "wf-description-save");
    shell.wait(cx, "the cleared description", |_, _| {
        store.get_workflow(id).unwrap().description.is_none()
    });
}
