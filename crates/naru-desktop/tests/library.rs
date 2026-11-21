//! Headless (GPUI TestPlatform) checks of the Library screen (task 2911): tab
//! routing (a run's route included), the Claude Code list grouped by kind with
//! built-ins, create / edit / fork of a built-in / delete / agent model /
//! history restore / sync scan and apply, each checked in the db or on disk,
//! and the Scripts tab: create, edit and delete with declared arguments, the
//! generated run form, and a run against a loopback stub that plays `naru
//! serve` (it starts the run, streams its output and takes the stop); task
//! 2964: hook registration (switch, panel, a built-in's fork), adopting an
//! orphan hook, and bundle export / import through the save and open panels.
//! Elements
//! are found by the ids the live check reads from the accessibility tree.
//!
//! Alone in its binary: `HOME` (the sync's user scope), `NARU_HOME` and
//! `NARU_SERVE_URL` are process-wide, set once to a temp dir and the stub, so
//! the tests take turns.

use gpui::{
    AppContext as _, Bounds, Entity, Modifiers, Pixels, TestAppContext, VisualTestContext,
    WindowHandle,
};
use gpui_component::Root;
use naru::core::{
    LibraryKind, LibraryPatch, LibraryScope, ScriptArg, ScriptArgKind, ScriptRunStatus, Store,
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
    dir: tempfile::TempDir,
    stub: Arc<Stub>,
}

