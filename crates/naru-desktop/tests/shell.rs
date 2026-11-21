//! Headless (GPUI TestPlatform) checks of the app shell (task 2893): the nav,
//! the screens' placeholders, the switcher, the keyboard and the dock layout.
//! Elements are found by the ids the live check (`scripts/desktop-live.sh`)
//! reads from the accessibility tree.

mod common;

use gpui::{
    AppContext as _, Bounds, Entity, Modifiers, Pixels, TestAppContext, VisualTestContext,
    WindowHandle,
};
use gpui_component::Root;
use gpui_component::dock::{DockAreaState, DockPlacement};
use naru::core::Store;
use naru_desktop::data::Data;
use naru_desktop::layout::Layout;
use naru_desktop::route::GLOBALS;
use naru_desktop::{DOCK_KEY, Main};
use std::path::Path;
use std::time::{Duration, Instant};

/// Creates `names` in a store at `db` (ids 1, 2, …) and archives `hidden`.
fn seed(db: &Path, names: &[&str], hidden: &[&str]) -> Vec<i64> {
    let mut store = Store::open(db).unwrap();
    let ids: Vec<i64> = names
        .iter()
        .map(|n| store.create_project(n, None, None, None, None).unwrap().id)
        .collect();
    for (name, id) in names.iter().zip(&ids) {
        if hidden.contains(name) {
            store.archive_project(*id).unwrap();
        }
    }
    ids
}

struct Shell {
    window: WindowHandle<Root>,
    main: Entity<Main>,
}

/// The first screen is the CC Dashboard, whose load ingests transcripts and
/// asks the usage endpoint: point both at nothing, not the real `~/.claude`
/// (thousands of sessions would hold the data thread for seconds) or network.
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
    // The data thread is a real one, outside the test scheduler.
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

    /// The element with accessibility id `id`, if it was drawn.
    fn find(&self, cx: &mut TestAppContext, id: &str) -> Option<Bounds<Pixels>> {
        // Selectors are `&'static str`; a test leaks a few bytes.
        self.visual(cx)
            .debug_bounds(Box::leak(id.to_string().into_boxed_str()))
    }

    fn click(&self, cx: &mut TestAppContext, id: &str) {
        let at = self
            .find(cx, id)
            .unwrap_or_else(|| panic!("no element {id}"))
            .center();
        self.visual(cx).simulate_click(at, Modifiers::none());
    }

    fn keys(&self, cx: &mut TestAppContext, keys: &str) {
        cx.simulate_keystrokes(self.window.into(), keys);
    }

    fn screen(&self, cx: &mut TestAppContext) -> String {
        self.main.read_with(cx, |m, _| m.screen())
    }

    fn saved(&self, cx: &mut TestAppContext) -> String {
        self.main.read_with(cx, |m, _| m.layout().screen.clone())
    }

    /// Waits for the projects to load and the nav to be drawn.
    fn ready(&self, cx: &mut TestAppContext, projects: usize) {
        self.wait(cx, "the projects", |s, cx| {
            s.main.read_with(cx, |m, _| m.project_count()) == Some(projects)
                && s.find(cx, "nav-dashboard").is_some()
        });
    }
}

#[gpui::test]
fn the_nav_has_the_globals_and_a_row_per_visible_project(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    let ids = seed(&db, &["Alpha", "Beta", "Gone"], &["Gone"]);
    let shell = open(cx, &db, &tmp.path().join("layout.json"));
    shell.ready(cx, 2);
    for (route, _) in GLOBALS {
        assert!(
            shell.find(cx, &format!("nav-{route}")).is_some(),
            "nav-{route}"
        );
    }
    assert!(shell.find(cx, &format!("nav-project-{}", ids[0])).is_some());
    assert!(shell.find(cx, &format!("nav-project-{}", ids[1])).is_some());
    // The archived project is hidden, as `naru project list` hides it.
    assert!(shell.find(cx, &format!("nav-project-{}", ids[2])).is_none());
    assert!(shell.find(cx, "screen-title").is_some());
}

