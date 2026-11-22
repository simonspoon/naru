//! Headless (GPUI TestPlatform) checks of the canvas node editor's web
//! controls (task 2991): the expand / collapse / close buttons and the dialog
//! that keeps the draft, the row editors for a script's values, a decide's
//! options and a switch's cases, and the output panel of a cli or script card
//! in a shown run.
//!
//! Alone in its binary: `NARU_HOME` is process-wide, so the tests take turns.

mod common;

use gpui::{
    AppContext as _, Bounds, Entity, Modifiers, Pixels, TestAppContext, VisualTestContext,
    WindowHandle, point, px,
};
use gpui_component::Root;
use naru::core::{
    Store, WorkflowNodeKind, WorkflowNodeNew, WorkflowRunStatus, WorkflowStep, WorkflowStepStatus,
    WorkflowTrigger,
};
use naru_desktop::Main;
use naru_desktop::data::Data;
use naru_desktop::layout::Layout;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

static HOME: OnceLock<PathBuf> = OnceLock::new();
static TURN: Mutex<()> = Mutex::new(());

/// Takes the turn on the process-wide environment.
fn setup() -> MutexGuard<'static, ()> {
    let guard = TURN.lock().unwrap_or_else(|e| e.into_inner());
    HOME.get_or_init(|| {
        let dir: &'static Path = Box::leak(Box::new(tempfile::tempdir().unwrap())).path();
        // SAFETY: set once, before any thread of this process reads it.
        unsafe { std::env::set_var("NARU_HOME", dir.join("naru-home")) };
        dir.to_path_buf()
    });
    guard
}

struct Shell {
    window: WindowHandle<Root>,
    main: Entity<Main>,
}

fn open(cx: &mut TestAppContext, db: &Path, dir: &Path, screen: &str) -> Shell {
    cx.executor().allow_parking();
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

    fn type_over(&self, cx: &mut TestAppContext, id: &str, text: &str) {
        self.click(cx, id);
        cx.simulate_keystrokes(self.window.into(), "cmd-a");
        cx.simulate_input(self.window.into(), text);
    }

    /// Waits for `id` to be gone (a redraw after the click that removes it).
    fn gone(&self, cx: &mut TestAppContext, id: &str) {
        self.wait(cx, &format!("{id} to go"), |s, cx| !s.has(cx, id));
    }

    fn draft_title(&self, cx: &mut TestAppContext) -> Option<String> {
        self.main.read_with(cx, |m, cx| m.inspector_draft_title(cx))
    }

    fn draft_error(&self, cx: &mut TestAppContext) -> Option<String> {
        self.main.read_with(cx, |m, cx| m.inspector_draft_error(cx))
    }

    /// Opens workflow `wf` and waits for its builder and `ids`' cards.
    fn builder(&self, cx: &mut TestAppContext, ids: &[i64]) {
        self.wait(cx, "the builder", |s, cx| {
            s.main.read_with(cx, |m, _| {
                m.workflow_builder().is_some_and(|b| b.view().is_some())
            }) && s.has(cx, "wf-run")
        });
        for id in ids {
            let title = format!("wf-node-{id}-title");
            self.wait(cx, &title, |s, cx| s.has(cx, &title));
        }
    }

    fn select(&self, cx: &mut TestAppContext, node: i64) {
        self.click(cx, &format!("wf-node-{node}-title"));
        self.wait(cx, "the inspector", |s, cx| s.has(cx, "wf-inspector-title"));
    }
}

fn node(
    store: &mut Store,
    wf: i64,
    kind: WorkflowNodeKind,
    title: &str,
    config: Value,
    x: f64,
    y: f64,
) -> i64 {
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
}

fn config_of(store: &Store, wf: i64, id: i64) -> Value {
    store
        .get_workflow_view(wf)
        .unwrap()
        .nodes
        .into_iter()
        .find(|n| n.id == id)
        .unwrap()
        .config
}

struct Ids {
    wf: i64,
    cli: i64,
    trigger: i64,
}

