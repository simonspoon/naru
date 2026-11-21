//! Checks of the Terminal's selection, clipboard and scrollback (task 2936):
//! the pure rules (`selection.rs`, `input.rs`, the snapshot read through the
//! scrollback offset) and the screen in a headless GPUI window (the wheel and
//! Shift-PageUp scroll back, input jumps to the bottom, a double click and
//! Cmd-C copy a word, Cmd-V pastes into the shell).

mod common;

use alacritty_terminal::event::VoidListener;
use alacritty_terminal::grid::Scroll;
use alacritty_terminal::index::Side;
use alacritty_terminal::selection::SelectionType;
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::vte::ansi::Processor;
use gpui::{
    AppContext as _, ClipboardItem, Entity, Keystroke, Modifiers, MouseButton, MouseDownEvent,
    MouseUpEvent, ScrollDelta, ScrollEvent, TestAppContext, VisualTestContext, WindowHandle, point,
};
use gpui_component::Root;
use naru::core::Store;
use naru_desktop::Main;
use naru_desktop::data::Data;
use naru_desktop::layout::Layout;
use naru_desktop::terminal::grid::{Palette, snapshot};
use naru_desktop::terminal::input::{Clip, Wheel, clipboard_key, scroll_key, wheel, wheel_lines};
use naru_desktop::terminal::pty::Size;
use naru_desktop::terminal::selection::{begin, cell_at, extend, kind, selected_text};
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

fn palette() -> Palette {
    Palette {
        fg: gpui::hsla(0., 0., 0.9, 1.),
        bg: gpui::hsla(0., 0., 0.1, 1.),
        cursor: gpui::hsla(0.5, 1., 0.5, 1.),
    }
}

fn term(cols: u16, rows: u16, bytes: &[u8]) -> Term<VoidListener> {
    let size = Size { cols, rows };
    let mut term = Term::new(Config::default(), &size, VoidListener);
    let mut parser: Processor = Processor::default();
    parser.advance(&mut term, bytes);
    term
}

#[test]
fn a_click_count_picks_a_range_a_word_or_a_line() {
    assert_eq!(kind(1), SelectionType::Simple);
    assert_eq!(kind(2), SelectionType::Semantic);
    assert_eq!(kind(3), SelectionType::Lines);
    let mut t = term(30, 3, b"alpha beta-gamma delta\r\nnext");
    // A double click inside "beta-gamma": the whole word ('-' is not a break).
    begin(&mut t, kind(2), 0, 9, Side::Left);
    assert_eq!(selected_text(&t).as_deref(), Some("beta-gamma"));
    // A triple click: the line.
    begin(&mut t, kind(3), 0, 2, Side::Left);
    assert_eq!(
        selected_text(&t)
            .map(|s| s.trim_end().to_string())
            .as_deref(),
        Some("alpha beta-gamma delta")
    );
    // A press and a drag: exactly the cells covered.
    begin(&mut t, kind(1), 0, 0, Side::Left);
    assert_eq!(selected_text(&t), None, "a bare click selects nothing");
    extend(&mut t, 0, 4, Side::Right);
    assert_eq!(selected_text(&t).as_deref(), Some("alpha"));
    // Across lines, upward drags included.
    begin(&mut t, kind(1), 1, 2, Side::Right);
    extend(&mut t, 0, 17, Side::Left);
    assert_eq!(selected_text(&t).as_deref(), Some("delta\nnex"));
}

#[test]
fn a_pointer_maps_to_a_clamped_cell_and_side() {
    // 10 px cells, 20 px rows, 8 x 4.
    assert_eq!(cell_at(0.0, 0.0, 10.0, 20.0, 8, 4), (0, 0, Side::Left));
    assert_eq!(cell_at(14.0, 25.0, 10.0, 20.0, 8, 4), (1, 1, Side::Left));
    assert_eq!(cell_at(16.0, 25.0, 10.0, 20.0, 8, 4), (1, 1, Side::Right));
    // Outside the grid: the nearest edge cell.
    assert_eq!(cell_at(-5.0, -5.0, 10.0, 20.0, 8, 4), (0, 0, Side::Left));
    assert_eq!(cell_at(500.0, 500.0, 10.0, 20.0, 8, 4), (3, 7, Side::Right));
}