#[gpui::test]
fn choosing_a_row_opens_and_saves_the_screen_and_a_relaunch_restores_it(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    let ids = seed(&db, &["Alpha", "Beta"], &[]);
    let path = tmp.path().join("layout.json");
    let shell = open(cx, &db, &path);
    shell.ready(cx, 2);
    // The first launch ever opens the dashboard.
    assert_eq!(shell.screen(cx), "dashboard");
    assert_eq!(
        shell.main.read_with(cx, |m, _| m.screen_title()),
        "Dashboard"
    );

    shell.click(cx, &format!("nav-project-{}", ids[1]));
    let want = format!("projects/{}", ids[1]);
    assert_eq!(shell.saved(cx), want);
    assert_eq!(Layout::load(&path).screen, want);
    assert_eq!(shell.main.read_with(cx, |m, _| m.screen_title()), "Beta");

    shell.click(cx, "nav-kb");
    assert_eq!(Layout::load(&path).screen, "kb");
    shell.click(cx, &format!("nav-project-{}", ids[0]));

    // A relaunch on the saved layout opens that project.
    let again = open(cx, &db, &path);
    again.ready(cx, 2);
    assert_eq!(again.screen(cx), format!("projects/{}", ids[0]));
    assert_eq!(again.main.read_with(cx, |m, _| m.screen_title()), "Alpha");
}

#[gpui::test]
fn a_saved_project_that_is_gone_opens_the_dashboard(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    seed(&db, &["Alpha"], &[]);
    let path = tmp.path().join("layout.json");
    Layout {
        screen: "projects/999".into(),
        ..Layout::default()
    }
    .save(&path)
    .unwrap();
    let shell = open(cx, &db, &path);
    shell.ready(cx, 1);
    assert_eq!(shell.screen(cx), "dashboard");
    assert_eq!(
        shell.main.read_with(cx, |m, _| m.screen_title()),
        "Dashboard"
    );
}

#[gpui::test]
fn down_and_enter_in_the_nav_open_the_next_screen(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    let ids = seed(&db, &["Alpha", "Beta"], &[]);
    let shell = open(cx, &db, &tmp.path().join("layout.json"));
    shell.ready(cx, 2);
    shell.keys(cx, "down enter");
    assert_eq!(shell.screen(cx), "inbox");
    assert_eq!(shell.saved(cx), "inbox");
    // Globals and projects are one list: ten more downs reach the second
    // project, and up goes back.
    shell.keys(
        cx,
        "down down down down down down down down down down enter",
    );
    assert_eq!(shell.screen(cx), format!("projects/{}", ids[1]));
    shell.keys(cx, "up enter");
    assert_eq!(shell.screen(cx), format!("projects/{}", ids[0]));
    // Past either end it stays on the end.
    shell.keys(cx, "up up up up up up up up up up up up enter");
    assert_eq!(shell.screen(cx), "dashboard");
}

#[gpui::test]
fn the_switcher_filters_as_you_type_and_enter_opens_the_project(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    let ids = seed(&db, &["Alpha", "Beta", "Alphabet"], &[]);
    let shell = open(cx, &db, &tmp.path().join("layout.json"));
    shell.ready(cx, 3);
    assert!(shell.find(cx, "switcher").is_none());

    shell.keys(cx, "cmd-k");
    shell.wait(cx, "the switcher", |s, cx| {
        s.find(cx, "switcher-panel").is_some()
    });
    for id in &ids {
        assert!(shell.find(cx, &format!("switcher-row-{id}")).is_some());
    }
    cx.simulate_input(shell.window.into(), "ALPHA");
    shell.wait(cx, "the filter", |s, cx| {
        s.find(cx, &format!("switcher-row-{}", ids[1])).is_none()
    });
    assert!(
        shell
            .find(cx, &format!("switcher-row-{}", ids[0]))
            .is_some()
    );
    assert!(
        shell
            .find(cx, &format!("switcher-row-{}", ids[2]))
            .is_some()
    );

    // Down moves the highlight to the second match; enter opens it.
    shell.keys(cx, "down enter");
    assert_eq!(shell.screen(cx), format!("projects/{}", ids[2]));
    assert_eq!(shell.saved(cx), format!("projects/{}", ids[2]));
    shell.wait(cx, "the switcher to close", |s, cx| {
        s.find(cx, "switcher-panel").is_none()
    });
}