/// A workflow with a trigger and a cli node, plus whatever `more` adds.
fn open_with(
    cx: &mut TestAppContext,
    tmp: &Path,
    more: impl FnOnce(&mut Store, i64) -> Vec<i64>,
    builtin: bool,
) -> (Shell, Store, Ids, Vec<i64>) {
    let db = tmp.join("naru.db");
    let mut store = Store::open(&db).unwrap();
    let wf = store.create_workflow(None, "editor", None).unwrap().id;
    let trigger = node(
        &mut store,
        wf,
        WorkflowNodeKind::Trigger,
        "start",
        json!({"mode": "manual"}),
        20.,
        20.,
    );
    let cli = node(
        &mut store,
        wf,
        WorkflowNodeKind::Cli,
        "say hi",
        json!({"command": "echo hi"}),
        280.,
        20.,
    );
    let extra = more(&mut store, wf);
    if builtin {
        store.mark_workflow_builtin(wf, "test-builtin").unwrap();
    }
    let shell = open(cx, &db, tmp, &format!("workflows/{wf}"));
    let mut ids = vec![trigger, cli];
    ids.extend(&extra);
    shell.builder(cx, &ids);
    (shell, store, Ids { wf, cli, trigger }, extra)
}

#[gpui::test]
fn expand_collapse_and_close_keep_the_draft(cx: &mut TestAppContext) {
    let _turn = setup();
    let tmp = tempfile::tempdir().unwrap();
    let (shell, store, g, _) = open_with(cx, tmp.path(), |_, _| vec![], false);
    shell.select(cx, g.cli);
    for id in [
        "wf-inspector-expand",
        "wf-inspector-close",
        "wf-inspector-id",
    ] {
        assert!(shell.has(cx, id), "{id}");
    }
    assert!(!shell.has(cx, "wf-inspector-dialog"));
    shell.type_over(cx, "wf-inspector-title", "greet");

    // Expanded: the dialog, its head and foot buttons; the draft is the same.
    shell.click(cx, "wf-inspector-expand");
    shell.wait(cx, "the dialog", |s, cx| s.has(cx, "wf-inspector-dialog"));
    for id in [
        "wf-inspector-collapse",
        "wf-inspector-collapse-foot",
        "wf-inspector-field-command",
        "wf-inspector-pins",
        "wf-inspector-save",
    ] {
        assert!(shell.has(cx, id), "{id}");
    }
    assert!(!shell.has(cx, "wf-inspector-expand"));
    assert_eq!(shell.draft_title(cx).as_deref(), Some("greet"));
    // The long field is edited in the dialog.
    shell.type_over(cx, "wf-inspector-field-command", "echo big");
    shell.click(cx, "wf-inspector-collapse");
    shell.gone(cx, "wf-inspector-dialog");
    assert_eq!(shell.draft_title(cx).as_deref(), Some("greet"));

    // The foot's collapse and the backdrop collapse it too.
    shell.click(cx, "wf-inspector-expand");
    shell.wait(cx, "the dialog", |s, cx| s.has(cx, "wf-inspector-dialog"));
    shell.click(cx, "wf-inspector-collapse-foot");
    shell.gone(cx, "wf-inspector-dialog");
    shell.click(cx, "wf-inspector-expand");
    shell.wait(cx, "the dialog", |s, cx| s.has(cx, "wf-inspector-dialog"));
    let d = shell.find(cx, "wf-inspector-dialog").unwrap();
    let at = point(d.origin.x - px(8.), d.origin.y - px(8.));
    shell.visual(cx).simulate_click(at, Modifiers::none());
    shell.gone(cx, "wf-inspector-dialog");
    assert_eq!(shell.draft_title(cx).as_deref(), Some("greet"));

    // Both edits survived the round trip and save as one update.
    shell.click(cx, "wf-inspector-save");
    shell.wait(cx, "the save", |_, _| {
        config_of(&store, g.wf, g.cli) == json!({"command": "echo big"})
    });

    // A node with no long text says so; Close deselects.
    shell.select(cx, g.trigger);
    shell.click(cx, "wf-inspector-expand");
    shell.wait(cx, "the dialog", |s, cx| s.has(cx, "wf-inspector-dialog"));
    assert!(!shell.has(cx, "wf-inspector-big-label"));
    shell.click(cx, "wf-inspector-collapse");
    shell.gone(cx, "wf-inspector-dialog");
    shell.click(cx, "wf-inspector-close");
    shell.gone(cx, "wf-inspector");
}

