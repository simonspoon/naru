//! Headless (GPUI TestPlatform) checks of the nav's arrangement (task 2943):
//! a project row dragged to reorder or nest, subtrees collapsed and the nav
//! shown or hidden, each persisted in the layout file and restored on a
//! relaunch.

mod common;

use gpui::{
    AppContext as _, Bounds, Entity, Modifiers, MouseButton, Pixels, Point, TestAppContext,
    VisualTestContext, WindowHandle, point, px,
};
use gpui_component::Root;
use gpui_component::dock::{DockAreaState, DockPlacement};
use naru::core::{ProjectPatch, Store};
use naru_desktop::data::Data;
use naru_desktop::layout::Layout;
use naru_desktop::{DOCK_KEY, Main};
use std::path::Path;
use std::time::{Duration, Instant};

/// Creates `names` in a store at `db` (ids 1, 2, …).
fn seed(db: &Path, names: &[&str]) -> Vec<i64> {
    let mut store = Store::open(db).unwrap();
    names
        .iter()
        .map(|n| store.create_project(n, None, None, None, None).unwrap().id)
        .collect()
}

/// Nests `child` under `parent` in the db.
fn nest(db: &Path, child: i64, parent: i64) {
    let patch = ProjectPatch {
        parent_id: Some(Some(parent)),
        ..Default::default()
    };
    Store::open(db)
        .unwrap()
        .update_project(child, &patch)
        .unwrap();
}

/// The projects as the db orders them: (id, parent_id).
fn db_order(db: &Path) -> Vec<(i64, Option<i64>)> {
    let store = Store::open(db).unwrap();
    let projects = store.list_projects().unwrap();
    projects.iter().map(|p| (p.id, p.parent_id)).collect()
}

struct Shell {
    window: WindowHandle<Root>,
    main: Entity<Main>,
}

/// The first screen is the CC Dashboard: point its sources at nothing.
fn isolate_cc() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let none = std::env::temp_dir().join("naru-desktop-test-no-transcripts");
        // SAFETY: once, before any app of this test binary opens.
        unsafe {
            std::env::set_var("NARU_CC_PROJECTS_DIR", &none);
            std::env::set_var("NARU_CC_LEDGER", none.join("headless.jsonl"));
            std::env::set_var("NARU_CC_TOKEN", "test");
            std::env::set_var("NARU_CC_USAGE_URL", "http://127.0.0.1:9/");
        }
    });
}

fn open(cx: &mut TestAppContext, db: &Path, layout: &Path) -> Shell {
    isolate_cc();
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

    /// Lets answers land and draws the window, until `done` holds.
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
        // Selectors are `&'static str`; a test leaks a few bytes.
        self.visual(cx)
            .debug_bounds(Box::leak(id.to_string().into_boxed_str()))
    }

    fn keys(&self, cx: &mut TestAppContext, keys: &str) {
        cx.simulate_keystrokes(self.window.into(), keys);
    }

    fn bounds(&self, cx: &mut TestAppContext, id: &str) -> Bounds<Pixels> {
        self.find(cx, id)
            .unwrap_or_else(|| panic!("no element {id}"))
    }

    fn click(&self, cx: &mut TestAppContext, id: &str) {
        let at = self.bounds(cx, id).center();
        self.visual(cx).simulate_click(at, Modifiers::none());
    }

    /// Waits for `n` projects and the nav to be drawn.
    fn ready(&self, cx: &mut TestAppContext, projects: usize) {
        self.wait(cx, "the projects", |s, cx| {
            s.main.read_with(cx, |m, _| m.project_count()) == Some(projects)
                && s.find(cx, "nav-dashboard").is_some()
        });
    }

    /// A drag of a row from `from` to `to`, released there.
    fn drag(&self, cx: &mut TestAppContext, from: Point<Pixels>, to: Point<Pixels>) {
        let mut v = self.visual(cx);
        v.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
        v.simulate_mouse_move(
            point(from.x + px(5.), from.y + px(5.)),
            MouseButton::Left,
            Modifiers::none(),
        );
        v.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
        v.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    }

    /// The nav's project rows, top to bottom (by id).
    fn project_rows(&self, cx: &mut TestAppContext, ids: &[i64]) -> Vec<i64> {
        let mut at: Vec<(Pixels, i64)> = ids
            .iter()
            .filter_map(|id| {
                self.find(cx, &format!("nav-project-{id}"))
                    .map(|b| (b.origin.y, *id))
            })
            .collect();
        at.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
        at.into_iter().map(|(_, id)| id).collect()
    }
}

/// `layout.panels["nav"]` as saved.
fn saved_nav(path: &Path) -> serde_json::Value {
    Layout::load(path)
        .panels
        .get("nav")
        .cloned()
        .unwrap_or(serde_json::Value::Null)
}