#[gpui::test]
fn escape_closes_the_switcher_and_opens_nothing(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    seed(&db, &["Alpha"], &[]);
    let shell = open(cx, &db, &tmp.path().join("layout.json"));
    shell.ready(cx, 1);
    shell.keys(cx, "cmd-k");
    shell.wait(cx, "the switcher", |s, cx| {
        s.find(cx, "switcher-panel").is_some()
    });
    shell.keys(cx, "escape");
    shell.wait(cx, "the switcher to close", |s, cx| {
        s.find(cx, "switcher-panel").is_none()
    });
    assert_eq!(shell.screen(cx), "dashboard");
    // Focus is back on the nav: the keyboard still drives it.
    shell.keys(cx, "down enter");
    assert_eq!(shell.screen(cx), "inbox");
}

/// The dock state the shell last saved into its layout.
fn saved_dock(path: &Path) -> serde_json::Value {
    Layout::load(path).panels[DOCK_KEY].clone()
}

#[gpui::test]
fn the_dock_layout_is_saved_when_it_changes_and_survives_a_relaunch(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    let path = tmp.path().join("layout.json");
    let shell = open(cx, &db, &path);
    shell.ready(cx, 0);
    // The default layout is written on the first launch.
    let first: DockAreaState = serde_json::from_value(saved_dock(&path)).unwrap();
    assert!(first.left_dock.is_some());

    // The person resizes the nav.
    let dock = shell.main.read_with(cx, |m, _| m.dock().clone());
    cx.update_window(shell.window.into(), |_, window, cx| {
        dock.update(cx, |d, cx| {
            d.set_dock_size(DockPlacement::Left, gpui::px(333.), window, cx)
        })
    })
    .unwrap();
    cx.run_until_parked();
    let state: DockAreaState = serde_json::from_value(saved_dock(&path)).unwrap();
    assert_eq!(state.left_dock.unwrap().size(), gpui::px(333.));

    // A relaunch loads it. The center's measured width follows the window, so
    // the dock beside it is what must come back as saved.
    let again = open(cx, &db, &path);
    again.ready(cx, 0);
    let dock = again.main.read_with(cx, |m, _| m.dock().clone());
    let size = dock.read_with(cx, |d, _| d.dock_size(DockPlacement::Left));
    assert_eq!(size, Some(gpui::px(333.)));
    let dumped = dock.read_with(cx, |d, cx| serde_json::to_value(d.dump(cx)).unwrap());
    assert_eq!(dumped["left_dock"], saved_dock(&path)["left_dock"]);
    assert_eq!(
        dumped["center"]["children"][0]["children"][0]["panel_name"],
        "ScreenPanel"
    );
}

#[gpui::test]
fn a_damaged_dock_state_opens_the_default_layout(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    let default_size = |cx: &mut TestAppContext, shell: &Shell| {
        let dock = shell.main.read_with(cx, |m, _| m.dock().clone());
        dock.read_with(cx, |d, _| d.dock_size(DockPlacement::Left))
    };
    // Not a dock state at all; a dock state with neither panel; one of an
    // older version.
    let wrong_version = {
        let shell_path = tmp.path().join("v.json");
        let shell = open(cx, &db, &shell_path);
        shell.ready(cx, 0);
        let mut v = saved_dock(&shell_path);
        v["version"] = serde_json::json!(0);
        v
    };
    for (n, damaged) in [
        serde_json::json!({"junk": 1}),
        serde_json::to_value(DockAreaState::default()).unwrap(),
        wrong_version,
    ]
    .into_iter()
    .enumerate()
    {
        let path = tmp.path().join(format!("layout-{n}.json"));
        let mut layout = Layout::default();
        layout.panels.insert(DOCK_KEY.into(), damaged);
        layout.save(&path).unwrap();
        let shell = open(cx, &db, &path);
        shell.ready(cx, 0);
        assert_eq!(default_size(cx, &shell), Some(gpui::px(240.)), "case {n}");
        // And what is saved afterwards is a usable dock again.
        let fixed: DockAreaState = serde_json::from_value(saved_dock(&path)).unwrap();
        assert!(fixed.left_dock.is_some(), "case {n}");
    }
}