#[gpui::test]
fn a_scripts_values_are_rows_with_remove_and_add(cx: &mut TestAppContext) {
    let _turn = setup();
    let tmp = tempfile::tempdir().unwrap();
    let (shell, store, g, extra) = open_with(
        cx,
        tmp.path(),
        |s, wf| {
            vec![node(
                s,
                wf,
                WorkflowNodeKind::Script,
                "run it",
                json!({"script": "gone", "values": {"a": "1", "b": "two"}}),
                540.,
                20.,
            )]
        },
        false,
    );
    let n = extra[0];
    shell.select(cx, n);
    shell.wait(cx, "the rows", |s, cx| {
        s.has(cx, "wf-inspector-field-values-1-value")
    });
    for id in [
        "wf-inspector-field-values-0-name",
        "wf-inspector-field-values-0-remove",
        "wf-inspector-field-values-1-remove",
        "wf-inspector-field-values-add",
    ] {
        assert!(shell.has(cx, id), "{id}");
    }
    // Nothing is an edit yet.
    assert_eq!(shell.draft_error(cx), None);
    shell.click(cx, "wf-inspector-field-values-0-remove");
    shell.gone(cx, "wf-inspector-field-values-1-name");
    shell.type_over(cx, "wf-inspector-field-values-0-value", "2!");
    shell.click(cx, "wf-inspector-field-values-add");
    shell.type_over(cx, "wf-inspector-field-values-1-name", "c");
    shell.type_over(cx, "wf-inspector-field-values-1-value", "3");
    shell.click(cx, "wf-inspector-save");
    shell.wait(cx, "the save", |_, _| {
        config_of(&store, g.wf, n) == json!({"script": "gone", "values": {"b": "2!", "c": "3"}})
    });
}

#[gpui::test]
fn a_decides_options_are_rows_and_fewer_than_two_are_refused(cx: &mut TestAppContext) {
    let _turn = setup();
    let tmp = tempfile::tempdir().unwrap();
    let (shell, store, g, extra) = open_with(
        cx,
        tmp.path(),
        |s, wf| {
            vec![node(
                s,
                wf,
                WorkflowNodeKind::Decide,
                "pick",
                json!({"question": "q?", "options": ["yes", "no"], "threshold": 0.5}),
                540.,
                20.,
            )]
        },
        false,
    );
    let n = extra[0];
    shell.select(cx, n);
    shell.wait(cx, "the options", |s, cx| {
        s.has(cx, "wf-inspector-field-options-1")
    });
    assert_eq!(shell.draft_error(cx), None);
    shell.click(cx, "wf-inspector-field-options-add");
    shell.type_over(cx, "wf-inspector-field-options-2", "maybe");
    shell.click(cx, "wf-inspector-field-options-0-remove");
    shell.gone(cx, "wf-inspector-field-options-2");
    shell.click(cx, "wf-inspector-save");
    shell.wait(cx, "the save", |_, _| {
        config_of(&store, g.wf, n)["options"] == json!(["no", "maybe"])
    });
    shell.click(cx, "wf-inspector-field-options-0-remove");
    shell.wait(cx, "the error", |s, cx| {
        s.draft_error(cx).as_deref() == Some("a decide node needs at least two options")
    });
}

#[gpui::test]
fn a_switchs_cases_are_rows_with_a_read_only_default(cx: &mut TestAppContext) {
    let _turn = setup();
    let tmp = tempfile::tempdir().unwrap();
    let (shell, store, g, extra) = open_with(
        cx,
        tmp.path(),
        |s, wf| {
            vec![node(
                s,
                wf,
                WorkflowNodeKind::Switch,
                "route",
                json!({"op": "equals", "cases": [
                    {"match": "a", "label": "A"}, {"match": "b", "label": "b"}]}),
                540.,
                20.,
            )]
        },
        false,
    );
    let n = extra[0];
    shell.select(cx, n);
    shell.wait(cx, "the cases", |s, cx| {
        s.has(cx, "wf-inspector-field-cases-1-label")
    });
    for id in [
        "wf-inspector-field-cases-0-match",
        "wf-inspector-field-cases-0-remove",
        "wf-inspector-field-cases-add",
        "wf-inspector-field-cases-default",
    ] {
        assert!(shell.has(cx, id), "{id}");
    }
    assert_eq!(shell.draft_error(cx), None);
    shell.click(cx, "wf-inspector-field-cases-add");
    shell.type_over(cx, "wf-inspector-field-cases-2-match", "c");
    shell.click(cx, "wf-inspector-field-cases-0-remove");
    shell.gone(cx, "wf-inspector-field-cases-2-match");
    shell.click(cx, "wf-inspector-save");
    // A blank label takes the match, as the web does.
    shell.wait(cx, "the save", |_, _| {
        config_of(&store, g.wf, n)["cases"]
            == json!([{"match": "b", "label": "b"}, {"match": "c", "label": "c"}])
    });
    shell.click(cx, "wf-inspector-field-cases-0-remove");
    shell.wait(cx, "the error", |s, cx| {
        s.draft_error(cx).as_deref() == Some("a switch node needs at least two cases")
    });
}