/// The loopback stub: the slice of `naru serve` the Scripts tab uses.
struct Stub {
    /// The db the stub records started runs in (a second connection, so the
    /// app sees them as another process's commit).
    db: Mutex<Option<PathBuf>>,
    /// `<METHOD> <path>` of every request.
    log: Mutex<Vec<String>>,
    /// The body of every run start.
    starts: Mutex<Vec<Value>>,
    /// Answer every route with 503.
    down: AtomicBool,
    /// The lines of the run's stream, and whether it may end.
    lines: Mutex<Vec<String>>,
    finish: AtomicBool,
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
        self.log.lock().unwrap().push(format!("{method} {path}"));
        if self.down.load(Ordering::SeqCst) {
            let text =
                json!({"error": {"code": "unavailable", "message": "stub is down"}}).to_string();
            let _ = write!(
                conn,
                "HTTP/1.1 503 Service Unavailable\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
                text.len()
            );
            return;
        }
        if method == "GET" && path.starts_with("/api/script-runs/") && path.ends_with("/stream") {
            return self.stream(conn);
        }
        let (status, answer) = self.route(method, path, &body);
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
            ("POST", ["api", "scripts", id, "run", "detach"]) => {
                self.starts.lock().unwrap().push(body.clone());
                let db = self.db.lock().unwrap().clone().unwrap();
                let mut store = Store::open(&db).unwrap();
                let values = body["values"]
                    .as_object()
                    .map(|o| {
                        o.iter()
                            .map(|(k, v)| (k.clone(), v.as_str().unwrap_or("").to_string()))
                            .collect()
                    })
                    .unwrap_or_default();
                let run = store
                    .create_script_run(id.parse().unwrap(), &values, Some("/stub/cwd"), 1)
                    .unwrap();
                ("201 Created", serde_json::to_value(run).unwrap())
            }
            ("POST", ["api", "script-runs", id, "stop"]) => {
                let db = self.db.lock().unwrap().clone().unwrap();
                let store = Store::open(&db).unwrap();
                let run = store.get_script_run(id.parse().unwrap()).unwrap();
                ("200 OK", serde_json::to_value(run).unwrap())
            }
            _ => ("404 Not Found", json!({"error": {"message": "no route"}})),
        }
    }

    /// NDJSON, replay then follow: every line the test queued, then (once it
    /// lets the run finish) an `exit` event and the end of the body.
    fn stream(&self, mut conn: TcpStream) {
        let _ = write!(
            conn,
            "HTTP/1.1 200 OK\r\nContent-Type: application/x-ndjson\r\nConnection: close\r\n\r\n"
        );
        let mut sent = 0;
        loop {
            let lines: Vec<String> = self.lines.lock().unwrap().clone();
            for line in &lines[sent..] {
                if writeln!(conn, "{line}").is_err() {
                    return;
                }
            }
            sent = lines.len();
            if self.finish.load(Ordering::SeqCst) {
                let _ = writeln!(
                    conn,
                    r#"{{"type":"exit","code":0,"duration_ms":40,"truncated":false}}"#
                );
                return;
            }
            let _ = conn.flush();
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

static ENV: OnceLock<Env> = OnceLock::new();
static TURN: Mutex<()> = Mutex::new(());

/// Takes the turn on the process-wide environment and resets the stub and the
/// temp home.
fn setup() -> (MutexGuard<'static, ()>, &'static Env) {
    let guard = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let env = ENV.get_or_init(|| {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("home")).unwrap();
        let stub = Arc::new(Stub {
            db: Mutex::new(None),
            log: Mutex::new(Vec::new()),
            starts: Mutex::new(Vec::new()),
            down: AtomicBool::new(false),
            lines: Mutex::new(Vec::new()),
            finish: AtomicBool::new(false),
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
            std::env::set_var("HOME", dir.path().join("home"));
            std::env::set_var("NARU_HOME", dir.path().join("naru-home"));
        }
        Env { dir, stub }
    });
    let home = env.dir.path().join("home");
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    env.stub.log.lock().unwrap().clear();
    env.stub.starts.lock().unwrap().clear();
    env.stub.lines.lock().unwrap().clear();
    env.stub.down.store(false, Ordering::SeqCst);
    env.stub.finish.store(false, Ordering::SeqCst);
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
    // Tall: every row of the long list is on screen, so each can be clicked.
    Layout {
        screen: screen.into(),
        window: Some(naru_desktop::layout::Rect {
            x: 0.,
            y: 0.,
            w: 1400.,
            h: 6000.,
        }),
        ..Layout::default()
    }
    .save(&layout)
    .unwrap();
    let (window, main) = cx.update(|cx| {
        gpui_component::init(cx);
        naru_desktop::open_main(cx, Data::open(db.to_path_buf()), layout)
            .expect("open the main window")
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

    /// Replaces what the input `id` holds with `text`.
    fn type_over(&self, cx: &mut TestAppContext, id: &str, text: &str) {
        self.click(cx, id);
        cx.simulate_keystrokes(self.window.into(), "cmd-a");
        if text.is_empty() {
            cx.simulate_keystrokes(self.window.into(), "backspace");
        } else {
            cx.simulate_input(self.window.into(), text);
        }
    }

    fn screen(&self, cx: &mut TestAppContext) -> String {
        self.main.read_with(cx, |m, _| m.screen())
    }

    fn items(&self, cx: &mut TestAppContext) -> usize {
        self.main
            .read_with(cx, |m, _| m.library().count().unwrap_or(0))
    }

    /// Waits for the Claude Code list to hold its rows.
    fn on_items(&self, cx: &mut TestAppContext) {
        self.wait(cx, "the library list", |s, cx| {
            s.items(cx) > 0 && s.has(cx, "library-new")
        });
    }

    /// Waits for the Scripts list to hold `count` scripts.
    fn on_scripts(&self, cx: &mut TestAppContext, count: usize) {
        self.wait(cx, "the scripts list", |s, cx| {
            s.main.read_with(cx, |m, _| m.scripts().count()) == Some(count)
                && s.has(cx, "scripts-new")
        });
    }
}

fn store_at(dir: &Path) -> (PathBuf, Store) {
    let db = dir.join("naru.db");
    let store = Store::open(&db).unwrap();
    (db, store)
}

fn agent(store: &mut Store, name: &str, body: &str) -> i64 {
    store
        .create_library_item(
            LibraryKind::Agent,
            LibraryScope::User,
            None,
            name,
            body,
            None,
            false,
        )
        .unwrap()
        .id
        .unwrap()
}

#[gpui::test]
fn tabs_route_and_the_list_is_grouped_by_kind_with_built_ins(cx: &mut TestAppContext) {
    let (_turn, env) = setup();
    let tmp = tempfile::tempdir().unwrap();
    let (db, mut store) = store_at(tmp.path());
    let mine = agent(&mut store, "my-agent", "---\nname: my-agent\n---\nhi");
    let shell = open(cx, env, &db, tmp.path(), "library");
    shell.on_items(cx);
    assert_eq!(shell.main.read_with(cx, |m, _| m.screen_title()), "Library");
    assert!(shell.has(cx, "library-tab-claude-code"));
    assert!(shell.has(cx, "library-tab-scripts"));
    assert!(shell.has(cx, "library-tab-workflows"));
    // Agents come before skills, and a built-in is badged.
    shell.wait(cx, "the groups", |s, cx| {
        s.has(cx, "library-group-agent") && s.has(cx, "library-group-skill")
    });
    let (agents, skills) = (
        shell.find(cx, "library-group-agent").unwrap(),
        shell.find(cx, "library-group-skill").unwrap(),
    );
    assert!(agents.origin.y < skills.origin.y);
    assert!(shell.has(cx, &format!("library-item-{mine}")));
    assert!(shell.has(cx, "library-item-builtin-recon"));
    assert!(shell.has(cx, "library-item-builtin-recon-badge-builtin"));
    assert!(!shell.has(cx, &format!("library-item-{mine}-badge-builtin")));
    // An unshadowed built-in has no history or delete; a stored row has both.
    assert!(!shell.has(cx, "library-item-builtin-recon-history"));
    assert!(!shell.has(cx, "library-item-builtin-recon-delete"));
    assert!(shell.has(cx, &format!("library-item-{mine}-history")));
    assert!(shell.has(cx, &format!("library-item-{mine}-delete")));

    // Another connection's item shows without a reload.
    let other = agent(&mut store, "other-agent", "x");
    shell.wait(cx, "the outside item", |s, cx| {
        s.has(cx, &format!("library-item-{other}"))
    });

    // The tabs.
    shell.click(cx, "library-tab-scripts");
    shell.wait(cx, "the scripts tab", |s, cx| {
        s.has(cx, "scripts-new") && !s.has(cx, "library-new")
    });
    assert_eq!(shell.screen(cx), "library/scripts");
    shell.click(cx, "library-tab-workflows");
    shell.wait(cx, "the workflows tab", |s, cx| {
        s.screen(cx) == "library/workflows" && !s.has(cx, "scripts-new")
    });
    assert!(!shell.has(cx, "library-new"));
    shell.click(cx, "library-tab-claude-code");
    shell.wait(cx, "the first tab", |s, cx| {
        s.screen(cx) == "library" && s.has(cx, "library-new")
    });
}

#[gpui::test]
fn a_run_route_opens_the_run_page_or_says_there_is_no_such_run(cx: &mut TestAppContext) {
    let (_turn, env) = setup();
    let tmp = tempfile::tempdir().unwrap();
    let (db, mut store) = store_at(tmp.path());
    let script = store
        .create_script(None, "hello", None, "echo hi", &[])
        .unwrap();
    let run = store
        .create_script_run(script.id, &Default::default(), Some("/x"), 1)
        .unwrap();
    env.stub.finish.store(true, Ordering::SeqCst);
    let shell = open(
        cx,
        env,
        &db,
        tmp.path(),
        &format!("library/scripts/runs/{}", run.id),
    );
    shell.wait(cx, "the run page", |s, cx| {
        s.has(cx, "scripts-run") && s.has(cx, "scripts-run-state")
    });
    assert_eq!(
        shell
            .main
            .read_with(cx, |m, _| m.scripts().pane().map(|p| p.0)),
        Some(run.id)
    );
    // The nav row is the Library's whatever the tab.
    assert!(shell.has(cx, "nav-library"));
    shell.click(cx, "scripts-run-back");
    shell.wait(cx, "the list", |s, cx| {
        s.screen(cx) == "library/scripts" && s.has(cx, "scripts-new")
    });

    let missing = open(cx, env, &db, tmp.path(), "library/scripts/runs/999");
    missing.wait(cx, "the missing run", |s, cx| {
        s.has(cx, "scripts-run-missing")
    });
}

#[gpui::test]
fn creating_a_library_item_lands_in_the_db_and_a_bad_draft_says_why(cx: &mut TestAppContext) {
    let (_turn, env) = setup();
    let tmp = tempfile::tempdir().unwrap();
    let (db, store) = store_at(tmp.path());
    let shell = open(cx, env, &db, tmp.path(), "library");
    shell.on_items(cx);

    shell.click(cx, "library-new");
    shell.wait(cx, "the form", |s, cx| s.has(cx, "library-form"));
    // Empty: a name is required, and Save does nothing.
    shell.wait(cx, "the draft error", |s, cx| {
        s.has(cx, "library-draft-error")
    });
    shell.click(cx, "library-save");
    cx.run_until_parked();
    assert!(store.list_library_items(None).unwrap().is_empty());
    // A bad name is refused live.
    shell.type_over(cx, "library-name", "bad/name");
    shell.wait(cx, "the charset error", |s, cx| {
        s.has(cx, "library-draft-error")
    });
    shell.click(cx, "library-save");
    cx.run_until_parked();
    assert!(store.list_library_items(None).unwrap().is_empty());
    // A project scope without a project is another error.
    shell.type_over(cx, "library-name", "greeter");
    shell.click(cx, "library-kind-prompt");
    shell.click(cx, "library-scope-project");
    shell.wait(cx, "the scope error", |s, cx| {
        s.has(cx, "library-draft-error")
    });
    shell.click(cx, "library-scope-user");
    shell.wait(cx, "no error", |s, cx| !s.has(cx, "library-draft-error"));
    // A prompt offers the slash command switch.
    assert!(shell.has(cx, "library-export"));
    shell.click(cx, "library-export");
    shell.type_over(cx, "library-body", "Say hello");
    shell.click(cx, "library-save");
    shell.wait(cx, "the row", |s, cx| !s.has(cx, "library-form"));
    let items = store.list_library_items(None).unwrap();
    assert_eq!(items.len(), 1);
    let item = &items[0];
    assert_eq!(
        (
            item.name.as_str(),
            item.kind,
            item.body.as_str(),
            item.export_command
        ),
        ("greeter", LibraryKind::Prompt, "Say hello", true)
    );
    let id = item.id.unwrap();
    shell.wait(cx, "the new row", |s, cx| {
        s.has(cx, &format!("library-item-{id}-placeholder"))
            && s.has(cx, &format!("library-item-{id}-badge-command"))
    });

    // The same name again is the db's `conflict`, shown under the form and
    // keeping it open.
    shell.click(cx, "library-new");
    shell.click(cx, "library-kind-prompt");
    shell.type_over(cx, "library-name", "greeter");
    shell.click(cx, "library-save");
    shell.wait(cx, "the conflict", |s, cx| s.has(cx, "library-form-error"));
    assert!(shell.has(cx, "library-form"));
    shell.click(cx, "library-cancel");
    shell.wait(cx, "the form closed", |s, cx| !s.has(cx, "library-form"));
    assert_eq!(store.list_library_items(None).unwrap().len(), 1);
}

#[gpui::test]
fn editing_forking_and_deleting_land_in_the_db(cx: &mut TestAppContext) {
    let (_turn, env) = setup();
    let tmp = tempfile::tempdir().unwrap();
    let (db, mut store) = store_at(tmp.path());
    let id = agent(&mut store, "editor", "old body");
    let shell = open(cx, env, &db, tmp.path(), "library");
    shell.on_items(cx);

    // Edit: nothing to save until something changes.
    shell.click(cx, &format!("library-item-{id}-edit"));
    shell.wait(cx, "the form", |s, cx| s.has(cx, "library-form"));
    shell.click(cx, "library-save");
    cx.run_until_parked();
    assert_eq!(store.get_library_item(id).unwrap().body, "old body");
    shell.type_over(cx, "library-body", "new body");
    shell.click(cx, "library-save");
    shell.wait(cx, "saved", |s, cx| !s.has(cx, "library-form"));
    assert_eq!(store.get_library_item(id).unwrap().body, "new body");

    // A built-in forks: a row appears carrying `builtin_id`, the built-in's name.
    assert!(
        store
            .find_library_fork("live-summary-prompt")
            .unwrap()
            .is_none()
    );
    shell.click(cx, "library-item-builtin-live-summary-prompt-edit");
    shell.wait(cx, "the fork form", |s, cx| s.has(cx, "library-form"));
    shell.type_over(cx, "library-body", "my summary");
    shell.click(cx, "library-save");
    shell.wait(cx, "forked", |s, cx| !s.has(cx, "library-form"));
    let fork = store
        .find_library_fork("live-summary-prompt")
        .unwrap()
        .unwrap();
    assert_eq!(
        (fork.name.as_str(), fork.body.as_str(), fork.kind),
        ("live-summary-prompt", "my summary", LibraryKind::Prompt)
    );
    let fork_id = fork.id.unwrap();
    shell.wait(cx, "the fork's row", |s, cx| {
        s.has(cx, &format!("library-item-{fork_id}"))
            && !s.has(cx, "library-item-builtin-live-summary-prompt")
    });

    // Delete is armed first; cancelling keeps it, confirming removes it, and
    // a fork's delete brings the built-in back.
    shell.click(cx, &format!("library-item-{id}-delete"));
    shell.wait(cx, "armed", |s, cx| {
        s.has(cx, &format!("library-item-{id}-delete-confirm"))
    });
    shell.click(cx, &format!("library-item-{id}-delete-cancel"));
    shell.wait(cx, "disarmed", |s, cx| {
        s.has(cx, &format!("library-item-{id}-delete"))
    });
    assert!(store.get_library_item(id).is_ok());
    shell.click(cx, &format!("library-item-{id}-delete"));
    shell.click(cx, &format!("library-item-{id}-delete-confirm"));
    shell.wait(cx, "deleted", |s, cx| {
        !s.has(cx, &format!("library-item-{id}"))
    });
    assert!(store.get_library_item(id).is_err());
    shell.click(cx, &format!("library-item-{fork_id}-delete"));
    shell.click(cx, &format!("library-item-{fork_id}-delete-confirm"));
    shell.wait(cx, "the built-in is back", |s, cx| {
        s.has(cx, "library-item-builtin-live-summary-prompt")
    });
    assert!(
        store
            .find_library_fork("live-summary-prompt")
            .unwrap()
            .is_none()
    );
}

#[gpui::test]
fn an_agents_model_is_set_in_the_body_and_the_file_and_forks_a_built_in(cx: &mut TestAppContext) {
    let (_turn, env) = setup();
    let tmp = tempfile::tempdir().unwrap();
    let (db, mut store) = store_at(tmp.path());
    let id = agent(&mut store, "chooser", "---\nname: chooser\n---\nbody\n");
    let shell = open(cx, env, &db, tmp.path(), "library");
    shell.on_items(cx);

    shell.click(cx, &format!("library-item-{id}-model"));
    shell.click(cx, &format!("library-item-{id}-model-opus"));
    shell.wait(cx, "the model written", |_, _| {
        store
            .get_library_item(id)
            .unwrap()
            .body
            .contains("model: opus")
    });
    let home = PathBuf::from(std::env::var("HOME").unwrap());
    let file = std::fs::read_to_string(home.join(".claude/agents/chooser.md")).unwrap();
    assert!(file.contains("model: opus"), "{file}");
    // Inherit removes the line again.
    shell.click(cx, &format!("library-item-{id}-model"));
    shell.click(cx, &format!("library-item-{id}-model-inherit"));
    shell.wait(cx, "the model removed", |_, _| {
        !store.get_library_item(id).unwrap().body.contains("model:")
    });

    // An unshadowed built-in is forked first, body unchanged, then set.
    assert!(store.find_library_fork("recon").unwrap().is_none());
    shell.click(cx, "library-item-builtin-recon-model");
    shell.click(cx, "library-item-builtin-recon-model-haiku");
    shell.wait(cx, "the fork", |_, _| {
        store
            .find_library_fork("recon")
            .unwrap()
            .is_some_and(|f| f.body.contains("model: haiku"))
    });
}

#[gpui::test]
fn history_lists_versions_and_restore_is_an_ordinary_update(cx: &mut TestAppContext) {
    let (_turn, env) = setup();
    let tmp = tempfile::tempdir().unwrap();
    let (db, mut store) = store_at(tmp.path());
    let id = agent(&mut store, "versioned", "first\n");
    store
        .update_library_item(
            id,
            LibraryPatch {
                body: Some("first\nsecond\n".into()),
                ..Default::default()
            },
        )
        .unwrap();
    let shell = open(cx, env, &db, tmp.path(), "library");
    shell.on_items(cx);

    shell.click(cx, &format!("library-item-{id}-history"));
    let versions = store.list_library_versions(id).unwrap();
    assert_eq!(versions.len(), 2);
    let (newest, oldest) = (versions[0].id, versions[1].id);
    shell.wait(cx, "both versions", |s, cx| {
        s.has(cx, &format!("library-version-{newest}"))
            && s.has(cx, &format!("library-version-{oldest}"))
            && s.has(cx, "library-history-diff")
    });
    // The oldest has no previous version: no diff to show.
    shell.click(cx, &format!("library-version-{oldest}"));
    shell.wait(cx, "no diff for the first", |s, cx| {
        !s.has(cx, "library-history-diff")
    });
    shell.click(cx, "library-history-tab-full");
    shell.wait(cx, "the full text", |s, cx| {
        s.has(cx, "library-history-body")
    });
    shell.click(cx, "library-history-restore");
    shell.wait(cx, "restored", |_, _| {
        store.get_library_item(id).unwrap().body == "first\n"
    });
    // Restoring appended a version rather than rewriting one.
    shell.wait(cx, "a third version", |_, _| {
        store.list_library_versions(id).unwrap().len() == 3
    });
}

#[gpui::test]
fn sync_scans_the_disk_and_applies_each_rows_choice(cx: &mut TestAppContext) {
    let (_turn, env) = setup();
    let tmp = tempfile::tempdir().unwrap();
    let (db, mut store) = store_at(tmp.path());
    agent(&mut store, "mine", "from mesa\n");
    let home = PathBuf::from(std::env::var("HOME").unwrap());
    std::fs::create_dir_all(home.join(".claude/agents")).unwrap();
    std::fs::write(home.join(".claude/agents/ondisk.md"), "from disk\n").unwrap();
    let shell = open(cx, env, &db, tmp.path(), "library");
    shell.on_items(cx);

    shell.click(cx, "library-sync");
    shell.wait(cx, "the scan", |s, cx| {
        s.main
            .read_with(cx, |m, _| m.library().sync_rows().is_some())
            && s.has(cx, "library-sync-summary")
    });
    let rows = shell
        .main
        .read_with(cx, |m, _| m.library().sync_rows().unwrap().to_vec());
    let attention: Vec<_> = rows
        .iter()
        .filter(|r| r.status != naru::core::LibrarySyncStatus::InSync)
        .collect();
    let at = |path: &str| attention.iter().position(|r| r.path == path).unwrap();
    let (mine, ondisk) = (at(".claude/agents/mine.md"), at(".claude/agents/ondisk.md"));
    assert_eq!(
        attention[mine].status,
        naru::core::LibrarySyncStatus::MesaNew
    );
    assert_eq!(
        attention[ondisk].status,
        naru::core::LibrarySyncStatus::DiskNew
    );
    // The new-on-disk file defaults to skip; adopt it.
    shell.click(cx, &format!("library-sync-{ondisk}-disk"));
    shell.click(cx, "library-sync-apply");
    shell.wait(cx, "applied", |s, cx| s.has(cx, "library-sync-result-0"));
    // Mesa's row was written to disk, the file on disk adopted into the db.
    assert_eq!(
        std::fs::read_to_string(home.join(".claude/agents/mine.md")).unwrap(),
        "from mesa\n"
    );
    let adopted = store
        .list_library_items(None)
        .unwrap()
        .into_iter()
        .find(|i| i.name == "ondisk")
        .expect("the file on disk was adopted");
    assert_eq!(adopted.body, "from disk\n");
    // The scan runs again: those two are in sync now.
    shell.wait(cx, "rescanned", |s, cx| {
        s.main.read_with(cx, |m, _| {
            m.library().sync_rows().is_some_and(|rows| {
                rows.iter().all(|r| {
                    !(r.path == ".claude/agents/mine.md"
                        && r.status != naru::core::LibrarySyncStatus::InSync)
                })
            })
        })
    });
    // Skipped rows are reported as skipped, not failed: the first result.
    assert!(shell.has(cx, "library-sync-result-0"));
}

#[gpui::test]
fn a_script_is_created_edited_and_deleted_with_declared_arguments(cx: &mut TestAppContext) {
    let (_turn, env) = setup();
    let tmp = tempfile::tempdir().unwrap();
    let (db, store) = store_at(tmp.path());
    let shell = open(cx, env, &db, tmp.path(), "library/scripts");
    shell.on_scripts(cx, 0);
    assert!(shell.has(cx, "scripts-empty"));

    shell.click(cx, "scripts-new");
    shell.wait(cx, "the form", |s, cx| s.has(cx, "scripts-form"));
    // A name and a body are needed first.
    shell.wait(cx, "the draft error", |s, cx| {
        s.has(cx, "scripts-draft-error")
    });
    shell.type_over(cx, "scripts-name", "deploy");
    shell.type_over(cx, "scripts-body", "echo $1 $2");
    shell.type_over(cx, "scripts-description", "ship it");
    shell.wait(cx, "no error", |s, cx| !s.has(cx, "scripts-draft-error"));
    // An argument needs a name; a choice needs choices.
    shell.click(cx, "scripts-arg-add");
    shell.wait(cx, "the arg error", |s, cx| {
        s.has(cx, "scripts-arg-0-error")
    });
    assert!(shell.has(cx, "scripts-draft-error"));
    shell.type_over(cx, "scripts-arg-0-name", "env");
    shell.click(cx, "scripts-arg-0-kind-choice");
    shell.wait(cx, "the choices box", |s, cx| {
        s.has(cx, "scripts-arg-0-choices")
    });
    shell.type_over(cx, "scripts-arg-0-choices", "dev, prod");
    shell.click(cx, "scripts-arg-0-required");
    shell.click(cx, "scripts-arg-add");
    shell.type_over(cx, "scripts-arg-1-name", "count");
    shell.click(cx, "scripts-arg-1-kind-number");
    shell.type_over(cx, "scripts-arg-1-default", "3");
    shell.wait(cx, "no error", |s, cx| !s.has(cx, "scripts-draft-error"));
    shell.click(cx, "scripts-save");
    shell.on_scripts(cx, 1);
    let script = store.list_scripts(None).unwrap().remove(0);
    assert_eq!(
        (
            script.name.as_str(),
            script.description.as_deref(),
            script.body.as_str()
        ),
        ("deploy", Some("ship it"), "echo $1 $2")
    );
    assert_eq!(
        script.args,
        vec![
            ScriptArg {
                name: "env".into(),
                label: None,
                kind: ScriptArgKind::Choice,
                required: true,
                default: None,
                choices: Some(vec!["dev".into(), "prod".into()]),
            },
            ScriptArg {
                name: "count".into(),
                label: None,
                kind: ScriptArgKind::Number,
                required: false,
                default: Some("3".into()),
                choices: None,
            },
        ]
    );
    let id = script.id;
    shell.wait(cx, "the row", |s, cx| {
        s.has(cx, &format!("scripts-item-{id}-cwd")) && !s.has(cx, "scripts-form")
    });

    // Edit: remove the second argument and change the description.
    shell.click(cx, &format!("scripts-item-{id}-edit"));
    shell.wait(cx, "the edit form", |s, cx| {
        s.has(cx, "scripts-arg-1-remove")
    });
    shell.click(cx, "scripts-arg-1-remove");
    shell.type_over(cx, "scripts-description", "ship it now");
    shell.click(cx, "scripts-save");
    shell.wait(cx, "saved", |_, _| {
        let s = store.get_script(id).unwrap();
        s.args.len() == 1 && s.description.as_deref() == Some("ship it now")
    });

    // Delete is armed first.
    shell.click(cx, &format!("scripts-item-{id}-delete"));
    shell.click(cx, &format!("scripts-item-{id}-delete-confirm"));
    shell.on_scripts(cx, 0);
    assert!(store.get_script(id).is_err());
}

#[gpui::test]
fn a_run_validates_its_values_then_streams_its_output_from_serve(cx: &mut TestAppContext) {
    let (_turn, env) = setup();
    let tmp = tempfile::tempdir().unwrap();
    let (db, mut store) = store_at(tmp.path());
    let args = [
        ScriptArg {
            name: "who".into(),
            label: Some("Who".into()),
            kind: ScriptArgKind::Text,
            required: true,
            default: None,
            choices: None,
        },
        ScriptArg {
            name: "n".into(),
            label: None,
            kind: ScriptArgKind::Number,
            required: false,
            default: None,
            choices: None,
        },
        ScriptArg {
            name: "loud".into(),
            label: None,
            kind: ScriptArgKind::Bool,
            required: false,
            default: None,
            choices: None,
        },
    ];
    let script = store
        .create_script(None, "greet", None, "echo hi $1", &args)
        .unwrap();
    let shell = open(cx, env, &db, tmp.path(), "library/scripts");
    shell.on_scripts(cx, 1);

    shell.click(cx, &format!("scripts-item-{}-run", script.id));
    shell.wait(cx, "the run form", |s, cx| {
        s.has(cx, "scripts-run") && s.has(cx, "scripts-run-arg-who")
    });
    // Required and empty: an error, and Start does nothing.
    assert!(shell.has(cx, "scripts-run-arg-who-error"));
    shell.click(cx, "scripts-run-start");
    cx.run_until_parked();
    assert!(env.stub.starts.lock().unwrap().is_empty());
    // A number that is not one: refused before anything is sent.
    shell.type_over(cx, "scripts-run-arg-who", "world");
    shell.type_over(cx, "scripts-run-arg-n", "abc");
    shell.wait(cx, "the number error", |s, cx| {
        s.has(cx, "scripts-run-arg-n-error")
    });
    shell.click(cx, "scripts-run-start");
    cx.run_until_parked();
    assert!(env.stub.starts.lock().unwrap().is_empty());
    // Fix it; a bool is a switch.
    shell.type_over(cx, "scripts-run-arg-n", "2");
    shell.click(cx, "scripts-run-arg-loud");
    shell.wait(cx, "no errors", |s, cx| {
        !s.has(cx, "scripts-run-arg-n-error") && !s.has(cx, "scripts-run-arg-who-error")
    });
    *env.stub.lines.lock().unwrap() =
        vec![r#"{"type":"line","stream":"stdout","t":5,"text":"hi world"}"#.to_string()];
    shell.click(cx, "scripts-run-start");
    shell.wait(cx, "the run's route", |s, cx| {
        s.screen(cx).starts_with("library/scripts/runs/")
    });
    // What went to serve: the filled values only.
    assert_eq!(
        env.stub.starts.lock().unwrap().clone(),
        vec![json!({"values": {"who": "world", "n": "2", "loud": "true"}})]
    );
    let run_id = store.list_script_runs(None, None).unwrap()[0].id;
    assert_eq!(shell.screen(cx), format!("library/scripts/runs/{run_id}"));
    shell.wait(cx, "the first line", |s, cx| {
        s.has(cx, "scripts-run-line-0")
            && s.main.read_with(cx, |m, _| m.scripts().pane()) == Some((run_id, 1))
    });
    assert!(!shell.has(cx, "scripts-run-line-1"));
    // The run is live: the follow continues with the next line.
    env.stub
        .lines
        .lock()
        .unwrap()
        .push(r#"{"type":"line","stream":"stderr","t":9,"text":"oops"}"#.to_string());
    shell.wait(cx, "the second line", |s, cx| {
        s.has(cx, "scripts-run-line-1")
    });
    // Stop goes to serve.
    shell.click(cx, "scripts-run-stop");
    shell.wait(cx, "the stop", |_, _| {
        env.stub
            .log
            .lock()
            .unwrap()
            .contains(&format!("POST /api/script-runs/{run_id}/stop"))
    });
    // The run ends: serve records it and the stream ends.
    store
        .finish_script_run(run_id, ScriptRunStatus::Finished, Some(0), None, "", false)
        .unwrap();
    env.stub.finish.store(true, Ordering::SeqCst);
    shell.wait(cx, "the record to finish", |s, cx| {
        s.main.read_with(cx, |m, _| {
            m.scripts()
                .runs()
                .iter()
                .any(|r| r.id == run_id && r.status == ScriptRunStatus::Finished)
        })
    });
    // Back at the list the run is a chip that reopens it, replaying the log.
    shell.click(cx, "scripts-run-back");
    shell.wait(cx, "the chip", |s, cx| {
        s.has(cx, &format!("scripts-run-chip-{run_id}"))
    });
    shell.click(cx, &format!("scripts-run-chip-{run_id}"));
    shell.wait(cx, "the replay", |s, cx| {
        s.main.read_with(cx, |m, _| m.scripts().pane()) == Some((run_id, 2))
    });
}

#[gpui::test]
fn serve_being_down_is_an_error_line_and_the_rest_of_the_tab_works(cx: &mut TestAppContext) {
    let (_turn, env) = setup();
    let tmp = tempfile::tempdir().unwrap();
    let (db, mut store) = store_at(tmp.path());
    let script = store
        .create_script(None, "plain", None, "echo hi", &[])
        .unwrap();
    let shell = open(cx, env, &db, tmp.path(), "library/scripts");
    shell.on_scripts(cx, 1);
    env.stub.down.store(true, Ordering::SeqCst);
    shell.click(cx, &format!("scripts-item-{}-run", script.id));
    shell.click(cx, "scripts-run-start");
    shell.wait(cx, "the unavailable line", |s, cx| {
        s.has(cx, "scripts-run-unavailable")
    });
    assert!(store.list_script_runs(None, None).unwrap().is_empty());
    // The list and the authoring form still work.
    shell.click(cx, "scripts-run-back");
    shell.click(cx, "scripts-new");
    shell.wait(cx, "the form", |s, cx| s.has(cx, "scripts-form"));

    // An open run whose stream cannot be reached says so too.
    let run = store
        .create_script_run(script.id, &Default::default(), None, 1)
        .unwrap();
    let again = open(
        cx,
        env,
        &db,
        tmp.path(),
        &format!("library/scripts/runs/{}", run.id),
    );
    again.wait(cx, "the stream error", |s, cx| {
        s.has(cx, "scripts-run-unavailable") && s.has(cx, "scripts-run-state")
    });
}

#[gpui::test]
fn a_draft_survives_a_tab_switch(cx: &mut TestAppContext) {
    let (_turn, env) = setup();
    let tmp = tempfile::tempdir().unwrap();
    let (db, _store) = store_at(tmp.path());
    let shell = open(cx, env, &db, tmp.path(), "library");
    shell.on_items(cx);
    shell.click(cx, "library-new");
    shell.type_over(cx, "library-name", "half-typed");
    shell.click(cx, "library-tab-scripts");
    shell.wait(cx, "scripts", |s, cx| s.has(cx, "scripts-new"));
    shell.click(cx, "library-tab-claude-code");
    shell.wait(cx, "the form is still there", |s, cx| {
        s.has(cx, "library-form")
    });
    assert!(shell.main.read_with(cx, |m, _| m.library().form_open()));
}

// --- hooks and bundles (task 2964) -------------------------------------------

fn hook(store: &mut Store, name: &str, body: &str) -> i64 {
    store
        .create_library_item(
            LibraryKind::Hook,
            LibraryScope::User,
            None,
            name,
            body,
            None,
            false,
        )
        .unwrap()
        .id
        .unwrap()
}

/// The `(event, matcher)` pairs `$HOME/.claude/settings.json` registers.
fn registered(home: &Path) -> Vec<(String, String)> {
    let Ok(raw) = std::fs::read_to_string(home.join(".claude/settings.json")) else {
        return Vec::new();
    };
    let v: Value = serde_json::from_str(&raw).unwrap();
    let mut out = Vec::new();
    for (event, groups) in v["hooks"].as_object().into_iter().flatten() {
        for g in groups.as_array().into_iter().flatten() {
            if !g["hooks"].as_array().is_none_or(Vec::is_empty) {
                out.push((
                    event.clone(),
                    g["matcher"].as_str().unwrap_or("").to_string(),
                ));
            }
        }
    }
    out
}

fn badge(shell: &Shell, cx: &mut TestAppContext, key: &str) -> Option<String> {
    shell.main.read_with(cx, |m, _| {
        m.library()
            .hooks()
            .status(key)
            .map(naru_desktop::library_hooks::hook_badge_label)
    })
}

#[gpui::test]
fn a_hook_registers_by_its_switch_and_its_panel_and_a_built_in_forks(cx: &mut TestAppContext) {
    let (_turn, env) = setup();
    let tmp = tempfile::tempdir().unwrap();
    let (db, mut store) = store_at(tmp.path());
    let id = hook(
        &mut store,
        "guard.sh",
        "#!/bin/sh\n# naru-hook: Stop\necho guard\n",
    );
    let home = PathBuf::from(std::env::var("HOME").unwrap());
    let shell = open(cx, env, &db, tmp.path(), "library");
    shell.on_items(cx);
    let key = format!("id:{id}");
    let row = format!("library-item-{id}");
    shell.wait(cx, "the hook's badge", |s, cx| {
        badge(s, cx, &key).as_deref() == Some("not registered")
            && s.has(cx, &format!("{row}-hook-badge"))
    });

    // The switch registers what the header declares, and takes it off again.
    shell.click(cx, &format!("{row}-hook-switch"));
    shell.wait(cx, "the switch on", |s, cx| {
        badge(s, cx, &key).as_deref() == Some("registered: Stop")
    });
    assert_eq!(registered(&home), [("Stop".to_string(), "*".to_string())]);
    shell.click(cx, &format!("{row}-hook-switch"));
    shell.wait(cx, "the switch off", |s, cx| {
        badge(s, cx, &key).as_deref() == Some("not registered")
    });
    assert!(registered(&home).is_empty());

    // The panel: an event must be chosen; enable with a matcher, then disable.
    shell.click(cx, &format!("{row}-hooks"));
    shell.wait(cx, "the panel", |s, cx| s.has(cx, "library-hooks-panel"));
    assert!(shell.has(cx, "library-hook-none"));
    shell.click(cx, "library-hook-enable");
    assert!(
        registered(&home).is_empty(),
        "no event chosen: nothing written"
    );
    shell.click(cx, "library-hook-event-PreToolUse");
    shell.type_over(cx, "library-hook-matcher", "Bash");
    shell.click(cx, "library-hook-enable");
    shell.wait(cx, "the registration", |s, cx| {
        s.has(cx, "library-hook-reg-0")
    });
    assert_eq!(
        registered(&home),
        [("PreToolUse".to_string(), "Bash".to_string())]
    );
    assert_eq!(
        badge(&shell, cx, &key).as_deref(),
        Some("registered: PreToolUse (Bash)")
    );
    shell.click(cx, "library-hook-reg-0-disable");
    shell.wait(cx, "the registration removed", |s, cx| {
        s.has(cx, "library-hook-none")
    });
    assert!(registered(&home).is_empty());
    shell.click(cx, &format!("{row}-hooks"));
    shell.wait(cx, "the panel closed", |s, cx| {
        !s.has(cx, "library-hooks-panel")
    });

    // `hooks` on an unshadowed built-in forks it and opens on the fork.
    shell.click(cx, "library-item-builtin-stop-notify-hooks");
    shell.wait(cx, "the fork's panel", |s, cx| {
        s.has(cx, "library-hooks-panel")
            && s.main.read_with(cx, |m, _| {
                m.library()
                    .hooks()
                    .panel_key()
                    .is_some_and(|k| k.starts_with("id:"))
            })
    });
    let fork = store
        .list_library_items(None)
        .unwrap()
        .into_iter()
        .find(|i| i.builtin_id.as_deref() == Some("stop-notify"))
        .expect("the built-in was forked");
    assert_eq!(fork.kind, LibraryKind::Hook);
}

#[gpui::test]
fn a_hook_outside_claude_hooks_is_adopted(cx: &mut TestAppContext) {
    let (_turn, env) = setup();
    let tmp = tempfile::tempdir().unwrap();
    let (db, store) = store_at(tmp.path());
    drop(store);
    let home = PathBuf::from(std::env::var("HOME").unwrap());
    std::fs::create_dir_all(home.join(".claude")).unwrap();
    std::fs::create_dir_all(home.join("bin")).unwrap();
    std::fs::write(home.join("bin/warm.sh"), "#!/bin/sh\necho warm\n").unwrap();
    std::fs::write(
        home.join(".claude/settings.json"),
        r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"bash ~/bin/warm.sh --fast"}]}]}}"#,
    )
    .unwrap();
    let shell = open(cx, env, &db, tmp.path(), "library");
    shell.on_items(cx);
    shell.wait(cx, "the orphan", |s, cx| {
        s.has(cx, "library-orphan-0-adopt")
    });
    assert!(shell.has(cx, "library-orphan-0-reg-0"));
    shell.click(cx, "library-orphan-0-adopt");
    shell.wait(cx, "the orphan adopted", |s, cx| {
        !s.has(cx, "library-orphans")
            && s.main.read_with(cx, |m, _| {
                m.library().items().iter().any(|i| i.name == "warm.sh")
            })
    });
    assert!(home.join(".claude/hooks/warm.sh").exists());
    assert!(!home.join("bin/warm.sh").exists());
    let settings = std::fs::read_to_string(home.join(".claude/settings.json")).unwrap();
    assert!(
        settings.contains(".claude/hooks/warm.sh --fast"),
        "{settings}"
    );
}