/// A point `frac` of the way down the row `id`, in its horizontal middle.
fn in_row(shell: &Shell, cx: &mut TestAppContext, id: &str, frac: f32) -> Point<Pixels> {
    let b = shell.bounds(cx, id);
    point(b.center().x, b.origin.y + b.size.height * frac)
}

#[gpui::test]
fn a_row_dropped_on_the_top_quarter_of_another_goes_before_it(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let (db, path) = (tmp.path().join("naru.db"), tmp.path().join("layout.json"));
    let ids = seed(&db, &["Alpha", "Beta"]);
    let (a, b) = (ids[0], ids[1]);
    let shell = open(cx, &db, &path);
    shell.ready(cx, 2);
    assert_eq!(shell.project_rows(cx, &ids), vec![a, b]);

    let from = shell.bounds(cx, &format!("nav-project-{b}")).center();
    let to = in_row(&shell, cx, &format!("nav-project-{a}"), 0.1);
    {
        let mut v = shell.visual(cx);
        v.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
        v.simulate_mouse_move(
            point(from.x + px(5.), from.y - px(5.)),
            MouseButton::Left,
            Modifiers::none(),
        );
        v.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    }
    // While it is over the edge, the line shows (and the row is not a wash).
    shell.wait(cx, "the drop line", |s, cx| {
        s.find(cx, &format!("nav-drop-before-{a}")).is_some()
    });
    shell
        .visual(cx)
        .simulate_mouse_up(to, MouseButton::Left, Modifiers::none());

    shell.wait(cx, "the nav to show Beta first", |s, cx| {
        s.project_rows(cx, &ids) == vec![b, a]
    });
    // The write the web reads: Beta before Alpha, both still top level.
    assert_eq!(db_order(&db), vec![(b, None), (a, None)]);
    assert!(shell.find(cx, "nav-error").is_none());
    shell.wait(cx, "the line to clear", |s, cx| {
        s.find(cx, &format!("nav-drop-before-{a}")).is_none()
    });
}

#[gpui::test]
fn a_row_dropped_on_the_middle_of_another_nests_into_it(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let (db, path) = (tmp.path().join("naru.db"), tmp.path().join("layout.json"));
    let ids = seed(&db, &["Alpha", "Beta", "Gamma"]);
    let (a, c) = (ids[0], ids[2]);
    let shell = open(cx, &db, &path);
    shell.ready(cx, 3);

    let from = shell.bounds(cx, &format!("nav-project-{c}")).center();
    let to = in_row(&shell, cx, &format!("nav-project-{a}"), 0.5);
    shell.drag(cx, from, to);

    shell.wait(cx, "Gamma under Alpha", |s, cx| {
        s.find(cx, &format!("nav-collapse-{a}")).is_some()
    });
    assert!(db_order(&db).contains(&(c, Some(a))));
    assert!(db_order(&db).contains(&(ids[1], None)));
    // The tree draws it right under Alpha, indented.
    assert_eq!(shell.project_rows(cx, &ids), vec![a, c, ids[1]]);
    let (row_a, row_c) = (
        shell.bounds(cx, &format!("nav-project-{a}")),
        shell.bounds(cx, &format!("nav-project-{c}")),
    );
    assert!(row_c.origin.x > row_a.origin.x);
}

#[gpui::test]
fn a_dropped_row_the_store_refuses_says_so(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let (db, path) = (tmp.path().join("naru.db"), tmp.path().join("layout.json"));
    let ids = seed(&db, &["Alpha", "Beta"]);
    let (a, b) = (ids[0], ids[1]);
    let shell = open(cx, &db, &path);
    shell.ready(cx, 2);
    let from = shell.bounds(cx, &format!("nav-project-{b}")).center();
    let to = in_row(&shell, cx, &format!("nav-project-{a}"), 0.1);
    // The dragged project is deleted behind the app's back, so the write
    // finds nothing to update.
    Store::open(&db).unwrap().delete_project(b).unwrap();
    shell.drag(cx, from, to);
    shell.wait(cx, "the error line", |s, cx| {
        s.find(cx, "nav-error").is_some()
    });
}