/// Archives project `id` from another connection, as the CLI would, and waits
/// for the app to drop it from its list.
fn archive_and_wait(cx: &mut TestAppContext, shell: &Shell, db: &Path, id: i64, left: usize) {
    Store::open(db).unwrap().archive_project(id).unwrap();
    shell.wait(cx, "the reload", |s, cx| {
        s.main.read_with(cx, |m, _| m.project_count()) == Some(left)
    });
}

#[gpui::test]
fn a_cursor_on_an_archived_project_never_saves_its_route(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    let ids = seed(&db, &["Alpha", "Beta"], &[]);
    let shell = open(cx, &db, &tmp.path().join("layout.json"));
    shell.ready(cx, 2);
    // Ten downs from the dashboard reach the first project.
    shell.keys(cx, "down down down down down down down down down down");
    archive_and_wait(cx, &shell, &db, ids[0], 1);
    shell.keys(cx, "enter");
    assert_eq!(shell.saved(cx), "dashboard");
    assert!(shell.find(cx, &format!("nav-project-{}", ids[0])).is_none());
}

#[gpui::test]
fn the_switcher_highlight_follows_a_list_that_shrank(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    let ids = seed(&db, &["Alpha", "Alphabet"], &[]);
    let shell = open(cx, &db, &tmp.path().join("layout.json"));
    shell.ready(cx, 2);
    shell.keys(cx, "cmd-k");
    shell.wait(cx, "the switcher", |s, cx| {
        s.find(cx, "switcher-panel").is_some()
    });
    shell.keys(cx, "down");
    archive_and_wait(cx, &shell, &db, ids[1], 1);
    // The highlight was on the second row; enter opens the one left.
    shell.keys(cx, "enter");
    assert_eq!(shell.screen(cx), format!("projects/{}", ids[0]));
}

#[gpui::test]
fn clicking_the_backdrop_closes_the_switcher(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    seed(&db, &["Alpha"], &[]);
    let shell = open(cx, &db, &tmp.path().join("layout.json"));
    shell.ready(cx, 1);
    shell.keys(cx, "cmd-k");
    shell.wait(cx, "the switcher", |s, cx| {
        s.find(cx, "switcher-panel").is_some()
    });
    // A click on the panel's own padding leaves it open.
    let panel = shell.find(cx, "switcher-panel").unwrap();
    let edge = gpui::point(panel.origin.x + gpui::px(2.), panel.origin.y + gpui::px(2.));
    shell.visual(cx).simulate_click(edge, Modifiers::none());
    shell.wait(cx, "a redraw", |s, cx| {
        s.find(cx, "switcher-panel").is_some()
    });
    let outside = gpui::point(
        panel.origin.x - gpui::px(20.),
        panel.origin.y + gpui::px(100.),
    );
    shell.visual(cx).simulate_click(outside, Modifiers::none());
    shell.wait(cx, "the switcher to close", |s, cx| {
        s.find(cx, "switcher-panel").is_none()
    });
    assert_eq!(shell.screen(cx), "dashboard");
}

#[gpui::test]
fn a_dock_saved_closed_opens_so_the_nav_is_never_lost(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    let path = tmp.path().join("layout.json");
    let first = open(cx, &db, &path);
    first.ready(cx, 0);
    let mut layout = Layout::load(&path);
    layout.panels.get_mut(DOCK_KEY).unwrap()["left_dock"]["open"] = serde_json::json!(false);
    layout.save(&path).unwrap();
    let shell = open(cx, &db, &path);
    shell.ready(cx, 0);
    let dock = shell.main.read_with(cx, |m, _| m.dock().clone());
    assert!(dock.read_with(cx, |d, _| d.is_dock_open(DockPlacement::Left)));
    assert!(shell.find(cx, "nav-dashboard").is_some());
}