#[test]
fn the_snapshot_reads_through_the_scrollback_and_marks_the_selection() {
    let mut out = Vec::new();
    for i in 1..=20 {
        out.extend(format!("line{i}\r\n").into_bytes());
    }
    let mut t = term(10, 5, &out);
    let p = palette();
    let bottom = snapshot(&t, &p, false);
    assert!(bottom.text.starts_with("line17"), "{}", bottom.text);
    assert!(bottom.hollow_cursor.is_some());

    t.scroll_display(Scroll::Delta(10));
    let up = snapshot(&t, &p, false);
    assert_eq!(up.text, "line7\nline8\nline9\nline10\nline11");
    // The cursor sits below the view: not drawn.
    assert_eq!(up.hollow_cursor, None);
    assert!(
        !snapshot(&t, &p, true)
            .rows
            .iter()
            .flatten()
            .any(|r| r.style.bg == Some(p.cursor))
    );

    // A word selected while scrolled back is in history, and only it is marked.
    begin(&mut t, kind(2), 1, 1, Side::Left);
    assert_eq!(selected_text(&t).as_deref(), Some("line8"));
    let marked = snapshot(&t, &p, false);
    let selected: Vec<(usize, &str)> = marked
        .rows
        .iter()
        .enumerate()
        .flat_map(|(i, runs)| runs.iter().map(move |r| (i, r)))
        .filter(|(_, r)| r.style.selected)
        .map(|(i, r)| (i, r.text.as_str()))
        .collect();
    assert_eq!(selected, [(1, "line8")]);

    // The selection stays on its text as the view moves.
    t.scroll_display(Scroll::Bottom);
    assert_eq!(selected_text(&t).as_deref(), Some("line8"));
}

fn key(source: &str) -> Keystroke {
    Keystroke::parse(Box::leak(source.to_string().into_boxed_str())).unwrap()
}

#[test]
fn the_terminals_own_keys() {
    assert_eq!(clipboard_key(&key("cmd-c")), Some(Clip::Copy));
    assert_eq!(clipboard_key(&key("cmd-v")), Some(Clip::Paste));
    assert_eq!(clipboard_key(&key("ctrl-c")), None);
    assert_eq!(clipboard_key(&key("cmd-shift-c")), None);
    assert_eq!(clipboard_key(&key("c")), None);

    let main = TermMode::default();
    assert!(matches!(
        scroll_key(&key("shift-pageup"), main),
        Some(Scroll::PageUp)
    ));
    assert!(matches!(
        scroll_key(&key("shift-pagedown"), main),
        Some(Scroll::PageDown)
    ));
    assert!(scroll_key(&key("pageup"), main).is_none());
    // A full-screen program has no scrollback: its keys are its own.
    assert!(scroll_key(&key("shift-pageup"), main | TermMode::ALT_SCREEN).is_none());
}

