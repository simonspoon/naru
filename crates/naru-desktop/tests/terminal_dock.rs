//! Checks of the docked terminal panel (task 2968): `terminal` is a verb that
//! reveals the Global scope's shells in a right-dock panel beside the routed
//! screen, which stays where it was; closing the panel ends no shell; the
//! dock with the panel round-trips through the layout file.

mod common;

use gpui::{
    AppContext as _, Bounds, Entity, Focusable as _, Modifiers, Pixels, TestAppContext,
    VisualTestContext, WindowHandle,
};
use gpui_component::Root;
use gpui_component::dock::DockPlacement;
use naru::core::Store;
use naru_desktop::Main;
use naru_desktop::data::Data;
use naru_desktop::layout::Layout;
use naru_desktop::terminal::dock::terminal_panel;
use naru_desktop::terminal::{Scope, TerminalView};
use std::path::Path;
use std::sync::Once;
use std::time::{Duration, Instant};

fn plain_shell() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        // SAFETY: runs once, before any test body reads the environment.
        unsafe {
            std::env::set_var("SHELL", "/bin/sh");
            // The dashboard asks `claude agents`; never the real one.
            std::env::set_var("NARU_CLAUDE_BIN", "/nonexistent/naru-desktop-test-claude");
            // ...nor the real `~/.claude` transcripts, nor the network.
            let none = std::env::temp_dir().join("naru-desktop-test-no-transcripts");
            std::env::set_var("NARU_CC_PROJECTS_DIR", &none);
            std::env::set_var("NARU_CC_LEDGER", none.join("headless.jsonl"));
            std::env::set_var("NARU_CC_TOKEN", "test");
            std::env::set_var("NARU_CC_USAGE_URL", "http://127.0.0.1:9/");
        }
    });
}

fn has_line(text: &str, line: &str) -> bool {
    text.lines().any(|l| l.trim() == line)
}

struct Shell {
    window: WindowHandle<Root>,
    main: Entity<Main>,
}

fn seed(db: &Path, folder: &Path) {
    let mut store = Store::open(db).unwrap();
    store
        .create_project("Alpha", None, None, Some(folder.to_str().unwrap()), None)
        .unwrap();
}

fn open(cx: &mut TestAppContext, db: &Path, layout: &Path) -> Shell {
    plain_shell();
    cx.executor().allow_parking();
    let (window, main) = cx.update(|cx| {
        gpui_component::init(cx);
        common::open_main(cx, Data::open(db.to_path_buf()), layout.to_path_buf())
            .expect("open the main window")
    });
    Shell { window, main }
}

fn save_screen(path: &Path, screen: &str) {
    Layout {
        screen: screen.into(),
        ..Layout::default()
    }
    .save(path)
    .unwrap();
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

    fn view(&self, cx: &mut TestAppContext, scope: Scope) -> Option<Entity<TerminalView>> {
        self.main.read_with(cx, |m, _| m.terminal_view(scope))
    }

    fn text(&self, cx: &mut TestAppContext, scope: Scope) -> String {
        let view = self.view(cx, scope).expect("a terminal view");
        view.read_with(cx, |v, _| v.text())
    }

    fn run(&self, cx: &mut TestAppContext, scope: Scope, line: &str, done: impl Fn(&str) -> bool) {
        self.visual(cx).simulate_input(line);
        self.visual(cx).simulate_keystrokes("enter");
        self.wait(cx, line, |s, cx| done(&s.text(cx, scope)));
    }

    /// Waits for the dashboard's nav and the panel's prompt.
    fn panel_ready(&self, cx: &mut TestAppContext) {
        self.wait(cx, "the panel's grid", |s, cx| {
            s.view(cx, Scope::Global).is_some() && s.find(cx, "terminal-grid").is_some()
        });
        self.wait(cx, "the prompt", |s, cx| {
            !s.text(cx, Scope::Global).is_empty()
        });
    }

    fn screen(&self, cx: &mut TestAppContext) -> String {
        self.main.read_with(cx, |m, _| m.screen())
    }

    fn pid(&self, cx: &mut TestAppContext, scope: Scope) -> Option<u32> {
        self.view(cx, scope)
            .and_then(|v| v.read_with(cx, |v, _| v.pid()))
    }

    fn right_open(&self, cx: &mut TestAppContext) -> bool {
        let dock = self.main.read_with(cx, |m, _| m.dock().clone());
        dock.read_with(cx, |d, _| d.is_dock_open(DockPlacement::Right))
    }

    /// Closes the docked terminal panel as its tab's close button does.
    fn close_panel(&self, cx: &mut TestAppContext) {
        let panel = cx.update(|cx| terminal_panel(cx)).expect("the panel");
        let dock = self.main.read_with(cx, |m, _| m.dock().clone());
        cx.update_window(self.window.into(), |_, window, cx| {
            dock.update(cx, |d, cx| d.remove_panel(panel, window, cx));
        })
        .unwrap();
    }
}