#[gpui::test]
fn export_writes_the_bundle_and_import_previews_then_applies_each_pick(cx: &mut TestAppContext) {
    let (_turn, env) = setup();
    let tmp = tempfile::tempdir().unwrap();
    let (db, mut store) = store_at(tmp.path());
    let keep = agent(&mut store, "keep", "local keep\n");
    let take = agent(&mut store, "take", "local take\n");
    let shell = open(cx, env, &db, tmp.path(), "library");
    shell.on_items(cx);

    // Export: a save panel, then the file is the bundle.
    let out = tmp.path().join("out.json");
    shell.click(cx, "library-bundle-export");
    shell.wait(cx, "the save panel", |_, cx| cx.did_prompt_for_new_path());
    let to = out.clone();
    cx.simulate_new_path_selection(move |_| Some(to));
    shell.wait(cx, "the export note", |s, cx| {
        s.has(cx, "library-bundle-note")
    });
    let bundle: Value = serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap();
    assert_eq!(bundle["version"], json!(1));
    let names: Vec<&str> = bundle["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["keep", "take"]);

    // A file that is not a bundle says so and opens nothing.
    let bad = tmp.path().join("bad.json");
    std::fs::write(&bad, "nope").unwrap();
    shell.click(cx, "library-bundle-import");
    shell.wait(cx, "the open panel", |_, cx| cx.did_prompt_for_paths());
    let pick = bad.clone();
    cx.simulate_path_prompt_response(move |_| Some(vec![pick]));
    shell.wait(cx, "the parse error", |s, cx| {
        s.has(cx, "library-bundle-error")
    });
    assert!(!shell.has(cx, "library-import-pane"));

    // Two conflicts and a new item: take one, keep the other.
    let file = tmp.path().join("in.json");
    let mut changed = bundle.clone();
    for item in changed["items"].as_array_mut().unwrap() {
        item["body"] = json!("imported\n");
    }
    changed["items"].as_array_mut().unwrap().push(json!({
        "name": "fresh", "kind": "agent", "scope": "user", "body": "new one\n"
    }));
    std::fs::write(&file, changed.to_string()).unwrap();
    shell.click(cx, "library-bundle-import");
    shell.wait(cx, "the open panel", |_, cx| cx.did_prompt_for_paths());
    let pick = file.clone();
    cx.simulate_path_prompt_response(move |_| Some(vec![pick]));
    shell.wait(cx, "the preview", |s, cx| {
        s.has(cx, "library-import-preview")
    });
    let rows = shell.main.read_with(cx, |m, _| {
        m.library().bundle().preview_rows().unwrap().to_vec()
    });
    assert_eq!(
        naru_desktop::library_bundle::summarize_preview(&rows),
        "1 item new, 2 items conflicting."
    );
    let at = |name: &str| rows.iter().position(|r| r.name == name).unwrap();
    assert!(shell.has(cx, &format!("library-import-{}-diff", at("take"))));
    shell.click(cx, &format!("library-import-{}-replace", at("take")));
    shell.click(cx, "library-import-apply");
    shell.wait(cx, "the results", |s, cx| {
        s.has(cx, "library-import-summary")
    });
    let body = |id| store.get_library_item(id).unwrap().body;
    assert_eq!(
        body(keep),
        "local keep\n",
        "an untouched conflict keeps local"
    );
    assert_eq!(body(take), "imported\n");
    let fresh = store
        .list_library_items(None)
        .unwrap()
        .into_iter()
        .find(|i| i.name == "fresh")
        .expect("the new item was created");
    assert_eq!(fresh.body, "new one\n");
    shell.click(cx, "library-import-close");
    shell.wait(cx, "the pane closed", |s, cx| {
        !s.has(cx, "library-import-pane")
    });
}