#[gpui::test]
fn a_collapsed_subtree_hides_its_rows_is_saved_and_survives_a_relaunch(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let (db, path) = (tmp.path().join("naru.db"), tmp.path().join("layout.json"));
    let ids = seed(&db, &["Alpha", "Child", "Beta"]);
    let (a, c, b) = (ids[0], ids[1], ids[2]);
    nest(&db, c, a);
    let shell = open(cx, &db, &path);
    shell.ready(cx, 3);
    shell.wait(cx, "the child row", |s, cx| {
        s.find(cx, &format!("nav-project-{c}")).is_some()
    });
    // Only a project with children has the control.
    assert!(shell.find(cx, &format!("nav-collapse-{c}")).is_none());
    assert!(shell.find(cx, &format!("nav-collapse-{b}")).is_none());

    shell.click(cx, &format!("nav-collapse-{a}"));
    shell.wait(cx, "the child to hide", |s, cx| {
        s.find(cx, &format!("nav-project-{c}")).is_none()
    });
    assert!(shell.find(cx, &format!("nav-project-{a}")).is_some());
    assert!(shell.find(cx, &format!("nav-project-{b}")).is_some());
    assert_eq!(saved_nav(&path)["collapsed"], serde_json::json!([a]));

    // Keyboard up/down skips the hidden row: down from Alpha lands on Beta.
    shell.click(cx, &format!("nav-project-{a}"));
    shell.keys(cx, "down enter");
    assert_eq!(
        shell.main.read_with(cx, |m, _| m.screen()),
        format!("projects/{b}")
    );

    // A relaunch reads it back.
    let again = open(cx, &db, &path);
    again.ready(cx, 3);
    again.wait(cx, "Alpha", |s, cx| {
        s.find(cx, &format!("nav-project-{a}")).is_some()
    });
    assert!(again.find(cx, &format!("nav-project-{c}")).is_none());

    again.click(cx, &format!("nav-collapse-{a}"));
    again.wait(cx, "the child back", |s, cx| {
        s.find(cx, &format!("nav-project-{c}")).is_some()
    });
    assert_eq!(saved_nav(&path)["collapsed"], serde_json::json!([]));
}

#[gpui::test]
fn opening_a_project_in_a_collapsed_subtree_expands_its_ancestors(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let (db, path) = (tmp.path().join("naru.db"), tmp.path().join("layout.json"));
    let ids = seed(&db, &["Alpha", "Child"]);
    let (a, c) = (ids[0], ids[1]);
    nest(&db, c, a);
    let shell = open(cx, &db, &path);
    shell.ready(cx, 2);
    shell.click(cx, &format!("nav-collapse-{a}"));
    shell.wait(cx, "the child to hide", |s, cx| {
        s.find(cx, &format!("nav-project-{c}")).is_none()
    });

    // The switcher opens Child, which is inside the collapsed subtree.
    shell.keys(cx, "cmd-k");
    shell.wait(cx, "the switcher", |s, cx| {
        s.find(cx, "switcher-panel").is_some()
    });
    cx.simulate_input(shell.window.into(), "Child");
    shell.wait(cx, "the filter", |s, cx| {
        s.find(cx, &format!("switcher-row-{a}")).is_none()
    });
    shell.keys(cx, "enter");
    shell.wait(cx, "the child row", |s, cx| {
        s.find(cx, &format!("nav-project-{c}")).is_some()
    });
    assert_eq!(saved_nav(&path)["collapsed"], serde_json::json!([]));
    assert_eq!(
        shell.main.read_with(cx, |m, _| m.screen()),
        format!("projects/{c}")
    );
}

#[gpui::test]
fn the_projects_header_folds_the_list_and_is_not_saved(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let (db, path) = (tmp.path().join("naru.db"), tmp.path().join("layout.json"));
    let ids = seed(&db, &["Alpha"]);
    let shell = open(cx, &db, &path);
    shell.ready(cx, 1);
    shell.click(cx, "nav-projects-toggle");
    shell.wait(cx, "the list to fold", |s, cx| {
        s.find(cx, &format!("nav-project-{}", ids[0])).is_none()
    });
    // The globals and the header stay; the header says how to open it again.
    assert!(shell.find(cx, "nav-dashboard").is_some());
    assert!(shell.find(cx, "nav-projects-toggle").is_some());
    assert_eq!(saved_nav(&path)["collapsed"], serde_json::json!([]));

    // Not persisted: a relaunch has it open.
    let again = open(cx, &db, &path);
    again.ready(cx, 1);
    again.wait(cx, "Alpha", |s, cx| {
        s.find(cx, &format!("nav-project-{}", ids[0])).is_some()
    });

    shell.click(cx, "nav-projects-toggle");
    shell.wait(cx, "the list back", |s, cx| {
        s.find(cx, &format!("nav-project-{}", ids[0])).is_some()
    });
}

