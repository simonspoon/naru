//! Headless (GPUI TestPlatform) checks of the web's tiled, tabbed panes in the
//! native dock (task 2977): the default `talk` layout, closing a pane and
//! reopening it from the header's `⋯` menu, an older saved dock being replaced
//! once, Main coming back on a nav click, and a closed pane staying closed
//! across a relaunch.

mod common;

use gpui::{
    AppContext as _, Bounds, Entity, Modifiers, Pixels, TestAppContext, VisualTestContext,
    WindowHandle,
};
use gpui_component::Root;
use naru::core::Store;
use naru_desktop::data::Data;
use naru_desktop::layout::{Layout, Rect};
use naru_desktop::panes::{Pane, pane_panel};
use naru_desktop::{DOCK_KEY, Main};
use std::path::Path;
use std::sync::Once;
use std::time::{Duration, Instant};

fn isolate() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        // SAFETY: runs once, before any test body reads the environment.
        unsafe {
            std::env::set_var("SHELL", "/bin/sh");
            // The dashboard asks `claude agents`; never the real one.
            std::env::set_var("NARU_CLAUDE_BIN", "/nonexistent/naru-desktop-test-claude");
            let none = std::env::temp_dir().join("naru-desktop-test-no-transcripts");
            std::env::set_var("NARU_CC_PROJECTS_DIR", &none);
            std::env::set_var("NARU_CC_LEDGER", none.join("headless.jsonl"));
            std::env::set_var("NARU_SERVE_URL", "http://127.0.0.1:9");
        }
    });
}

struct Shell {
    window: WindowHandle<Root>,
    main: Entity<Main>,
}

fn seed(db: &Path) {
    let mut store = Store::open(db).unwrap();
    store
        .create_project("Alpha", None, None, None, None)
        .unwrap();
}

/// A layout file with a wide window and `dock` (none = the app's default).
fn save_layout(path: &Path, dock: Option<serde_json::Value>) {
    let mut layout = Layout {
        window: Some(Rect {
            x: 0.,
            y: 0.,
            w: 1600.,
            h: 1000.,
        }),
        ..Layout::default()
    };
    if let Some(dock) = dock {
        layout.panels.insert(DOCK_KEY.to_string(), dock);
    }
    layout.save(path).unwrap();
}

