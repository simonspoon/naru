//! Headless (GPUI TestPlatform) checks of the saved dock layouts in the shell
//! header (task 2981): the built-ins' buttons, switching the arrangement, the
//! `+` name input, the `⋮` menu, and the store surviving a relaunch.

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
            std::env::set_var("NARU_CC_TOKEN", "test");
            std::env::set_var("NARU_CC_USAGE_URL", "http://127.0.0.1:9/");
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

fn store_of(path: &Path) -> naru_desktop::dock_layouts::Store {
    let layout = Layout::load(path);
    naru_desktop::dock_layouts::Store::load(
        layout.panels.get(naru_desktop::dock_layouts::LAYOUTS_KEY),
        None,
    )
}

fn ids(path: &Path) -> Vec<String> {
    store_of(path)
        .layouts
        .iter()
        .map(|l| l.id.clone())
        .collect()
}

fn launch(
    cx: &mut TestAppContext,
) -> (
    tempfile::TempDir,
    std::path::PathBuf,
    std::path::PathBuf,
    Shell,
) {
    let tmp = tempfile::tempdir().unwrap();
    let (db, path) = (tmp.path().join("naru.db"), tmp.path().join("layout.json"));
    seed(&db);
    save_layout(&path, None);
    let shell = open(cx, &db, &path);
    shell.wait(cx, "the default panes", |s, cx| {
        s.find(cx, "dock-panel-chat").is_some() && s.find(cx, "layout-talk").is_some()
    });
    (tmp, db, path, shell)
}

#[gpui::test]
fn the_header_shows_the_built_in_layouts_with_talk_active(cx: &mut TestAppContext) {
    let (_tmp, _db, path, shell) = launch(cx);
    for id in [
        "layout-talk",
        "layout-review",
        "layout-build",
        "layout-add",
        "layout-reset",
        "layout-menu",
        "panels-menu",
    ] {
        assert!(shell.find(cx, id).is_some(), "{id}");
    }
    // The bar sits left of the panels button, which left the right cluster.
    let menu = shell.find(cx, "layout-menu").unwrap();
    let panels = shell.find(cx, "panels-menu").unwrap();
    let hint = shell.find(cx, "shell-hint").unwrap();
    assert!(menu.origin.x < panels.origin.x && panels.origin.x < hint.origin.x);
    // The first launch saved the store with Talk's arrangement.
    let store = store_of(&path);
    assert_eq!(store.active, "talk");
    assert!(store.layouts[0].state.is_some());
}

#[gpui::test]
fn selecting_a_layout_swaps_the_arrangement_and_edits_land_in_it(cx: &mut TestAppContext) {
    let (_tmp, _db, path, shell) = launch(cx);
    // Review: Main, Whiteboard and Chat; no Agents.
    shell.click(cx, "layout-review");
    shell.wait(cx, "review", |s, cx| {
        s.find(cx, "dock-panel-agents").is_none() && s.find(cx, "dock-panel-chat").is_some()
    });
    assert!(!shell.shown(cx, Pane::Agents) && !shell.shown(cx, Pane::Terminal));
    let board = shell.find(cx, "dock-panel-board").unwrap();
    let chat = shell.find(cx, "dock-panel-chat").unwrap();
    assert!(chat.origin.y > board.origin.y, "Chat under the Whiteboard");
    assert_eq!(store_of(&path).active, "review");

    // Build: Agents and Terminal stacked, both drawn.
    shell.click(cx, "layout-build");
    shell.wait(cx, "build", |s, cx| {
        s.find(cx, "dock-panel-agents").is_some() && s.find(cx, "dock-panel-terminal").is_some()
    });
    assert!(shell.find(cx, "dock-panel-board").is_none());

    // An edit (closing the chat) lands in Build, not in Talk.
    shell.close(cx, Pane::Chat);
    shell.wait(cx, "it to be saved", |_, _| {
        let s = store_of(&path);
        !s.layouts[2]
            .state
            .as_ref()
            .unwrap()
            .to_string()
            .contains("ChatPanel")
    });
    shell.click(cx, "layout-talk");
    shell.wait(cx, "talk", |s, cx| {
        s.find(cx, "dock-panel-chat").is_some() && s.find(cx, "dock-panel-board").is_some()
    });
    shell.click(cx, "layout-build");
    shell.wait(cx, "build again", |s, cx| {
        s.find(cx, "dock-panel-agents").is_some()
    });
    assert!(
        shell.find(cx, "dock-panel-chat").is_none(),
        "Build kept its edit"
    );

    // Reset puts Build back to its preset: Chat returns.
    shell.click(cx, "layout-reset");
    shell.wait(cx, "the preset", |s, cx| {
        s.find(cx, "dock-panel-chat").is_some() && s.find(cx, "dock-panel-agents").is_some()
    });
}