#[gpui::test]
fn the_project_tab_row_is_the_webs_and_each_phase_9_tab_opens_its_screen(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    let ids = seed(&db, &["Alpha"], &[]);
    let shell = open(cx, &db, &tmp.path().join("layout.json"));
    shell.ready(cx, 1);
    shell.click(cx, &format!("nav-project-{}", ids[0]));
    shell.wait(cx, "the tab row", |s, cx| {
        s.find(cx, "project-tab-terminal").is_some()
    });
    // In reading order (the row wraps on a narrow window), the web's `PANE_TABS`.
    let order = [
        "dashboard",
        "board",
        "workflows",
        "git",
        "files",
        "artifacts",
        "terminal",
        "settings",
    ];
    let at: Vec<_> = order
        .iter()
        .map(|t| {
            let o = shell
                .find(cx, &format!("project-tab-{t}"))
                .unwrap_or_else(|| panic!("no project-tab-{t}"))
                .origin;
            (o.y, o.x)
        })
        .collect();
    assert!(at.windows(2).all(|w| w[0] < w[1]), "tab row out of order");

    let screens = ["git-screen", "files-screen", "terminal-screen"];
    for tab in ["git", "files", "terminal"] {
        shell.click(cx, &format!("project-tab-{tab}"));
        let screen = format!("{tab}-screen");
        shell.wait(cx, &screen, |s, cx| s.find(cx, &screen).is_some());
        assert_eq!(shell.screen(cx), format!("projects/{}/{tab}", ids[0]));
        for other in screens.iter().filter(|o| **o != screen) {
            assert!(shell.find(cx, other).is_none(), "{other} on the {tab} tab");
        }
    }

    // The global Terminal is a verb (task 2968): its nav row reveals the dock
    // panel beside the screen, which and whose tab row stay as they were.
    shell.click(cx, "project-tab-files");
    shell.wait(cx, "files-screen", |s, cx| {
        s.find(cx, "files-screen").is_some() && s.find(cx, "terminal-screen").is_none()
    });
    let before = shell.screen(cx);
    shell.click(cx, "nav-terminal");
    shell.wait(cx, "the terminal panel", |s, cx| {
        s.find(cx, "terminal-panel").is_some()
    });
    assert_eq!(shell.screen(cx), before);
    assert!(shell.find(cx, "files-screen").is_some());
    assert!(shell.find(cx, "project-tab-terminal").is_some());
}

#[gpui::test]
fn the_header_carries_the_brand_and_its_hint_opens_the_switcher(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    seed(&db, &["Alpha"], &[]);
    let shell = open(cx, &db, &tmp.path().join("layout.json"));
    shell.ready(cx, 1);
    // The header band (task 2942) sits above the dock.
    let brand = shell.find(cx, "shell-brand").expect("the brand is drawn");
    let nav = shell.find(cx, "nav-dashboard").unwrap();
    assert!(brand.bottom() <= nav.top(), "brand {brand:?}, nav {nav:?}");
    shell.click(cx, "shell-hint");
    shell.wait(cx, "the switcher", |s, cx| {
        s.find(cx, "switcher-panel").is_some()
    });
    // The web's 40rem command palette.
    let panel = shell.find(cx, "switcher-panel").unwrap();
    assert_eq!(panel.size.width, gpui::px(640.));
}

#[gpui::test]
fn closing_the_switcher_over_the_nav_opens_no_nav_row(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    seed(&db, &["Alpha"], &[]);
    let shell = open(cx, &db, &tmp.path().join("layout.json"));
    shell.ready(cx, 1);
    let inbox = shell.find(cx, "nav-inbox").unwrap().center();
    shell.keys(cx, "cmd-k");
    shell.wait(cx, "the switcher", |s, cx| {
        s.find(cx, "switcher-panel").is_some()
    });
    // The backdrop takes the press; the row under it never sees the click.
    shell.visual(cx).simulate_click(inbox, Modifiers::none());
    shell.wait(cx, "the switcher to close", |s, cx| {
        s.find(cx, "switcher-panel").is_none()
    });
    assert_eq!(shell.screen(cx), "dashboard");
}