#[gpui::test]
fn the_header_toggle_hides_and_shows_the_nav_and_it_is_saved(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let (db, path) = (tmp.path().join("naru.db"), tmp.path().join("layout.json"));
    let ids = seed(&db, &["Alpha"]);
    let shell = open(cx, &db, &path);
    shell.ready(cx, 1);
    // The native default is shown.
    assert!(shell.find(cx, "nav-toggle").is_some());
    assert_eq!(saved_nav(&path)["hidden"], serde_json::json!(false));

    shell.click(cx, "nav-toggle");
    shell.wait(cx, "the nav to go", |s, cx| {
        s.find(cx, "nav-dashboard").is_none()
    });
    assert!(shell.find(cx, &format!("nav-project-{}", ids[0])).is_none());
    assert!(shell.find(cx, "nav-toggle").is_some());
    assert_eq!(saved_nav(&path)["hidden"], serde_json::json!(true));

    // A relaunch stays hidden, with the toggle (and the switcher) to bring
    // it back.
    let again = open(cx, &db, &path);
    again.wait(cx, "the projects", |s, cx| {
        s.main.read_with(cx, |m, _| m.project_count()) == Some(1)
            && s.find(cx, "nav-toggle").is_some()
    });
    assert!(again.find(cx, "nav-dashboard").is_none());
    again.keys(cx, "cmd-k");
    again.wait(cx, "the switcher", |s, cx| {
        s.find(cx, "switcher-panel").is_some()
    });
    again.keys(cx, "escape");
    again.click(cx, "nav-toggle");
    again.wait(cx, "the nav back", |s, cx| {
        s.find(cx, "nav-dashboard").is_some()
            && s.find(cx, &format!("nav-project-{}", ids[0])).is_some()
    });
    assert_eq!(saved_nav(&path)["hidden"], serde_json::json!(false));
}

#[gpui::test]
fn the_navigate_tab_close_hides_the_nav_as_the_toggle_does(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let (db, path) = (tmp.path().join("naru.db"), tmp.path().join("layout.json"));
    seed(&db, &["Alpha"]);
    let shell = open(cx, &db, &path);
    shell.ready(cx, 1);
    assert!(shell.find(cx, "nav-close").is_some());

    shell.click(cx, "nav-close");
    shell.wait(cx, "the nav to go", |s, cx| {
        s.find(cx, "nav-dashboard").is_none()
    });
    // Gone with its tab; the header toggle brings both back.
    assert!(shell.find(cx, "nav-close").is_none());
    assert_eq!(saved_nav(&path)["hidden"], serde_json::json!(true));
    shell.click(cx, "nav-toggle");
    shell.wait(cx, "the nav back", |s, cx| {
        s.find(cx, "nav-dashboard").is_some() && s.find(cx, "nav-close").is_some()
    });
    assert_eq!(saved_nav(&path)["hidden"], serde_json::json!(false));
}

#[gpui::test]
fn a_resized_nav_keeps_its_width_through_hide_show_and_a_relaunch(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let (db, path) = (tmp.path().join("naru.db"), tmp.path().join("layout.json"));
    let shell = open(cx, &db, &path);
    shell.ready(cx, 0);
    let dock = shell.main.read_with(cx, |m, _| m.dock().clone());
    cx.update_window(shell.window.into(), |_, window, cx| {
        dock.update(cx, |d, cx| {
            d.set_dock_size(DockPlacement::Left, px(333.), window, cx)
        })
    })
    .unwrap();
    cx.run_until_parked();
    let saved: DockAreaState =
        serde_json::from_value(Layout::load(&path).panels[DOCK_KEY].clone()).unwrap();
    assert_eq!(saved.left_dock.unwrap().size(), px(333.));

    // Hidden, then relaunched hidden, then shown: still 333.
    shell.click(cx, "nav-toggle");
    shell.wait(cx, "the nav to go", |s, cx| {
        s.find(cx, "nav-dashboard").is_none()
    });
    let again = open(cx, &db, &path);
    again.wait(cx, "the toggle", |s, cx| s.find(cx, "nav-toggle").is_some());
    again.click(cx, "nav-toggle");
    again.wait(cx, "the nav back", |s, cx| {
        s.find(cx, "nav-dashboard").is_some()
    });
    let dock = again.main.read_with(cx, |m, _| m.dock().clone());
    let size = dock.read_with(cx, |d, _| d.dock_size(DockPlacement::Left));
    assert_eq!(size, Some(px(333.)));
}

#[gpui::test]
fn a_malformed_saved_nav_value_reads_as_nothing_collapsed_and_shown(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let (db, path) = (tmp.path().join("naru.db"), tmp.path().join("layout.json"));
    let ids = seed(&db, &["Alpha"]);
    let mut layout = Layout::default();
    layout
        .panels
        .insert("nav".to_string(), serde_json::json!("not an object"));
    layout.save(&path).unwrap();
    let shell = open(cx, &db, &path);
    shell.ready(cx, 1);
    shell.wait(cx, "Alpha", |s, cx| {
        s.find(cx, &format!("nav-project-{}", ids[0])).is_some()
    });
    assert!(shell.find(cx, "nav-toggle").is_some());
}