#[gpui::test]
fn a_built_in_shows_the_rows_without_remove_or_add(cx: &mut TestAppContext) {
    let _turn = setup();
    let tmp = tempfile::tempdir().unwrap();
    let (shell, _store, _g, extra) = open_with(
        cx,
        tmp.path(),
        |s, wf| {
            vec![node(
                s,
                wf,
                WorkflowNodeKind::Decide,
                "pick",
                json!({"question": "q?", "options": ["yes", "no"], "threshold": 0.5}),
                540.,
                20.,
            )]
        },
        true,
    );
    shell.select(cx, extra[0]);
    shell.wait(cx, "the options", |s, cx| {
        s.has(cx, "wf-inspector-field-options-1")
    });
    assert!(!shell.has(cx, "wf-inspector-field-options-0-remove"));
    assert!(!shell.has(cx, "wf-inspector-field-options-add"));
    assert!(!shell.has(cx, "wf-inspector-save"));
    // The editor's own buttons still work.
    shell.click(cx, "wf-inspector-expand");
    shell.wait(cx, "the dialog", |s, cx| s.has(cx, "wf-inspector-dialog"));
    assert!(shell.has(cx, "wf-inspector-collapse-foot"));
    shell.click(cx, "wf-inspector-collapse-foot");
    shell.gone(cx, "wf-inspector-dialog");
}

fn step(node_id: i64, status: WorkflowStepStatus, log: Option<&str>) -> WorkflowStep {
    WorkflowStep {
        node_id,
        title: format!("node {node_id}"),
        kind: WorkflowNodeKind::Cli,
        status,
        output: String::new(),
        error: None,
        duration_ms: 1,
        started_at: None,
        log: log.map(String::from),
    }
}

#[gpui::test]
fn a_cli_or_script_card_in_a_shown_run_opens_its_output_panel(cx: &mut TestAppContext) {
    let _turn = setup();
    let tmp = tempfile::tempdir().unwrap();
    let (shell, mut store, g, extra) = open_with(
        cx,
        tmp.path(),
        |s, wf| {
            vec![
                node(
                    s,
                    wf,
                    WorkflowNodeKind::Script,
                    "run it",
                    json!({"script": "gone", "values": {}}),
                    20.,
                    260.,
                ),
                node(
                    s,
                    wf,
                    WorkflowNodeKind::Branch,
                    "is it",
                    json!({"op": "contains", "value": "yes"}),
                    540.,
                    20.,
                ),
            ]
        },
        false,
    );
    let (script, branch) = (extra[0], extra[1]);
    // No run yet: no output button.
    assert!(!shell.has(cx, &format!("wf-node-output-{}", g.cli)));
    let run = store
        .create_workflow_run(g.wf, WorkflowTrigger::Manual, "")
        .unwrap();
    store
        .finish_workflow_run(
            run.id,
            WorkflowRunStatus::Succeeded,
            &[
                step(g.trigger, WorkflowStepStatus::Ok, None),
                step(g.cli, WorkflowStepStatus::Ok, Some("hi\nthere")),
                step(script, WorkflowStepStatus::Ok, None),
                step(branch, WorkflowStepStatus::Ok, None),
            ],
            None,
        )
        .unwrap();
    let btn = |n: i64| format!("wf-node-output-{n}");
    shell.wait(cx, "the output buttons", |s, cx| s.has(cx, &btn(g.cli)));
    assert!(shell.has(cx, &btn(script)));
    // Only a cli or script card has one.
    assert!(!shell.has(cx, &btn(branch)));
    assert!(!shell.has(cx, &btn(g.trigger)));

    assert!(!shell.has(cx, "wf-output"));
    shell.click(cx, &btn(g.cli));
    shell.wait(cx, "the panel", |s, cx| s.has(cx, "wf-output"));
    for id in ["wf-output-close", "wf-output-log", "wf-output-status"] {
        assert!(shell.has(cx, id), "{id}");
    }
    // The press opened it without selecting the card.
    assert!(!shell.has(cx, "wf-inspector-title"));
    // One panel at a time: the other card's button swaps it.
    shell.click(cx, &btn(script));
    shell.wait(cx, "the swap", |s, cx| s.has(cx, "wf-output"));
    shell.click(cx, &btn(script));
    shell.gone(cx, "wf-output");
    shell.click(cx, &btn(g.cli));
    shell.wait(cx, "the panel", |s, cx| s.has(cx, "wf-output"));
    shell.click(cx, "wf-output-close");
    shell.gone(cx, "wf-output");
}