#[test]
fn the_wheel_adds_up_to_lines_and_drives_arrows_on_the_alternate_screen() {
    let mut carry = 0.0;
    assert_eq!(wheel_lines(&mut carry, 5.0, 17.0), 0);
    assert_eq!(wheel_lines(&mut carry, 5.0, 17.0), 0);
    assert_eq!(wheel_lines(&mut carry, 8.0, 17.0), 1);
    assert_eq!(wheel_lines(&mut carry, -40.0, 17.0), -2);
    assert_eq!(wheel_lines(&mut carry, f32::NAN, 17.0), 0);

    let main = TermMode::default();
    assert_eq!(wheel(main, 0), None);
    assert_eq!(wheel(main, 3), Some(Wheel::Display(3)));
    let alt = TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL;
    assert_eq!(wheel(alt, 2), Some(Wheel::Keys(b"\x1bOA\x1bOA".to_vec())));
    assert_eq!(wheel(alt, -1), Some(Wheel::Keys(b"\x1bOB".to_vec())));
    // A program reading the mouse is not sent arrows.
    assert_eq!(
        wheel(alt | TermMode::MOUSE_REPORT_CLICK, 1),
        Some(Wheel::Display(1))
    );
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

#[gpui::test]
fn the_wheel_and_shift_pageup_scroll_back_and_input_returns_to_the_bottom(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let shell = open(cx, tmp.path());
    shell.run(cx, "seq 1 300; echo SEQ-DONE", |t| has_line(t, "SEQ-DONE"));
    assert!(!has_line(&shell.text(cx), "1"));

    // A wheel turned upward: the view goes back through the scrollback.
    let at = shell.with(cx, |v| v.cell_center(1, 1)).unwrap();
    shell.visual(cx).simulate_event(ScrollEvent {
        position: at,
        delta: ScrollDelta::Lines(point(0., 1000.)),
        ..Default::default()
    });
    shell.wait(cx, "the top of the scrollback", |s, cx| {
        has_line(&s.text(cx), "1")
    });
    assert!(shell.with(cx, |v| v.scrolled_back()) > 0);

    // Typing jumps back to the newest output.
    shell.visual(cx).simulate_input("x");
    shell.wait(cx, "the bottom", |s, cx| {
        s.with(cx, |v| v.scrolled_back()) == 0
    });
    shell.visual(cx).simulate_keystrokes("backspace");

    // Shift-PageUp pages back, Shift-PageDown returns.
    shell.visual(cx).simulate_keystrokes("shift-pageup");
    shell.wait(cx, "a page back", |s, cx| {
        s.with(cx, |v| v.scrolled_back()) > 0
    });
    shell.visual(cx).simulate_keystrokes("shift-pagedown");
    shell.wait(cx, "back down", |s, cx| {
        s.with(cx, |v| v.scrolled_back()) == 0
    });
}

#[gpui::test]
fn a_double_click_and_cmd_c_copy_a_word_and_cmd_v_pastes(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let shell = open(cx, tmp.path());
    shell.run(cx, "echo 'alpha SEL-WORD omega'", |t| {
        has_line(t, "alpha SEL-WORD omega")
    });
    let text = shell.text(cx);
    let row = text
        .lines()
        .position(|l| l.trim_end() == "alpha SEL-WORD omega")
        .unwrap();
    let at = shell.with(cx, |v| v.cell_center(row, 8)).unwrap();
    let mut visual = shell.visual(cx);
    for click_count in [1, 2] {
        visual.simulate_event(MouseDownEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: Modifiers::none(),
            click_count,
            first_mouse: false,
        });
        visual.simulate_event(MouseUpEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: Modifiers::none(),
            click_count,
        });
    }
    shell.wait(cx, "the selection", |s, cx| {
        s.with(cx, |v| v.selected_text()).as_deref() == Some("SEL-WORD")
    });
    cx.write_to_clipboard(ClipboardItem::new_string("before".into()));
    shell.visual(cx).simulate_keystrokes("cmd-c");
    assert_eq!(
        cx.read_from_clipboard().and_then(|i| i.text()).as_deref(),
        Some("SEL-WORD")
    );

    // Cmd-V types the clipboard into the shell.
    cx.write_to_clipboard(ClipboardItem::new_string("echo PASTE-$((40+2))".into()));
    shell.visual(cx).simulate_keystrokes("cmd-v");
    shell.visual(cx).simulate_keystrokes("enter");
    shell.wait(cx, "the pasted command's output", |s, cx| {
        has_line(&s.text(cx), "PASTE-42")
    });
}
