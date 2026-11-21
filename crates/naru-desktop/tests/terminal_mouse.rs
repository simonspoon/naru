//! Checks of the Terminal's mouse reporting (task 2968): a program that asked
//! for mouse events gets presses, releases, motion and the wheel as xterm
//! reports in a headless GPUI window, and with the mode off the same click
//! selects instead (the encoder's table is `input.rs`'s unit tests).

mod common;

use gpui::{
    AppContext as _, Entity, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    ScrollDelta, ScrollEvent, TestAppContext, VisualTestContext, WindowHandle, point,
};
use gpui_component::Root;
use naru::core::Store;
use naru_desktop::Main;
use naru_desktop::data::Data;
use naru_desktop::layout::Layout;
use naru_desktop::terminal::{Scope, TerminalView};
use std::path::Path;
use std::sync::Once;
use std::time::{Duration, Instant};

fn plain_shell() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        // SAFETY: runs once, before any test body reads the environment.
        unsafe { std::env::set_var("SHELL", "/bin/sh") };
    });
}

struct Shell {
    window: WindowHandle<Root>,
    main: Entity<Main>,
}

fn open(cx: &mut TestAppContext, dir: &Path) -> Shell {
    plain_shell();
    cx.executor().allow_parking();
    let (db, folder) = (dir.join("naru.db"), dir.join("proj"));
    std::fs::create_dir_all(&folder).unwrap();
    Store::open(&db)
        .unwrap()
        .create_project("Alpha", None, None, Some(folder.to_str().unwrap()), None)
        .unwrap();
    let layout = dir.join("layout.json");
    Layout {
        screen: "projects/1/terminal".into(),
        ..Layout::default()
    }
    .save(&layout)
    .unwrap();
    let (window, main) = cx.update(|cx| {
        gpui_component::init(cx);
        common::open_main(cx, Data::open(db), layout).expect("open the main window")
    });
    let shell = Shell { window, main };
    shell.wait(cx, "the prompt", |s, cx| {
        s.view(cx)
            .is_some_and(|v| !v.read_with(cx, |v, _| v.text()).is_empty())
    });
    shell
}

const SCOPE: Scope = Scope::Project(1);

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

    fn view(&self, cx: &mut TestAppContext) -> Option<Entity<TerminalView>> {
        self.main.read_with(cx, |m, _| m.terminal_view(SCOPE))
    }

    fn with<R>(&self, cx: &mut TestAppContext, f: impl FnOnce(&TerminalView) -> R) -> R {
        let view = self.view(cx).expect("a terminal view");
        view.read_with(cx, |v, _| f(v))
    }

    fn text(&self, cx: &mut TestAppContext) -> String {
        self.with(cx, |v| v.text())
    }

    fn run(&self, cx: &mut TestAppContext, line: &str, done: impl Fn(&str) -> bool) {
        self.visual(cx).simulate_input(line);
        self.visual(cx).simulate_keystrokes("enter");
        self.wait(cx, line, |s, cx| done(&s.text(cx)));
    }
}

fn has_line(text: &str, line: &str) -> bool {
    text.lines().any(|l| l.trim_end() == line)
}

/// The row of the line `line` and a column on it, as a window point.
fn click_point(
    shell: &Shell,
    cx: &mut TestAppContext,
    line: &str,
    col: usize,
) -> (usize, gpui::Point<gpui::Pixels>) {
    let text = shell.text(cx);
    let row = text.lines().position(|l| l.trim_end() == line).unwrap();
    (row, shell.with(cx, |v| v.cell_center(row, col)).unwrap())
}

fn press(
    button: MouseButton,
    at: gpui::Point<gpui::Pixels>,
    modifiers: Modifiers,
) -> MouseDownEvent {
    MouseDownEvent {
        button,
        position: at,
        modifiers,
        click_count: 1,
        first_mouse: false,
    }
}

fn release(
    button: MouseButton,
    at: gpui::Point<gpui::Pixels>,
    modifiers: Modifiers,
) -> MouseUpEvent {
    MouseUpEvent {
        button,
        position: at,
        modifiers,
        click_count: 1,
    }
}

