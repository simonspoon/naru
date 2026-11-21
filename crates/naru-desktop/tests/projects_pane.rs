//! Headless (GPUI TestPlatform) checks of the Projects dock pane (task 2983):
//! the pinned-and-recent section, the filter, the archived switch, rolled-up
//! counts on a collapsed parent, the running dot and the "Needs you" pill,
//! and the keyboard. The pure model is unit tested in `projects_pane.rs`.

mod common;

use gpui::{
    AppContext as _, Bounds, Entity, Modifiers, Pixels, TestAppContext, VisualTestContext,
    WindowHandle,
};
use gpui_component::Root;
use naru::core::{Priority, Status, Store};
use naru_desktop::Main;
use naru_desktop::data::Data;
use naru_desktop::layout::Layout;
use naru_desktop::route;
use std::path::Path;
use std::sync::Once;
use std::time::{Duration, Instant};

fn isolate() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        // SAFETY: runs once, before any test body reads the environment.
        unsafe {
            std::env::set_var("SHELL", "/bin/sh");
            std::env::set_var("NARU_CLAUDE_BIN", "/nonexistent/naru-desktop-test-claude");
            let none = std::env::temp_dir().join("naru-desktop-test-no-transcripts");
            std::env::set_var("NARU_CC_PROJECTS_DIR", &none);
            std::env::set_var("NARU_CC_LEDGER", none.join("headless.jsonl"));
            std::env::set_var("NARU_CC_TOKEN", "test");
            std::env::set_var("NARU_CC_USAGE_URL", "http://127.0.0.1:9/");
        }
    });
}

struct Shell {
    window: WindowHandle<Root>,
    main: Entity<Main>,
}

// Tools(1) > naru(2), khora(3); Games(4, archived) > dig(5); solo(6).
// naru has a running, a queued and a backlog task, khora a done one, and solo
// an open question.
fn seed(db: &Path) {
    let mut store = Store::open(db).unwrap();
    let mut project = |name: &str, parent| {
        store
            .create_project(name, None, None, None, parent)
            .unwrap()
            .id
    };
    let tools = project("Tools", None);
    let naru = project("naru", Some(tools));
    let khora = project("khora", Some(tools));
    let games = project("Games", None);
    project("dig", Some(games));
    let solo = project("solo", None);
    let mut task = |project, status| {
        store
            .create_task(
                project,
                "a task",
                Priority::Medium,
                &[],
                None,
                None,
                None,
                Some(status),
            )
            .unwrap()
            .id
    };
    task(naru, Status::InProgress);
    task(naru, Status::Todo);
    task(naru, Status::Backlog);
    task(khora, Status::Done);
    let asked = task(solo, Status::Backlog);
    store.archive_project(games).unwrap();
    store
        .add_question("which way?", Some(asked), None, "question", &[])
        .unwrap();
}