/// Opens the app as it launches: `naru_desktop::open_main`, no seeded dock.
fn open(cx: &mut TestAppContext, db: &Path, layout: &Path) -> Shell {
    isolate();
    cx.executor().allow_parking();
    let (window, main) = cx.update(|cx| {
        gpui_component::init(cx);
        naru_desktop::open_main(cx, Data::open(db.to_path_buf()), layout.to_path_buf())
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

    fn click(&self, cx: &mut TestAppContext, id: &str) {
        let at = self
            .find(cx, id)
            .unwrap_or_else(|| panic!("no element {id}"))
            .center();
        self.visual(cx).simulate_click(at, Modifiers::none());
    }

    fn shown(&self, cx: &mut TestAppContext, pane: Pane) -> bool {
        self.main.read_with(cx, |m, _| m.pane_shown(pane))
    }

    /// Waits for the dock to have drawn the shell (the nav and a pane).
    fn ready(&self, cx: &mut TestAppContext) {
        self.wait(cx, "the nav", |s, cx| s.find(cx, "nav-dashboard").is_some());
    }

    /// Closes a Chat / Whiteboard / Agents / Agent watcher / Projects panel
    /// as its tab's X does (`TabGroup::close`).
    fn close(&self, cx: &mut TestAppContext, pane: Pane) {
        let panel = cx.update(|cx| pane_panel(pane, cx)).expect("a panel");
        let dock = self.main.read_with(cx, |m, _| m.dock().clone());
        cx.update_window(self.window.into(), |_, window, cx| {
            dock.update(cx, |d, cx| d.remove_panel(panel, window, cx));
        })
        .unwrap();
        self.wait(cx, "the panel to close", |s, cx| !s.shown(cx, pane));
    }
}

fn names_in_saved_dock(path: &Path) -> Vec<String> {
    let dock = Layout::load(path).panels[DOCK_KEY].to_string();
    [
        "ScreenPanel",
        "ChatPanel",
        "WhiteboardPanel",
        "AgentsPanel",
        "TerminalPanel",
    ]
    .iter()
    .chain(["WatcherPanel", "ProjectsPanel"].iter())
    .filter(|n| dock.contains(&format!("\"{n}\"")))
    .map(|n| n.to_string())
    .collect()
}

#[gpui::test]
fn first_launch_shows_the_five_default_panels(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let (db, path) = (tmp.path().join("naru.db"), tmp.path().join("layout.json"));
    seed(&db);
    save_layout(&path, None);
    let shell = open(cx, &db, &path);
    shell.wait(cx, "the default panes", |s, cx| {
        [
            "dock-panel-main",
            "dock-panel-agents",
            "dock-panel-board",
            "dock-panel-chat",
        ]
        .iter()
        .all(|id| s.find(cx, id).is_some())
    });
    for pane in [
        Pane::Main,
        Pane::Agents,
        Pane::Terminal,
        Pane::Board,
        Pane::Chat,
    ] {
        assert!(shell.shown(cx, pane), "{pane:?} is open");
    }
    // Agent watcher and Projects start closed, as the web's.
    assert!(!shell.shown(cx, Pane::Watcher));
    assert!(!shell.shown(cx, Pane::Projects));
    // The terminal is the second tab of Agents' group: not drawn.
    assert!(shell.find(cx, "dock-panel-terminal").is_none());
    // Main is the first column's top, the whiteboard and the chat sit to its
    // right in that order.
    let main = shell.find(cx, "dock-panel-main").unwrap();
    let agents = shell.find(cx, "dock-panel-agents").unwrap();
    let board = shell.find(cx, "dock-panel-board").unwrap();
    let chat = shell.find(cx, "dock-panel-chat").unwrap();
    assert!(agents.origin.y > main.origin.y, "Agents under Main");
    assert!(
        main.size.height > agents.size.height * 1.5,
        "Main is 2/3 of the column: {:?} vs {:?}",
        main.size,
        agents.size
    );
    assert!(board.origin.x > main.origin.x + main.size.width - gpui::px(1.));
    assert!(chat.origin.x > board.origin.x + board.size.width - gpui::px(1.));
    let saved = names_in_saved_dock(&path);
    assert_eq!(saved.len(), 5, "{saved:?}");
    assert!(Layout::load(&path).panels[DOCK_KEY]["version"] == 2);
}

#[gpui::test]
fn a_closed_pane_is_reopened_from_the_menu_and_an_open_one_is_only_selected(
    cx: &mut TestAppContext,
) {
    let tmp = tempfile::tempdir().unwrap();
    let (db, path) = (tmp.path().join("naru.db"), tmp.path().join("layout.json"));
    seed(&db);
    save_layout(&path, None);
    let shell = open(cx, &db, &path);
    shell.ready(cx);
    shell.wait(cx, "the chat", |s, cx| {
        s.find(cx, "dock-panel-chat").is_some()
    });

    shell.close(cx, Pane::Chat);
    shell.wait(cx, "the chat to leave", |s, cx| {
        s.find(cx, "dock-panel-chat").is_none()
    });
    assert!(!names_in_saved_dock(&path).contains(&"ChatPanel".to_string()));

    shell.click(cx, "panels-menu");
    shell.wait(cx, "the menu", |s, cx| {
        s.find(cx, "panels-menu-projects").is_some()
    });
    for id in [
        "main", "chat", "board", "agents", "terminal", "watcher", "projects",
    ] {
        assert!(
            shell.find(cx, &format!("panels-menu-{id}")).is_some(),
            "{id}"
        );
    }
    shell.click(cx, "panels-menu-chat");
    shell.wait(cx, "the chat to return", |s, cx| {
        s.shown(cx, Pane::Chat) && s.find(cx, "dock-panel-chat").is_some()
    });
    assert!(!shell.main.read_with(cx, |m, _| m.panels_menu_open()));
    assert!(names_in_saved_dock(&path).contains(&"ChatPanel".to_string()));

    // An open one is selected, never added twice.
    shell.click(cx, "panels-menu");
    shell.wait(cx, "the menu", |s, cx| {
        s.find(cx, "panels-menu-main").is_some()
    });
    shell.click(cx, "panels-menu-main");
    shell.wait(cx, "the menu to close", |s, cx| {
        s.find(cx, "panels-menu-main").is_none()
    });
    let dock = Layout::load(&path).panels[DOCK_KEY].to_string();
    assert_eq!(dock.matches("\"ScreenPanel\"").count(), 1);

    // A panel that was never open is added, and its body draws.
    shell.click(cx, "panels-menu");
    shell.wait(cx, "the menu", |s, cx| {
        s.find(cx, "panels-menu-projects").is_some()
    });
    shell.click(cx, "panels-menu-projects");
    shell.wait(cx, "the projects panel", |s, cx| {
        s.find(cx, "dock-panel-projects").is_some() && s.find(cx, "projects-row-1").is_some()
    });
    assert!(shell.shown(cx, Pane::Projects));
}

#[gpui::test]
fn a_closed_pane_stays_closed_across_a_relaunch(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let (db, path) = (tmp.path().join("naru.db"), tmp.path().join("layout.json"));
    seed(&db);
    save_layout(&path, None);
    let shell = open(cx, &db, &path);
    shell.ready(cx);
    shell.wait(cx, "the board", |s, cx| {
        s.find(cx, "dock-panel-board").is_some()
    });
    shell.close(cx, Pane::Board);
    shell.wait(cx, "it to be saved", |_, _| {
        !names_in_saved_dock(&path).contains(&"WhiteboardPanel".to_string())
    });

    let again = open(cx, &db, &path);
    again.ready(cx);
    again.wait(cx, "the chat", |s, cx| {
        s.find(cx, "dock-panel-chat").is_some()
    });
    assert!(!again.shown(cx, Pane::Board));
    assert!(again.find(cx, "dock-panel-board").is_none());
    assert!(again.shown(cx, Pane::Main) && again.shown(cx, Pane::Chat));
}

#[gpui::test]
fn a_v1_saved_dock_gets_the_new_default_once(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let (db, path) = (tmp.path().join("naru.db"), tmp.path().join("layout.json"));
    seed(&db);
    let mut old = common::one_screen_dock();
    old["version"] = serde_json::json!(1);
    save_layout(&path, Some(old));
    let shell = open(cx, &db, &path);
    shell.wait(cx, "the default panes", |s, cx| {
        s.find(cx, "dock-panel-chat").is_some() && s.find(cx, "dock-panel-main").is_some()
    });
    for pane in [
        Pane::Main,
        Pane::Agents,
        Pane::Terminal,
        Pane::Board,
        Pane::Chat,
    ] {
        assert!(shell.shown(cx, pane), "{pane:?}");
    }
    assert!(Layout::load(&path).panels[DOCK_KEY]["version"] == 2);
}

#[gpui::test]
fn a_dock_without_main_loads_and_a_nav_click_brings_main_back(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let (db, path) = (tmp.path().join("naru.db"), tmp.path().join("layout.json"));
    seed(&db);
    // Main beside the nav in the center (a dock's last group cannot close, and
    // the nav cannot at all): the only close button in the window is Main's.
    let dock = serde_json::json!({
        "version": naru_desktop::DOCK_VERSION,
        "center": {
            "panel_name": "StackPanel",
            "children": [common::tabs(&["ScreenPanel"]), common::tabs(&["NavPanel"])],
            "info": { "stack": { "sizes": [500.0, 300.0], "axis": 0 } }
        }
    });
    save_layout(&path, Some(dock));
    let shell = open(cx, &db, &path);
    shell.ready(cx);
    shell.wait(cx, "main", |s, cx| s.find(cx, "dock-panel-main").is_some());
    shell.wait(cx, "the close button", |s, cx| {
        s.find(cx, "dock-tab-close-button").is_some()
    });
    shell.click(cx, "dock-tab-close-button");
    shell.wait(cx, "main to close", |s, cx| !s.shown(cx, Pane::Main));
    assert!(shell.find(cx, "dock-panel-main").is_none());
    assert!(!names_in_saved_dock(&path).contains(&"ScreenPanel".to_string()));

    // A saved dock with only the nav still loads (it is not replaced).
    shell.click(cx, "nav-inbox");
    shell.wait(cx, "main to return", |s, cx| {
        s.shown(cx, Pane::Main) && s.find(cx, "dock-panel-main").is_some()
    });
    assert_eq!(
        shell.main.read_with(cx, |m, _| m.layout().screen.clone()),
        "inbox"
    );
}

#[gpui::test]
fn a_pane_reopened_from_the_menu_loads_its_data(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let (db, path) = (tmp.path().join("naru.db"), tmp.path().join("layout.json"));
    {
        let mut store = Store::open(&db).unwrap();
        let p = store
            .create_project("Alpha", None, None, None, None)
            .unwrap();
        store
            .create_task(
                p.id,
                "a queued task",
                naru::core::Priority::Medium,
                &[],
                None,
                None,
                None,
                Some(naru::core::Status::Todo),
            )
            .unwrap();
    }
    // Only Main and the nav: neither the watcher nor the counts load on their
    // own, so what appears came from the reveal.
    save_layout(&path, Some(common::one_screen_dock()));
    let shell = open(cx, &db, &path);
    shell.ready(cx);
    assert!(
        shell
            .main
            .read_with(cx, |m, _| m.project_counts_of(1))
            .is_none()
    );
    assert!(!shell.main.read_with(cx, |m, _| m.watcher_loaded()));

    shell.click(cx, "panels-menu");
    shell.wait(cx, "the menu", |s, cx| {
        s.find(cx, "panels-menu-projects").is_some()
    });
    shell.click(cx, "panels-menu-projects");
    shell.wait(cx, "the counts", |s, cx| {
        s.main.read_with(cx, |m, _| m.project_counts_of(1)) == Some((0, 1, 0, 0))
    });

    shell.click(cx, "panels-menu");
    shell.wait(cx, "the menu", |s, cx| {
        s.find(cx, "panels-menu-agents").is_some()
    });
    shell.click(cx, "panels-menu-agents");
    shell.wait(cx, "the feed", |s, cx| {
        s.main.read_with(cx, |m, _| m.watcher_loaded())
    });
}

#[gpui::test]
fn only_the_shown_tab_of_a_group_is_underlined(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let (db, path) = (tmp.path().join("naru.db"), tmp.path().join("layout.json"));
    seed(&db);
    save_layout(&path, None);
    let shell = open(cx, &db, &path);
    shell.ready(cx);
    // Agents and Terminal share a group, Agents shown.
    shell.wait(cx, "agents underlined", |s, cx| {
        s.find(cx, "dock-tab-active-agents").is_some()
    });
    assert!(shell.find(cx, "dock-tab-active-terminal").is_none());
    // Click the Terminal tab (the second tab of the only two-tab group).
    shell.click(cx, "dock-tab-1");
    shell.wait(cx, "terminal underlined", |s, cx| {
        s.find(cx, "dock-tab-active-terminal").is_some()
    });
    assert!(shell.find(cx, "dock-tab-active-agents").is_none());
}

fn visible(shell: &Shell, cx: &mut TestAppContext, pane: Pane) -> bool {
    shell.main.read_with(cx, |m, _| m.pane_visible(pane))
}

#[gpui::test]
fn a_shown_pane_stays_visible_across_redraws_it_takes_no_part_in(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let (db, path) = (tmp.path().join("naru.db"), tmp.path().join("layout.json"));
    seed(&db);
    save_layout(&path, None);
    let shell = open(cx, &db, &path);
    shell.wait(cx, "the panes shown", |s, cx| {
        visible(s, cx, Pane::Board) && visible(s, cx, Pane::Chat)
    });
    // Main alone is dirty: its cached panels are not rendered again. The old
    // per-frame paint flag read false on the second of these and hid the view.
    for n in 0..6 {
        shell.main.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
        cx.update_window(shell.window.into(), |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        })
        .unwrap();
        assert!(visible(&shell, cx, Pane::Board), "board after redraw {n}");
        assert!(visible(&shell, cx, Pane::Chat), "chat after redraw {n}");
    }
}

#[gpui::test]
fn a_whiteboard_behind_another_tab_is_not_visible(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let (db, path) = (tmp.path().join("naru.db"), tmp.path().join("layout.json"));
    seed(&db);
    // Whiteboard and Chat share a group, Whiteboard first.
    let mut dock = common::one_screen_dock();
    dock["center"]["children"] = serde_json::json!([
        common::tabs(&["ScreenPanel"]),
        common::tabs(&["WhiteboardPanel", "ChatPanel"])
    ]);
    dock["center"]["info"]["stack"]["sizes"] = serde_json::json!([300.0, 300.0]);
    save_layout(&path, Some(dock));
    let shell = open(cx, &db, &path);
    shell.wait(cx, "the whiteboard shown", |s, cx| {
        visible(s, cx, Pane::Board)
    });
    assert!(!visible(&shell, cx, Pane::Chat));
    shell.click(cx, "dock-tab-1");
    shell.wait(cx, "chat shown", |s, cx| visible(s, cx, Pane::Chat));
    shell.wait(cx, "whiteboard hidden", |s, cx| {
        !visible(s, cx, Pane::Board)
    });
    // Closed, a pane is not visible either.
    shell.close(cx, Pane::Chat);
    assert!(!visible(&shell, cx, Pane::Chat));
}

#[gpui::test]
fn the_header_toggles_the_right_dock_and_the_tab_bars_do_not(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let (db, path) = (tmp.path().join("naru.db"), tmp.path().join("layout.json"));
    seed(&db);
    save_layout(&path, None);
    let shell = open(cx, &db, &path);
    shell.ready(cx);
    // No right dock yet: no header toggle for it.
    assert!(shell.find(cx, "dock-toggle-right").is_none());
    // Projects opens in a new right dock.
    shell.click(cx, "panels-menu");
    shell.wait(cx, "the menu", |s, cx| {
        s.find(cx, "panels-menu-projects").is_some()
    });
    shell.click(cx, "panels-menu-projects");
    shell.wait(cx, "the projects panel and its toggle", |s, cx| {
        s.find(cx, "dock-panel-projects").is_some() && s.find(cx, "dock-toggle-right").is_some()
    });
    // The toggle sits at the header's right end, right of "Go to".
    let toggle = shell.find(cx, "dock-toggle-right").unwrap();
    let hint = shell.find(cx, "shell-hint").unwrap();
    assert!(toggle.origin.x > hint.origin.x);
    // gpui-component's tab-bar toggles are gone, for every dock.
    for at in ["Left", "Right", "Bottom"] {
        assert!(
            shell.find(cx, &format!("dock-toggle-{at}")).is_none(),
            "{at}"
        );
    }
    shell.click(cx, "dock-toggle-right");
    shell.wait(cx, "the right dock closed", |s, cx| {
        s.find(cx, "dock-panel-projects").is_none()
    });
    assert!(shell.find(cx, "dock-toggle-right").is_some());
    shell.click(cx, "dock-toggle-right");
    shell.wait(cx, "the right dock open", |s, cx| {
        s.find(cx, "dock-panel-projects").is_some()
    });
}