#[gpui::test]
fn a_program_with_mouse_mode_on_gets_reports_and_nothing_is_selected(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let shell = open(cx, tmp.path());
    // SGR click + all-motion reporting; the tty echoes what the program reads.
    shell.run(
        cx,
        "printf '\\033[?1003h\\033[?1006h'; echo armed; cat",
        |t| has_line(t, "armed"),
    );
    let (row, at) = click_point(&shell, cx, "armed", 2);
    let mut visual = shell.visual(cx);
    visual.simulate_event(press(MouseButton::Left, at, Modifiers::none()));
    visual.simulate_event(release(MouseButton::Left, at, Modifiers::none()));
    let (x, y) = (3, row + 1);
    let want = format!("^[[<0;{x};{y}M^[[<0;{x};{y}m");
    shell.wait(cx, "the press and release reports", |s, cx| {
        s.text(cx).replace('\n', "").contains(&want)
    });
    // Nothing was selected.
    assert_eq!(shell.with(cx, |v| v.selected_text()), None);

    // The right button is 2, the wheel up 64 (one per line), motion 35 once per cell.
    let mut visual = shell.visual(cx);
    visual.simulate_event(press(MouseButton::Right, at, Modifiers::none()));
    visual.simulate_event(release(MouseButton::Right, at, Modifiers::none()));
    visual.simulate_event(ScrollEvent {
        position: at,
        delta: ScrollDelta::Lines(point(0., 2.)),
        ..Default::default()
    });
    let moved = shell.with(cx, |v| v.cell_center(row, 6)).unwrap();
    for _ in 0..3 {
        visual.simulate_event(MouseMoveEvent {
            position: moved,
            pressed_button: None,
            modifiers: Modifiers::none(),
        });
    }
    shell.wait(cx, "the right click, the wheel and the motion", |s, cx| {
        let t = s.text(cx).replace('\n', "");
        t.contains(&format!("^[[<2;{x};{y}M^[[<2;{x};{y}m"))
            && t.matches("^[[<64;").count() == 2
            && t.matches(&format!("^[[<35;7;{y}M")).count() == 1
    });

    // Shift forces a selection: a shift double click picks the word, no report.
    let (_, at) = click_point(&shell, cx, "armed", 2);
    let shift = Modifiers::shift();
    let before = shell.text(cx).replace('\n', "").matches("^[[<").count();
    let mut visual = shell.visual(cx);
    for click_count in [1, 2] {
        visual.simulate_event(MouseDownEvent {
            click_count,
            ..press(MouseButton::Left, at, shift)
        });
        visual.simulate_event(MouseUpEvent {
            click_count,
            ..release(MouseButton::Left, at, shift)
        });
    }
    shell.wait(cx, "the shift selection", |s, cx| {
        s.with(cx, |v| v.selected_text()).as_deref() == Some("armed")
    });
    assert_eq!(
        shell.text(cx).replace('\n', "").matches("^[[<").count(),
        before
    );
}

#[gpui::test]
fn with_mouse_mode_off_the_same_click_selects_and_reports_nothing(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let shell = open(cx, tmp.path());
    shell.run(cx, "echo 'alpha SEL-WORD omega'", |t| {
        has_line(t, "alpha SEL-WORD omega")
    });
    let (_, at) = click_point(&shell, cx, "alpha SEL-WORD omega", 8);
    let mut visual = shell.visual(cx);
    for click_count in [1, 2] {
        visual.simulate_event(MouseDownEvent {
            click_count,
            ..press(MouseButton::Left, at, Modifiers::none())
        });
        visual.simulate_event(MouseUpEvent {
            click_count,
            ..release(MouseButton::Left, at, Modifiers::none())
        });
    }
    shell.wait(cx, "the selection", |s, cx| {
        s.with(cx, |v| v.selected_text()).as_deref() == Some("SEL-WORD")
    });
    assert!(!shell.text(cx).contains("^[[<"));
}