fn open(cx: &mut TestAppContext, db: &Path, layout: &Path) -> Shell {
    isolate();
    cx.executor().allow_parking();
    let (window, main) = cx.update(|cx| {
        gpui_component::init(cx);
        common::open_main(cx, Data::open(db.to_path_buf()), layout.to_path_buf())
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
        let deadline = Instant::now() + Duration::from_secs(10);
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
        let at = self
            .find(cx, id)
            .unwrap_or_else(|| panic!("no element {id}"))
            .center();
        self.visual(cx).simulate_click(at, Modifiers::none());
        cx.run_until_parked();
    }

    fn keys(&self, cx: &mut TestAppContext, keys: &str) {
        self.visual(cx).simulate_keystrokes(keys);
        cx.run_until_parked();
    }

    fn type_text(&self, cx: &mut TestAppContext, text: &str) {
        self.visual(cx).simulate_input(text);
        cx.run_until_parked();
    }

    fn cursor(&self, cx: &mut TestAppContext) -> Option<i64> {
        self.main.read_with(cx, |m, _| m.projects_cursor())
    }
}

/// Launches with the Projects pane revealed and its rows drawn.
fn projects(cx: &mut TestAppContext, tmp: &Path) -> Shell {
    let (db, layout) = (tmp.join("naru.db"), tmp.join("layout.json"));
    seed(&db);
    let shell = open(cx, &db, &layout);
    shell.wait(cx, "the nav", |s, cx| s.has(cx, "nav-dashboard"));
    shell.click(cx, "panels-menu");
    shell.wait(cx, "the menu", |s, cx| s.has(cx, "panels-menu-projects"));
    shell.click(cx, "panels-menu-projects");
    shell.wait(cx, "the rows and counts", |s, cx| {
        s.has(cx, "projects-row-1")
            && s.main
                .read_with(cx, |m, _| m.projects_pane_counts(2))
                .is_some()
    });
    shell
}

fn saved_pref(tmp: &Path) -> serde_json::Value {
    Layout::load(&tmp.join("layout.json")).panels["projects"].clone()
}

#[gpui::test]
fn archived_projects_are_hidden_with_a_count_until_the_switch_is_on(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let shell = projects(cx, tmp.path());
    assert!(shell.has(cx, "projects-row-6"));
    assert!(!shell.has(cx, "projects-row-4"), "an archived project");
    assert!(!shell.has(cx, "projects-row-5"), "under an archived one");
    assert!(shell.has(cx, "projects-archived-hidden"));

    shell.click(cx, "projects-archived-switch");
    shell.wait(cx, "the archived rows", |s, cx| {
        s.has(cx, "projects-row-4") && s.has(cx, "projects-row-5")
    });
    assert!(!shell.has(cx, "projects-archived-hidden"));
    assert_eq!(saved_pref(tmp.path())["show_archived"], true);
}

#[gpui::test]
fn pinning_adds_the_pinned_section_and_is_saved(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let shell = projects(cx, tmp.path());
    assert!(!shell.has(cx, "projects-section-pinned"));

    shell.click(cx, "projects-pin-6");
    shell.wait(cx, "the pinned section", |s, cx| {
        s.has(cx, "projects-section-pinned") && s.has(cx, "projects-top-row-6")
    });
    assert!(shell.has(cx, "projects-section-all"));
    assert!(shell.has(cx, "projects-row-6"), "still in the tree");
    assert_eq!(saved_pref(tmp.path())["pinned"], serde_json::json!([6]));
    // The star is not a click on the row.
    assert_eq!(shell.main.read_with(cx, |m, _| m.screen()), "dashboard");

    shell.click(cx, "projects-top-pin-6");
    shell.wait(cx, "the section to go", |s, cx| {
        !s.has(cx, "projects-section-pinned")
    });
    assert_eq!(saved_pref(tmp.path())["pinned"], serde_json::json!([]));
}

#[gpui::test]
fn opening_a_project_records_it_as_recent(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let shell = projects(cx, tmp.path());
    shell.click(cx, "projects-row-6");
    shell.wait(cx, "the project to open", |s, cx| {
        s.main.read_with(cx, |m, _| m.screen()) == route::project_route(6)
    });
    assert_eq!(saved_pref(tmp.path())["recent"], serde_json::json!([6]));
    shell.wait(cx, "the recent section", |s, cx| {
        s.has(cx, "projects-top-row-6")
    });
}

#[gpui::test]
fn the_filter_keeps_matches_and_ancestors_and_escape_clears_it(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let shell = projects(cx, tmp.path());
    shell.click(cx, "projects-filter");
    shell.type_text(cx, "KHO");
    shell.wait(cx, "the filtered rows", |s, cx| {
        !s.has(cx, "projects-row-6")
    });
    assert!(shell.has(cx, "projects-row-1"), "the ancestor");
    assert!(shell.has(cx, "projects-row-3"));
    assert!(!shell.has(cx, "projects-row-2"));
    assert!(
        !shell.has(cx, "projects-collapse-1"),
        "no caret while filtering"
    );

    shell.type_text(cx, "zzz");
    shell.wait(cx, "no match", |s, cx| !s.has(cx, "projects-row-1"));

    shell.keys(cx, "escape");
    shell.wait(cx, "the full list", |s, cx| s.has(cx, "projects-row-6"));
}

#[gpui::test]
fn a_collapsed_parent_shows_its_descendants_counts_rolled_up(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let shell = projects(cx, tmp.path());
    let counts =
        |s: &Shell, cx: &mut TestAppContext| s.main.read_with(cx, |m, _| m.projects_pane_counts(1));
    assert_eq!(counts(&shell, cx), Some((0, 0, 0, 0)));
    shell.click(cx, "projects-collapse-1");
    shell.wait(cx, "the roll-up", |s, cx| {
        counts(s, cx) == Some((1, 1, 1, 1))
    });
    assert!(!shell.has(cx, "projects-row-2"), "its subtree is hidden");
    assert!(shell.has(cx, "projects-running-1"), "running rolls up");

    shell.click(cx, "projects-collapse-1");
    shell.wait(cx, "own counts again", |s, cx| {
        counts(s, cx) == Some((0, 0, 0, 0)) && s.has(cx, "projects-row-2")
    });
}

#[gpui::test]
fn running_and_needs_you_show_on_the_rows_that_have_them(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let shell = projects(cx, tmp.path());
    assert!(shell.has(cx, "projects-running-2"));
    assert!(!shell.has(cx, "projects-running-3"));
    assert!(shell.has(cx, "projects-needs-6"), "an open question");
    assert!(!shell.has(cx, "projects-needs-2"));
    // The pane is measured, and a 420px pane is under the 480px "!" width.
    shell.wait(cx, "the pane's width", |s, cx| {
        s.main.read_with(cx, |m, _| m.projects_width()) > 0.
    });
    let width = shell.main.read_with(cx, |m, _| m.projects_width());
    let pane = shell.find(cx, "dock-panel-projects").unwrap();
    assert!(
        width < 480. && width <= f32::from(pane.size.width),
        "{width}"
    );
}

#[gpui::test]
fn the_keyboard_moves_a_cursor_collapses_pins_and_opens(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let shell = projects(cx, tmp.path());
    // A click on Tools opens it and leaves the tree focused on its row.
    shell.click(cx, "projects-row-1");
    assert_eq!(shell.cursor(cx), Some(1));

    shell.keys(cx, "j");
    assert_eq!(shell.cursor(cx), Some(2), "j: down");
    shell.keys(cx, "down");
    assert_eq!(shell.cursor(cx), Some(3));
    shell.keys(cx, "k");
    assert_eq!(shell.cursor(cx), Some(2));
    shell.keys(cx, "left");
    assert_eq!(
        shell.cursor(cx),
        Some(1),
        "left on a leaf goes to the parent"
    );

    shell.keys(cx, "left");
    shell.wait(cx, "the collapse", |s, cx| !s.has(cx, "projects-row-2"));
    shell.keys(cx, "right");
    shell.wait(cx, "the expand", |s, cx| s.has(cx, "projects-row-2"));
    shell.keys(cx, "right");
    assert_eq!(
        shell.cursor(cx),
        Some(2),
        "right on an open parent: first child"
    );

    shell.keys(cx, "end");
    assert_eq!(shell.cursor(cx), Some(6));
    shell.keys(cx, "home");
    assert_eq!(shell.cursor(cx), Some(1));

    shell.keys(cx, "p");
    assert_eq!(
        shell
            .main
            .read_with(cx, |m, _| m.projects_pinned().to_vec()),
        [1]
    );
    assert_eq!(saved_pref(tmp.path())["pinned"], serde_json::json!([1]));

    // Home is the recent section's Tools: j to the tree's Tools, j to naru.
    shell.keys(cx, "j");
    shell.keys(cx, "j");
    assert_eq!(shell.cursor(cx), Some(2));
    shell.keys(cx, "enter");
    shell.wait(cx, "the project to open", |s, cx| {
        s.main.read_with(cx, |m, _| m.screen()) == route::project_route(2)
    });
}

#[gpui::test]
fn slash_goes_to_the_filter_where_keys_are_text_and_down_goes_back(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let shell = projects(cx, tmp.path());
    shell.click(cx, "projects-row-1");
    shell.keys(cx, "/");
    // j, k and p are text in the filter, not the tree's keys.
    shell.type_text(cx, "jp");
    shell.wait(cx, "no match", |s, cx| !s.has(cx, "projects-row-1"));
    assert!(
        shell
            .main
            .read_with(cx, |m, _| m.projects_pinned().is_empty())
    );
    shell.keys(cx, "escape");
    shell.wait(cx, "the list", |s, cx| s.has(cx, "projects-row-1"));

    shell.keys(cx, "down");
    assert_eq!(shell.cursor(cx), None, "down: back to the first row");
    // The first row is the recent section's Tools (just opened); j goes on
    // to the tree's own Tools.
    shell.keys(cx, "j");
    assert_eq!(shell.cursor(cx), Some(1), "the tree has the keys again");

    // Enter in the filter opens its first row.
    shell.keys(cx, "/");
    shell.type_text(cx, "solo");
    shell.keys(cx, "enter");
    shell.wait(cx, "solo to open", |s, cx| {
        s.main.read_with(cx, |m, _| m.screen()) == route::project_route(6)
    });
}
