//! Headless (GPUI TestPlatform) checks of the Workflows screens' version
//! history, export and import (task 2965): the History tab's revision list,
//! diff, compare and restore (disabled on the newest revision and on a
//! built-in), the export button writing the file the native save panel
//! picked, and `import…` reading the file the native open panel picked. The
//! panels are the platform's: the test platform queues them and the test
//! answers them. Elements are found by the ids the live check reads from the
//! accessibility tree. No `naru serve` stub is needed: nothing here runs a
//! workflow.
//!
//! Alone in its binary: `NARU_HOME` is process-wide, set once, so the tests
//! take turns.

mod common;

use gpui::{
    AppContext as _, Bounds, Entity, Modifiers, Pixels, TestAppContext, VisualTestContext,
    WindowHandle,
};
use gpui_component::Root;
use naru::core::{Store, WorkflowNodeKind, WorkflowNodeNew};
use naru_desktop::Main;
use naru_desktop::data::Data;
use naru_desktop::layout::Layout;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

static INIT: OnceLock<()> = OnceLock::new();
static TURN: Mutex<()> = Mutex::new(());

fn setup() -> MutexGuard<'static, ()> {
    let guard = TURN.lock().unwrap_or_else(|e| e.into_inner());
    INIT.get_or_init(|| {
        let dir: &'static Path = Box::leak(Box::new(tempfile::tempdir().unwrap())).path();
        // SAFETY: set once, before any thread of this process reads it.
        unsafe { std::env::set_var("NARU_HOME", dir.join("naru-home")) };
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

    /// Opens the `⋯` menu and clicks one of its items.
    fn menu(&self, cx: &mut TestAppContext, id: &str) {
        if !self.has(cx, id) {
            self.click(cx, "wf-menu");
        }
        self.click(cx, id);
    }

    fn click(&self, cx: &mut TestAppContext, id: &str) {
        self.wait(cx, id, |s, cx| s.find(cx, id).is_some());
        let at = self.find(cx, id).unwrap().center();
        self.visual(cx).simulate_click(at, Modifiers::none());
    }

    /// Waits for the open builder to have loaded its workflow.
    fn on_builder(&self, cx: &mut TestAppContext) {
        self.wait(cx, "the builder", |s, cx| {
            s.main.read_with(cx, |m, _| {
                m.workflow_builder().is_some_and(|b| b.view().is_some())
            }) && s.has(cx, "wf-run")
        });
    }

    /// Opens the History tab and waits for its revisions.
    fn history(&self, cx: &mut TestAppContext, newest: i64) {
        self.on_builder(cx);
        self.menu(cx, "wf-history");
        self.wait(cx, "the revisions", |s, cx| {
            s.has(cx, &format!("wf-history-rev-{newest}"))
        });
    }

    fn revs(&self, cx: &mut TestAppContext) -> Vec<i64> {
        self.main
            .read_with(cx, |m, _| m.workflow_builder().unwrap().history_revs())
    }
}

fn store_at(dir: &Path) -> (PathBuf, Store) {
    let db = dir.join("naru.db");
    let store = Store::open(&db).unwrap();
    (db, store)
}

fn add_node(
    store: &mut Store,
    wf: i64,
    kind: WorkflowNodeKind,
    title: &str,
    config: serde_json::Value,
) {
    store
        .create_workflow_node(
            wf,
            &WorkflowNodeNew {
                kind,
                title: title.into(),
                config: Some(config),
                x: None,
                y: None,
            },
        )
        .unwrap();
}

/// A workflow with three revisions (each by another author, so the store does
/// not fold them): a trigger; plus a `cli` node; plus a second `cli` node.
fn three_revisions(store: &mut Store, project: Option<i64>, name: &str) -> i64 {
    store.set_actor("first");
    let wf = store.create_workflow(project, name, None).unwrap();
    add_node(
        store,
        wf.id,
        WorkflowNodeKind::Trigger,
        "start",
        json!({"mode": "manual"}),
    );
    store.set_actor("second");
    add_node(
        store,
        wf.id,
        WorkflowNodeKind::Cli,
        "say hi",
        json!({"command": "echo hi"}),
    );
    store.set_actor("third");
    add_node(
        store,
        wf.id,
        WorkflowNodeKind::Cli,
        "say bye",
        json!({"command": "echo bye"}),
    );
    wf.id
}

fn rev_numbers(store: &Store, wf: i64) -> Vec<i64> {
    store
        .list_workflow_revisions(wf)
        .unwrap()
        .iter()
        .map(|r| r.rev)
        .collect()
}

#[gpui::test]
fn history_lists_revisions_diffs_and_compares(cx: &mut TestAppContext) {
    let _turn = setup();
    let tmp = tempfile::tempdir().unwrap();
    let (db, mut store) = store_at(tmp.path());
    let wf = three_revisions(&mut store, None, "History one");
    let stored = rev_numbers(&store, wf);
    assert!(stored.len() >= 3, "{stored:?}");
    let (newest, oldest) = (stored[0], *stored.last().unwrap());
    let shell = open(cx, &db, tmp.path(), &format!("workflows/{wf}"));
    shell.history(cx, newest);
    assert!(shell.has(cx, "wf-history-back"));
    assert_eq!(shell.revs(cx), stored);
    for r in &stored {
        assert!(shell.has(cx, &format!("wf-history-rev-{r}")), "rev {r}");
    }
    // The newest is on show, diffed against the previous one.
    assert!(shell.has(cx, "wf-history-body"));
    assert!(shell.has(cx, "wf-history-versus"));
    assert!(!shell.has(cx, "wf-history-initial"));
    // The oldest has nothing before it: "Initial revision" and its graph.
    shell.click(cx, &format!("wf-history-rev-{oldest}"));
    shell.wait(cx, "the initial revision", |s, cx| {
        s.has(cx, "wf-history-initial")
    });
    assert!(shell.has(cx, "wf-history-body"));
    // Compared with itself's neighbour (the newest) it is a diff again.
    shell.click(cx, &format!("wf-history-compare-{newest}"));
    shell.wait(cx, "the compared diff", |s, cx| {
        !s.has(cx, "wf-history-initial") && s.has(cx, "wf-history-versus")
    });
    // Back to previous; the full view drops the diff header.
    shell.click(cx, "wf-history-compare-previous");
    shell.click(cx, "wf-history-full");
    shell.wait(cx, "the full text", |s, cx| !s.has(cx, "wf-history-versus"));
    assert!(shell.has(cx, "wf-history-body"));
    shell.click(cx, "wf-history-diff");
    // Restore the one before the newest.
    shell.click(cx, &format!("wf-history-rev-{}", stored[1]));
    shell.click(cx, "wf-history-restore");
    shell.click(cx, "wf-history-confirm");
    shell.wait(cx, "the restore", |s, cx| s.has(cx, "wf-history-note"));
    let after = rev_numbers(&store, wf);
    assert_eq!(after.len(), stored.len() + 1);
    shell.wait(cx, "the new newest", |s, cx| {
        s.revs(cx).first() == Some(&after[0])
    });
    // The restored revision equals the one it came from: comparing the two
    // reads "No differences."
    shell.click(cx, &format!("wf-history-compare-{}", stored[1]));
    shell.wait(cx, "no differences", |s, cx| {
        s.has(cx, "wf-history-unchanged") && !s.has(cx, "wf-history-body")
    });
}

#[gpui::test]
fn restore_writes_a_restore_revision_and_the_graph_changes(cx: &mut TestAppContext) {
    let _turn = setup();
    let tmp = tempfile::tempdir().unwrap();
    let (db, mut store) = store_at(tmp.path());
    let wf = three_revisions(&mut store, None, "Restore me");
    let stored = store.list_workflow_revisions(wf).unwrap();
    let nodes_now = store.get_workflow_view(wf).unwrap().nodes.len();
    let target = stored
        .iter()
        .find(|r| r.snapshot.nodes.len() == nodes_now - 1)
        .expect("a revision with one node fewer")
        .rev;
    let newest = stored[0].rev;
    let shell = open(cx, &db, tmp.path(), &format!("workflows/{wf}"));
    shell.history(cx, newest);

    // Restore is disabled on the newest revision: the click opens no confirm.
    shell.click(cx, "wf-history-restore");
    cx.run_until_parked();
    assert!(!shell.has(cx, "wf-history-confirm"));

    // Pick an older one; confirm shows, cancel backs out, confirm restores.
    shell.click(cx, &format!("wf-history-rev-{target}"));
    shell.click(cx, "wf-history-restore");
    shell.wait(cx, "the confirm", |s, cx| s.has(cx, "wf-history-confirm"));
    shell.click(cx, "wf-history-cancel");
    shell.wait(cx, "the confirm to go", |s, cx| {
        !s.has(cx, "wf-history-confirm") && s.has(cx, "wf-history-restore")
    });
    assert_eq!(
        store.list_workflow_revisions(wf).unwrap().len(),
        stored.len()
    );
    shell.click(cx, "wf-history-restore");
    shell.click(cx, "wf-history-confirm");
    shell.wait(cx, "the note", |s, cx| s.has(cx, "wf-history-note"));
    let after = store.list_workflow_revisions(wf).unwrap();
    assert_eq!(after.len(), stored.len() + 1);
    assert_eq!(after[0].reason, format!("restore of {target}"));
    assert_eq!(
        store.get_workflow_view(wf).unwrap().nodes.len(),
        nodes_now - 1
    );
    // The builder's graph reloaded to the restored one.
    shell.wait(cx, "the graph reload", |s, cx| {
        s.main.read_with(cx, |m, _| {
            m.workflow_builder()
                .and_then(|b| b.view().map(|v| v.nodes.len()))
                == Some(nodes_now - 1)
        })
    });
    assert!(!shell.has(cx, "wf-history-confirm"));
}

#[gpui::test]
fn a_builtin_workflows_revisions_are_readable_but_not_restorable(cx: &mut TestAppContext) {
    let _turn = setup();
    let tmp = tempfile::tempdir().unwrap();
    let (db, mut store) = store_at(tmp.path());
    let wf = three_revisions(&mut store, None, "Shipped");
    store.mark_workflow_builtin(wf, "test-builtin").unwrap();
    let stored = rev_numbers(&store, wf);
    let shell = open(cx, &db, tmp.path(), &format!("workflows/{wf}"));
    shell.history(cx, stored[0]);
    shell.click(cx, &format!("wf-history-rev-{}", stored[1]));
    shell.wait(cx, "the diff", |s, cx| s.has(cx, "wf-history-versus"));
    shell.click(cx, "wf-history-restore");
    cx.run_until_parked();
    assert!(!shell.has(cx, "wf-history-confirm"));
    assert_eq!(rev_numbers(&store, wf).len(), stored.len());
}

/// Writes `store`'s export of `wf` to `path`; returns its JSON.
fn export_file(store: &Store, wf: i64, path: &Path) -> serde_json::Value {
    let doc = serde_json::to_value(store.export_workflow(wf).unwrap()).unwrap();
    std::fs::write(path, serde_json::to_string_pretty(&doc).unwrap()).unwrap();
    doc
}

#[gpui::test]
fn export_writes_the_picked_file_and_import_round_trips_it(cx: &mut TestAppContext) {
    let _turn = setup();
    let tmp = tempfile::tempdir().unwrap();
    let (db, mut store) = store_at(tmp.path());
    let wf = three_revisions(&mut store, None, "Round Trip!");
    let shell = open(cx, &db, tmp.path(), &format!("workflows/{wf}"));
    shell.on_builder(cx);

    // The native save panel opens on the suggested name; picking a path
    // writes the export there.
    let out = tmp.path().join("picked.naru-workflow.json");
    shell.menu(cx, "wf-export");
    assert!(cx.did_prompt_for_new_path());
    let target = out.clone();
    cx.simulate_new_path_selection(move |_| Some(target));
    shell.wait(cx, "the export status", |s, cx| {
        s.has(cx, "wf-export-status")
    });
    let written: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap();
    assert_eq!(written["format"], "naru-workflow");
    assert_eq!(written["workflow"]["name"], "Round Trip!");

    // A cancelled panel changes nothing.
    std::fs::remove_file(&out).unwrap();
    shell.menu(cx, "wf-export");
    cx.simulate_new_path_selection(|_| None);
    cx.run_until_parked();
    assert!(!out.exists());

    // An unwritable path shows the error inline.
    let bad = tmp.path().join("no-such-dir").join("x.json");
    shell.menu(cx, "wf-export");
    cx.simulate_new_path_selection(move |_| Some(bad));
    shell.wait(cx, "the export error", |s, cx| s.has(cx, "wf-export-error"));

    // The written file imports as a disabled copy, renamed on the clash.
    export_file(&store, wf, &out);
    let list = open(cx, &db, tmp.path(), "workflows");
    list.wait(cx, "the overview", |s, cx| s.has(cx, "wf-import"));
    list.click(cx, "wf-import");
    cx.simulate_path_prompt_response(|options| {
        assert!(options.files && !options.directories && !options.multiple);
        Some(vec![out.clone()])
    });
    list.wait(cx, "the result panel", |s, cx| {
        s.has(cx, "wf-import-panel") && s.has(cx, "wf-import-headline")
    });
    assert!(list.has(cx, "wf-import-open"));
    assert!(list.has(cx, "wf-import-dismiss"));
    assert!(list.has(cx, "wf-import-none-missing"));
    let headline = list
        .main
        .read_with(cx, |m, _| m.workflows().import_headline());
    let headline = headline.unwrap();
    assert!(headline.contains("disabled") && headline.contains("renamed from \"Round Trip!\""));
    let all = store.list_workflows(None).unwrap();
    assert_eq!(all.len(), 2);
    let copy = all.iter().find(|w| w.id != wf).unwrap();
    assert!(!copy.enabled);
    assert_ne!(copy.name, "Round Trip!");
    assert_eq!(
        store.get_workflow_view(copy.id).unwrap().nodes.len(),
        store.get_workflow_view(wf).unwrap().nodes.len()
    );
    // The list reloaded with the new row; dismiss closes the panel; open goes
    // to the copy's builder.
    list.wait(cx, "the new row", |s, cx| {
        s.has(cx, &format!("workflows-row-{}", copy.id))
    });
    list.click(cx, "wf-import-dismiss");
    list.wait(cx, "the panel to close", |s, cx| {
        !s.has(cx, "wf-import-panel")
    });
}

#[gpui::test]
fn import_lists_missing_references_and_binds_to_a_projects_list(cx: &mut TestAppContext) {
    let _turn = setup();
    let tmp = tempfile::tempdir().unwrap();
    let (db, mut store) = store_at(tmp.path());
    let project = store
        .create_project("Alpha", None, None, None, None)
        .unwrap();
    store.set_actor("first");
    let src = store.create_workflow(None, "Needs things", None).unwrap();
    add_node(
        &mut store,
        src.id,
        WorkflowNodeKind::Trigger,
        "start",
        json!({"mode": "manual"}),
    );
    add_node(
        &mut store,
        src.id,
        WorkflowNodeKind::Agent,
        "ask",
        json!({"agent": "ghost-agent", "prompt": "hi"}),
    );
    let file = tmp.path().join("needs.naru-workflow.json");
    export_file(&store, src.id, &file);
    store.delete_workflow(src.id).unwrap();

    let shell = open(
        cx,
        &db,
        tmp.path(),
        &format!("projects/{}/workflows", project.id),
    );
    shell.wait(cx, "the list", |s, cx| s.has(cx, "wf-import"));
    shell.click(cx, "wf-import");
    cx.simulate_path_prompt_response(|_| Some(vec![file.clone()]));
    shell.wait(cx, "the panel", |s, cx| s.has(cx, "wf-import-panel"));
    assert!(shell.has(cx, "wf-import-missing-head"));
    assert!(shell.has(cx, "wf-import-missing-0"));
    assert!(!shell.has(cx, "wf-import-none-missing"));
    let made = store.find_workflow_by_name("Needs things").unwrap();
    assert_eq!(made.project_id, Some(project.id));
    assert!(!made.enabled);
    // Open goes to the new workflow's builder on the project's route.
    shell.click(cx, "wf-import-open");
    shell.wait(cx, "the builder", |s, cx| {
        s.main.read_with(cx, |m, _| m.screen())
            == format!("projects/{}/workflows/{}", project.id, made.id)
    });
}

#[gpui::test]
fn importing_something_that_is_not_an_export_shows_an_error_inline(cx: &mut TestAppContext) {
    let _turn = setup();
    let tmp = tempfile::tempdir().unwrap();
    let (db, store) = store_at(tmp.path());
    let shell = open(cx, &db, tmp.path(), "workflows");
    shell.wait(cx, "the overview", |s, cx| s.has(cx, "wf-import"));

    for (text, what) in [
        ("this is not json", "not JSON"),
        (
            "{\"format\": \"something-else\"}",
            "not a Naru workflow export",
        ),
        // Right format, nothing else: the store's own refusal, as written.
        (
            "{\"format\": \"naru-workflow\"}",
            "not a readable workflow export",
        ),
    ] {
        let file = tmp.path().join("bad.json");
        std::fs::write(&file, text).unwrap();
        shell.click(cx, "wf-import");
        cx.simulate_path_prompt_response(move |_| Some(vec![file]));
        shell.wait(cx, what, |s, cx| s.has(cx, "wf-import-error"));
        assert!(!shell.has(cx, "wf-import-panel"));
    }
    // A cancelled panel and an unreadable path create nothing.
    shell.click(cx, "wf-import");
    cx.simulate_path_prompt_response(|_| None);
    shell.click(cx, "wf-import");
    let gone = tmp.path().join("missing.json");
    cx.simulate_path_prompt_response(move |_| Some(vec![gone]));
    shell.wait(cx, "the read error", |s, cx| s.has(cx, "wf-import-error"));
    assert!(store.list_workflows(None).unwrap().is_empty());
}