#[gpui::test]
fn plus_saves_the_arrangement_under_a_name_and_escape_cancels(cx: &mut TestAppContext) {
    let (_tmp, _db, path, shell) = launch(cx);
    shell.click(cx, "layout-add");
    shell.wait(cx, "the input", |s, cx| {
        s.find(cx, "layout-name-input").is_some()
    });
    assert!(shell.find(cx, "layout-add").is_none());
    shell.visual(cx).simulate_keystrokes("escape");
    shell.wait(cx, "the input to go", |s, cx| {
        s.find(cx, "layout-name-input").is_none() && s.find(cx, "layout-add").is_some()
    });
    assert_eq!(ids(&path).len(), 3);

    shell.click(cx, "layout-add");
    shell.wait(cx, "the input", |s, cx| {
        s.find(cx, "layout-name-input").is_some()
    });
    shell.visual(cx).simulate_input("Mine");
    shell.visual(cx).simulate_keystrokes("enter");
    shell.wait(cx, "the new layout", |_, _| ids(&path).len() == 4);
    let store = store_of(&path);
    assert_eq!(store.layouts[3].name, "Mine");
    assert_eq!(store.active, store.layouts[3].id);
    assert!(!store.layouts[3].builtin);
    // A user layout has no reset.
    shell.wait(cx, "its button", |s, cx| {
        s.find(cx, &format!("layout-{}", store.active)).is_some()
            && s.find(cx, "layout-reset").is_none()
    });
}

#[gpui::test]
fn the_menu_renames_moves_and_deletes_and_survives_a_relaunch(cx: &mut TestAppContext) {
    let (_tmp, db, path, shell) = launch(cx);
    shell.click(cx, "layout-menu");
    shell.wait(cx, "the menu", |s, cx| {
        s.find(cx, "layout-menu-restore").is_some()
    });
    for id in ["rename", "delete", "move-left", "move-right", "restore"] {
        assert!(
            shell.find(cx, &format!("layout-menu-{id}")).is_some(),
            "{id}"
        );
    }
    assert!(shell.main.read_with(cx, |m, _| m.layout_menu_open()));

    // Move right: Talk swaps with Review.
    shell.click(cx, "layout-menu-move-right");
    shell.wait(cx, "the move", |_, _| {
        ids(&path) == ["review", "talk", "build"]
    });

    // Rename in place.
    shell.click(cx, "layout-menu-rename");
    shell.wait(cx, "the rename input", |s, cx| {
        s.find(cx, "layout-name-input").is_some()
    });
    shell.visual(cx).simulate_keystrokes("cmd-a");
    shell.visual(cx).simulate_input("Chat");
    shell.visual(cx).simulate_keystrokes("enter");
    shell.wait(cx, "the rename", |_, _| {
        store_of(&path).layouts[1].name == "Chat"
    });

    // Delete Build (select it, then delete): Talk-first fallback.
    shell.click(cx, "layout-build");
    shell.wait(cx, "build", |s, cx| {
        s.find(cx, "dock-panel-terminal").is_some()
    });
    shell.click(cx, "layout-menu");
    shell.wait(cx, "the menu", |s, cx| {
        s.find(cx, "layout-menu-delete").is_some()
    });
    shell.click(cx, "layout-menu-delete");
    shell.wait(cx, "the delete", |_, _| ids(&path) == ["review", "talk"]);
    assert_eq!(store_of(&path).active, "review");

    // Relaunch: the store and the active layout are kept.
    let again = open(cx, &db, &path);
    again.wait(cx, "the bar", |s, cx| s.find(cx, "layout-review").is_some());
    assert!(again.find(cx, "layout-build").is_none());
    assert!(again.find(cx, "layout-talk").is_some());
    again.wait(cx, "review", |s, cx| {
        s.find(cx, "dock-panel-chat").is_some() && s.find(cx, "dock-panel-agents").is_none()
    });
    // Restore brings Build back.
    again.click(cx, "layout-menu");
    again.wait(cx, "the menu", |s, cx| {
        s.find(cx, "layout-menu-restore").is_some()
    });
    again.click(cx, "layout-menu-restore");
    again.wait(cx, "restore", |_, _| {
        ids(&path) == ["review", "talk", "build"]
    });
}

#[gpui::test]
fn an_existing_saved_dock_becomes_talks_arrangement(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let (db, path) = (tmp.path().join("naru.db"), tmp.path().join("layout.json"));
    seed(&db);
    save_layout(&path, Some(common::one_screen_dock()));
    let shell = open(cx, &db, &path);
    shell.ready(cx);
    shell.wait(cx, "the bar", |s, cx| s.find(cx, "layout-talk").is_some());
    // The person's one-screen dock stays: no chat, no board.
    assert!(shell.find(cx, "dock-panel-chat").is_none());
    let store = store_of(&path);
    assert_eq!(store.active, "talk");
    assert!(
        !store.layouts[0]
            .state
            .as_ref()
            .unwrap()
            .to_string()
            .contains("ChatPanel")
    );
    // Review is still its preset and opens with the panes.
    shell.click(cx, "layout-review");
    shell.wait(cx, "review", |s, cx| {
        s.find(cx, "dock-panel-chat").is_some()
    });
}