#[gpui::test]
fn nav_terminal_reveals_the_panel_beside_the_screen_and_its_shell_answers(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let (db, layout) = (tmp.path().join("naru.db"), tmp.path().join("layout.json"));
    seed(&db, tmp.path());
    save_screen(&layout, "dashboard");
    let shell = open(cx, &db, &layout);
    shell.wait(cx, "the nav", |s, cx| s.find(cx, "nav-terminal").is_some());
    assert!(shell.find(cx, "terminal-panel").is_none());
    assert!(!shell.right_open(cx));
    shell.click(cx, "nav-terminal");
    shell.panel_ready(cx);
    assert!(shell.find(cx, "terminal-panel").is_some());
    assert!(shell.right_open(cx));
    // The screen, its heading and the nav stay where they were.
    assert_eq!(shell.screen(cx), "dashboard");
    assert_eq!(Layout::load(&layout).screen, "dashboard");
    assert!(shell.find(cx, "screen-title").is_some());
    assert!(shell.find(cx, "nav-dashboard").is_some());
    // The active pane has the keyboard: typing reaches the panel's shell.
    shell.run(cx, Scope::Global, "echo markdk1", |t| {
        has_line(t, "markdk1")
    });
}

#[gpui::test]
fn closing_the_panel_keeps_the_shell_and_reopening_shows_the_same_one(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let (db, layout) = (tmp.path().join("naru.db"), tmp.path().join("layout.json"));
    seed(&db, tmp.path());
    save_screen(&layout, "dashboard");
    let shell = open(cx, &db, &layout);
    shell.wait(cx, "the nav", |s, cx| s.find(cx, "nav-terminal").is_some());
    shell.click(cx, "nav-terminal");
    shell.panel_ready(cx);
    shell.run(cx, Scope::Global, "echo markdk2", |t| {
        has_line(t, "markdk2")
    });
    let pid = shell.pid(cx, Scope::Global).unwrap();

    shell.close_panel(cx);
    shell.wait(cx, "the panel to close", |s, cx| {
        s.find(cx, "terminal-panel").is_none()
    });
    assert_eq!(shell.pid(cx, Scope::Global), Some(pid));

    shell.click(cx, "nav-terminal");
    shell.wait(cx, "the panel again", |s, cx| {
        s.find(cx, "terminal-grid").is_some()
    });
    assert_eq!(shell.pid(cx, Scope::Global), Some(pid));
    assert!(has_line(&shell.text(cx, Scope::Global), "markdk2"));
    assert_eq!(shell.screen(cx), "dashboard");
}

#[gpui::test]
fn a_project_terminal_tab_works_beside_the_panel(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let (db, layout) = (tmp.path().join("naru.db"), tmp.path().join("layout.json"));
    let folder = tmp.path().join("proj");
    std::fs::create_dir_all(&folder).unwrap();
    seed(&db, &folder);
    save_screen(&layout, "projects/1/terminal");
    let shell = open(cx, &db, &layout);
    let project = Scope::Project(1);
    shell.wait(cx, "the project's shell", |s, cx| {
        s.view(cx, project).is_some() && s.find(cx, "terminal-grid").is_some()
    });
    shell.wait(cx, "the prompt", |s, cx| !s.text(cx, project).is_empty());
    shell.click(cx, "nav-terminal");
    shell.wait(cx, "the global shell", |s, cx| {
        s.view(cx, Scope::Global).is_some() && !s.text(cx, Scope::Global).is_empty()
    });
    // The screen is still the project's tab.
    assert_eq!(shell.screen(cx), "projects/1/terminal");
    let (global, mine) = (
        shell.pid(cx, Scope::Global).unwrap(),
        shell.pid(cx, project).unwrap(),
    );
    assert_ne!(global, mine);
    // The panel took the keyboard; typing goes to the Global shell, and a
    // click on the project's own grid sends the next line there.
    shell.run(cx, Scope::Global, "echo markdk3g", |t| {
        has_line(t, "markdk3g")
    });
    assert!(!has_line(&shell.text(cx, project), "markdk3g"));
    let focus = shell.view(cx, project).unwrap();
    cx.update_window(shell.window.into(), |_, window, cx| {
        let handle = focus.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
    })
    .unwrap();
    shell.run(cx, project, "echo markdk3p", |t| has_line(t, "markdk3p"));
    assert!(!has_line(&shell.text(cx, Scope::Global), "markdk3p"));
}

#[gpui::test]
fn the_dock_with_the_panel_round_trips_through_the_layout(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let (db, layout) = (tmp.path().join("naru.db"), tmp.path().join("layout.json"));
    seed(&db, tmp.path());
    save_screen(&layout, "dashboard");
    let first = open(cx, &db, &layout);
    first.wait(cx, "the nav", |s, cx| s.find(cx, "nav-terminal").is_some());
    first.click(cx, "nav-terminal");
    first.panel_ready(cx);
    first.wait(cx, "the dock to be saved", |_, _| {
        serde_json::to_string(&Layout::load(&layout).panels)
            .unwrap()
            .contains("TerminalPanel")
    });

    // The next launch restores the panel (and starts its shells) with no click.
    let second = open(cx, &db, &layout);
    second.panel_ready(cx);
    assert!(second.find(cx, "terminal-panel").is_some());
    assert!(second.right_open(cx));
    assert_eq!(second.screen(cx), "dashboard");
}

#[gpui::test]
fn a_terminal_screen_saved_by_an_older_build_opens_the_dashboard_and_the_panel(
    cx: &mut TestAppContext,
) {
    let tmp = tempfile::tempdir().unwrap();
    let (db, layout) = (tmp.path().join("naru.db"), tmp.path().join("layout.json"));
    seed(&db, tmp.path());
    save_screen(&layout, "terminal");
    let shell = open(cx, &db, &layout);
    shell.panel_ready(cx);
    assert_eq!(shell.screen(cx), "dashboard");
    assert!(shell.find(cx, "terminal-panel").is_some());
    shell.wait(cx, "the migrated screen to be saved", |_, _| {
        Layout::load(&layout).screen == "dashboard"
    });
}
