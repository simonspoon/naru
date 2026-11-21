//! Checks of the native Terminal (task 2935): the pty session on its own (a
//! shell starts in the folder, answers, follows a resize, dies with its
//! session), the screen in a headless GPUI window (typing reaches the shell
//! and its output reaches the grid, the size follows the window, the closed
//! banner and reconnect, the shell dies with the app), and the pure rules
//! (`grid.rs`: keys into bytes, the resize frame, cells into runs).

use alacritty_terminal::event::VoidListener;
use alacritty_terminal::term::{Config, Term};
use alacritty_terminal::vte::ansi::Processor;
use gpui::{
    AppContext as _, Bounds, ClipboardItem, Entity, EntityInputHandler as _, Keystroke, Modifiers,
    Pixels, TestAppContext, VisualTestContext, WindowHandle, px, size,
};
use gpui_component::Root;
use naru::core::Store;
use naru_desktop::Main;
use naru_desktop::data::Data;
use naru_desktop::layout::Layout;
use naru_desktop::terminal::grid::{
    Geometry, Palette, indexed, key_bytes, next_resize_frame, paste_bytes, snapshot,
};
use naru_desktop::terminal::pty::{Launch, Session, Size};
use naru_desktop::terminal::{Scope, TerminalView};
use std::path::Path;
use std::sync::Once;
use std::time::{Duration, Instant};

/// A predictable shell: the person's `$SHELL` may print anything. Every test
/// calls this first, so the variable is set before any other thread reads it.
fn plain_shell() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        // SAFETY: runs once, before any test body reads the environment.
        unsafe { std::env::set_var("SHELL", "/bin/sh") };
    });
}

fn alive(pid: u32) -> bool {
    std::process::Command::new("kill")
        .args(["-0", &pid.to_string()])
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn palette() -> Palette {
    Palette {
        fg: gpui::hsla(0., 0., 0.9, 1.),
        bg: gpui::hsla(0., 0., 0.1, 1.),
        cursor: gpui::hsla(0.5, 1., 0.5, 1.),
    }
}

fn text_of(session: &Session) -> String {
    snapshot(&session.term.lock(), &palette(), true).text
}

fn has_line(text: &str, line: &str) -> bool {
    text.lines().any(|l| l.trim() == line)
}

/// The last line that is only digits: what `tput cols` printed.
fn last_number(text: &str) -> Option<u16> {
    text.lines()
        .rev()
        .find_map(|l| l.trim().parse::<u16>().ok())
}

#[test]
fn a_session_runs_a_shell_in_its_folder_and_follows_a_resize() {
    plain_shell();
    let tmp = tempfile::tempdir().unwrap();
    let (session, _wake) = Session::spawn(tmp.path(), &Launch::Shell).unwrap();
    session.write(b"echo markzz1\n");
    until("the echo", || has_line(&text_of(&session), "markzz1"));
    session.write(b"pwd\n");
    let here = tmp.path().canonicalize().unwrap();
    until("pwd", || {
        has_line(&text_of(&session), here.to_str().unwrap())
    });
    session.write(b"echo $TERM\n");
    until("TERM", || has_line(&text_of(&session), "xterm-256color"));

    session.write(b"tput cols\n");
    until("the first width", || {
        last_number(&text_of(&session)) == Some(120)
    });
    session.resize(Size { cols: 77, rows: 20 });
    session.write(b"tput cols\n");
    until("the narrower width", || {
        last_number(&text_of(&session)) == Some(77)
    });
    assert_eq!(session.size(), Size { cols: 77, rows: 20 });
}

#[test]
fn a_session_answers_the_emulators_queries_and_dropping_it_kills_the_shell() {
    plain_shell();
    let tmp = tempfile::tempdir().unwrap();
    let (session, _wake) = Session::spawn(tmp.path(), &Launch::Shell).unwrap();
    let pid = session.pid().expect("a shell pid");
    assert!(alive(pid));
    // A cursor-position request is answered by the emulator into the pty, so
    // the shell's `read` gets a line (`ESC [ row ; col R`, ended by our Return).
    session.write(b"printf '\\033[6n'; sleep 1; read -r x; echo len-${#x}-end\n");
    std::thread::sleep(Duration::from_millis(1800));
    session.write(b"\n");
    until("the reply to be read", || {
        text_of(&session)
            .lines()
            .any(|l| l.starts_with("len-") && l.ends_with("-end") && l != "len-0-end")
    });
    drop(session);
    until("the shell to die", || !alive(pid));
}

#[test]
fn a_shell_that_exits_closes_the_session_and_wakes_the_screen_sparingly() {
    plain_shell();
    let tmp = tempfile::tempdir().unwrap();
    let (session, mut wake) = Session::spawn(tmp.path(), &Launch::Shell).unwrap();
    assert!(!session.is_closed());
    let pid = session.pid().unwrap();
    session.write(b"exit\n");
    until("the close", || session.is_closed());
    // Reaped on EOF, not left a zombie until the session drops.
    until("the shell to be reaped", || !alive(pid));
    // One wake per dirty period: nothing draws here, so the flag never drops
    // and a burst of output queues exactly one.
    let mut wakes = 0;
    while wake.try_recv().is_ok() {
        wakes += 1;
    }
    assert_eq!(wakes, 1, "wakes for a session nobody drew");
}

#[test]
fn the_grid_reads_colors_and_attributes_into_runs() {
    let size = Size { cols: 20, rows: 3 };
    let mut term = Term::new(Config::default(), &size, VoidListener);
    let mut parser: Processor = Processor::default();
    parser.advance(
        &mut term,
        b"\x1b[31mred\x1b[0m \x1b[38;2;1;2;3mtc\x1b[0m \x1b[48;5;196;1;3;4mB\x1b[0m\r\n\x1b[7minv\x1b[0m",
    );
    let palette = palette();
    let snap = snapshot(&term, &palette, false);
    assert_eq!(snap.text, "red tc B\ninv");
    let row = &snap.rows[0];
    // red, truecolor, the styled B: blanks of the default look are left out.
    let texts: Vec<&str> = row.iter().map(|r| r.text.as_str()).collect();
    assert_eq!(texts, ["red", "tc", "B"]);
    assert_eq!(row[0].style.fg, indexed(1));
    assert_eq!(row[1].style.fg, gpui::rgb(0x010203).into());
    let b = &row[2].style;
    assert_eq!(b.bg, Some(indexed(196)));
    assert!(b.bold && b.italic && b.underline);
    assert_eq!(row[2].col, 7);
    // Inverse swaps: the background becomes the text color.
    let inv = &snap.rows[1][0].style;
    assert_eq!(inv.bg, Some(palette.fg));
    assert_eq!(inv.fg, palette.bg);
    // Not focused: the cursor is a hollow cell right after "inv".
    assert_eq!(snap.hollow_cursor, Some((1, 3)));
    let filled = snapshot(&term, &palette, true);
    assert_eq!(filled.hollow_cursor, None);
    let cursor_run = filled.rows[1].iter().find(|r| r.col == 3).unwrap();
    assert_eq!(cursor_run.style.bg, Some(palette.cursor));
    // The 256-color table: named, cube corners, gray ramp.
    assert_eq!(indexed(16), gpui::rgb(0x000000).into());
    assert_eq!(indexed(231), gpui::rgb(0xffffff).into());
    assert_eq!(indexed(232), gpui::rgb(0x080808).into());
    assert_eq!(indexed(255), gpui::rgb(0xeeeeee).into());
    // The 16 named colours are xterm.js's defaults, which the web's theme
    // leaves alone (it sets only background, foreground, cursor, selection).
    assert_eq!(indexed(0), gpui::rgb(0x2e3436).into());
    assert_eq!(indexed(1), gpui::rgb(0xcc0000).into());
    assert_eq!(indexed(4), gpui::rgb(0x3465a4).into());
    assert_eq!(indexed(8), gpui::rgb(0x555753).into());
    assert_eq!(indexed(15), gpui::rgb(0xeeeeec).into());
}

fn keys(source: &str, app: bool) -> Option<Vec<u8>> {
    key_bytes(
        &Keystroke::parse(Box::leak(source.to_string().into_boxed_str())).unwrap(),
        app,
    )
}

#[test]
fn keystrokes_become_the_bytes_a_shell_expects() {
    let s = |b: &str| Some(b.as_bytes().to_vec());
    // Printable text and Cmd chords are not the terminal's: text comes through
    // the input method, Cmd chords are the app's.
    assert_eq!(keys("a", false), None);
    assert_eq!(keys("space", false), None);
    assert_eq!(keys("cmd-k", false), None);
    assert_eq!(keys("cmd-w", false), None);
    assert_eq!(keys("enter", false), s("\r"));
    assert_eq!(keys("backspace", false), s("\x7f"));
    assert_eq!(keys("tab", false), s("\t"));
    assert_eq!(keys("shift-tab", false), s("\x1b[Z"));
    assert_eq!(keys("escape", false), s("\x1b"));
    // Control letters and punctuation.
    assert_eq!(keys("ctrl-c", false), s("\x03"));
    assert_eq!(keys("ctrl-a", false), s("\x01"));
    assert_eq!(keys("ctrl-z", false), s("\x1a"));
    assert_eq!(keys("ctrl-space", false), s("\0"));
    assert_eq!(keys("ctrl-[", false), s("\x1b"));
    assert_eq!(keys("ctrl-\\", false), s("\x1c"));
    assert_eq!(keys("ctrl-]", false), s("\x1d"));
    assert_eq!(keys("ctrl-^", false), s("\x1e"));
    assert_eq!(keys("ctrl-_", false), s("\x1f"));
    // Alt prefixes ESC.
    assert_eq!(keys("alt-b", false), s("\x1bb"));
    assert_eq!(keys("alt-shift-f", false), s("\x1bF"));
    assert_eq!(keys("alt-backspace", false), s("\x1b\x7f"));
    assert_eq!(keys("alt-enter", false), s("\x1b\r"));
    assert_eq!(keys("ctrl-alt-a", false), s("\x1b\x01"));
    // Cursor keys follow APP_CURSOR.
    assert_eq!(keys("up", false), s("\x1b[A"));
    assert_eq!(keys("up", true), s("\x1bOA"));
    assert_eq!(keys("down", false), s("\x1b[B"));
    assert_eq!(keys("right", true), s("\x1bOC"));
    assert_eq!(keys("left", false), s("\x1b[D"));
    assert_eq!(keys("home", false), s("\x1b[H"));
    assert_eq!(keys("end", true), s("\x1bOF"));
    // Modified cursor keys carry the xterm parameter in both modes.
    assert_eq!(keys("shift-up", true), s("\x1b[1;2A"));
    assert_eq!(keys("alt-left", false), s("\x1b[1;3D"));
    assert_eq!(keys("ctrl-right", false), s("\x1b[1;5C"));
    assert_eq!(keys("ctrl-shift-end", false), s("\x1b[1;6F"));
    // Paging, insert, delete.
    assert_eq!(keys("pageup", false), s("\x1b[5~"));
    assert_eq!(keys("pagedown", false), s("\x1b[6~"));
    assert_eq!(keys("insert", false), s("\x1b[2~"));
    assert_eq!(keys("delete", false), s("\x1b[3~"));
    assert_eq!(keys("ctrl-delete", false), s("\x1b[3;5~"));
    // Function keys.
    assert_eq!(keys("f1", false), s("\x1bOP"));
    assert_eq!(keys("f4", false), s("\x1bOS"));
    assert_eq!(keys("shift-f1", false), s("\x1b[1;2P"));
    assert_eq!(keys("f5", false), s("\x1b[15~"));
    assert_eq!(keys("f10", false), s("\x1b[21~"));
    assert_eq!(keys("f12", false), s("\x1b[24~"));
    assert_eq!(keys("ctrl-f5", false), s("\x1b[15;5~"));
}

#[test]
fn the_resize_frame_follows_the_webs_rule() {
    let g = |cols, rows| Some(Geometry { cols, rows });
    // A first measurement is news.
    assert_eq!(next_resize_frame(None, 80.0, 24.0), g(80, 24));
    // A new size is news; the same one is not.
    assert_eq!(next_resize_frame(g(80, 24), 100.0, 30.0), g(100, 30));
    assert_eq!(next_resize_frame(g(80, 24), 80.0, 24.0), None);
    assert_eq!(next_resize_frame(g(80, 24), 80.0, 25.0), g(80, 25));
    // Fractions floor to whole cells.
    assert_eq!(next_resize_frame(None, 80.9, 24.2), g(80, 24));
    // A measurement that did not happen, or a box with no layout.
    assert_eq!(next_resize_frame(g(80, 24), f32::NAN, 24.0), None);
    assert_eq!(next_resize_frame(g(80, 24), 80.0, f32::INFINITY), None);
    assert_eq!(next_resize_frame(None, 2.0, 24.0), None);
    assert_eq!(next_resize_frame(None, 80.0, 1.0), None);
    assert_eq!(next_resize_frame(None, 0.0, 0.0), None);
    assert_eq!(next_resize_frame(None, 3.0, 2.0), g(3, 2));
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
    store
        .create_project("Beta", None, None, None, None)
        .unwrap();
}

fn open(cx: &mut TestAppContext, db: &Path, dir: &Path, screen: &str) -> Shell {
    plain_shell();
    cx.executor().allow_parking();
    let layout = dir.join("layout.json");
    Layout {
        screen: screen.into(),
        ..Layout::default()
    }
    .save(&layout)
    .unwrap();
    let (window, main) = cx.update(|cx| {
        gpui_component::init(cx);
        naru_desktop::open_main(cx, Data::open(db.to_path_buf()), layout)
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

    fn view(&self, cx: &mut TestAppContext, scope: Scope) -> Option<Entity<TerminalView>> {
        self.main.read_with(cx, |m, _| m.terminal_view(scope))
    }

    fn text(&self, cx: &mut TestAppContext, scope: Scope) -> String {
        let view = self.view(cx, scope).expect("a terminal view");
        view.read_with(cx, |v, _| v.text())
    }

    /// Types `line` and Return, then waits for `done` to hold of the grid.
    fn run(&self, cx: &mut TestAppContext, scope: Scope, line: &str, done: impl Fn(&str) -> bool) {
        self.visual(cx).simulate_input(line);
        self.visual(cx).simulate_keystrokes("enter");
        self.wait(cx, line, |s, cx| done(&s.text(cx, scope)));
    }

    fn ready(&self, cx: &mut TestAppContext, scope: Scope) {
        self.wait(cx, "the terminal grid", |s, cx| {
            s.view(cx, scope).is_some() && s.find(cx, "terminal-grid").is_some()
        });
        // The shell's prompt: it is reading.
        self.wait(cx, "the prompt", |s, cx| !s.text(cx, scope).is_empty());
    }
}

#[gpui::test]
fn a_project_tab_types_into_a_shell_in_the_projects_folder(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let (db, folder) = (tmp.path().join("naru.db"), tmp.path().join("proj"));
    std::fs::create_dir_all(&folder).unwrap();
    seed(&db, &folder);
    let shell = open(cx, &db, tmp.path(), "projects/1/terminal");
    let scope = Scope::Project(1);
    shell.ready(cx, scope);
    assert!(shell.find(cx, "terminal-screen").is_some());
    // Opening the screen hands the keyboard to the grid.
    shell.wait(cx, "the grid's focus", |s, cx| {
        let view = s.view(cx, scope).unwrap();
        cx.update_window(s.window.into(), |_, window, cx| {
            view.read(cx).is_focused(window)
        })
        .unwrap()
    });

    shell.run(cx, scope, "echo markzz1", |t| has_line(t, "markzz1"));
    let here = folder.canonicalize().unwrap();
    shell.run(cx, scope, "pwd", |t| has_line(t, here.to_str().unwrap()));

    // Ctrl-C reaches the shell: it ends a sleeping command.
    shell.visual(cx).simulate_input("sleep 30");
    shell.visual(cx).simulate_keystrokes("enter");
    shell.visual(cx).simulate_keystrokes("ctrl-c");
    shell.run(cx, scope, "echo after-int", |t| has_line(t, "after-int"));

    // The grid's size follows the window, and the shell hears it.
    shell.run(cx, scope, "tput cols", |t| last_number(t).is_some());
    let before = last_number(&shell.text(cx, scope)).unwrap();
    let view = shell.view(cx, scope).unwrap();
    assert_eq!(view.read_with(cx, |v, _| v.grid_size().0), before);
    shell.visual(cx).simulate_resize(size(px(640.), px(500.)));
    shell.wait(cx, "the grid to follow the window", |_, cx| {
        view.read_with(cx, |v, _| v.grid_size().0) != before
    });
    let cols = view.read_with(cx, |v, _| v.grid_size().0);
    assert!(
        cols < before,
        "{cols} columns in a narrower window, {before} before"
    );
    shell.run(cx, scope, "tput cols", |t| last_number(t) == Some(cols));
}

#[gpui::test]
fn the_global_terminal_keeps_its_shell_across_navigation(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let (db, folder) = (tmp.path().join("naru.db"), tmp.path().join("proj"));
    std::fs::create_dir_all(&folder).unwrap();
    seed(&db, &folder);
    // The global terminal is the dock panel (task 2968): revealed from a
    // project's terminal tab, it keeps its shell while the screen changes.
    let shell = open(cx, &db, tmp.path(), "projects/1/terminal");
    shell.ready(cx, Scope::Project(1));
    shell.wait(cx, "the nav row", |s, cx| {
        s.find(cx, "nav-terminal").is_some()
    });
    shell.click(cx, "nav-terminal");
    shell.wait(cx, "the global shell", |s, cx| {
        s.view(cx, Scope::Global).is_some() && !s.text(cx, Scope::Global).is_empty()
    });
    shell.run(cx, Scope::Global, "echo markzz2", |t| {
        has_line(t, "markzz2")
    });
    let view = shell.view(cx, Scope::Global).unwrap();
    let pid = view.read_with(cx, |v, _| v.pid()).unwrap();

    // Another tab and back: the same shell, same screen.
    shell.click(cx, "project-tab-files");
    shell.wait(cx, "the files tab", |s, cx| {
        s.find(cx, "files-screen").is_some()
    });
    shell.click(cx, "project-tab-terminal");
    shell.ready(cx, Scope::Project(1));
    assert_eq!(view.read_with(cx, |v, _| v.pid()), Some(pid));
    assert!(has_line(&shell.text(cx, Scope::Global), "markzz2"));
}

#[gpui::test]
fn a_project_without_a_usable_folder_shows_why_instead_of_a_shell(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let (db, folder) = (tmp.path().join("naru.db"), tmp.path().join("proj"));
    std::fs::create_dir_all(&folder).unwrap();
    seed(&db, &folder);
    let shell = open(cx, &db, tmp.path(), "projects/2/terminal");
    shell.wait(cx, "the explanation", |s, cx| {
        s.find(cx, "terminal-error").is_some()
    });
    let why = shell
        .main
        .read_with(cx, |m, _| {
            m.terminal_unavailable(Scope::Project(2)).map(String::from)
        })
        .unwrap();
    assert!(
        why.starts_with("project 2 has no local_path; run `mesa project resolve`"),
        "{why}"
    );
    assert!(shell.find(cx, "terminal-grid").is_none());
}

#[gpui::test]
fn an_exited_shell_shows_the_closed_banner_and_reconnect_starts_a_fresh_one(
    cx: &mut TestAppContext,
) {
    let tmp = tempfile::tempdir().unwrap();
    let (db, folder) = (tmp.path().join("naru.db"), tmp.path().join("proj"));
    std::fs::create_dir_all(&folder).unwrap();
    seed(&db, &folder);
    let shell = open(cx, &db, tmp.path(), "projects/1/terminal");
    let scope = Scope::Project(1);
    shell.ready(cx, scope);
    assert!(shell.find(cx, "terminal-closed").is_none());
    let view = shell.view(cx, scope).unwrap();
    let first = view.read_with(cx, |v, _| v.pid()).unwrap();

    shell.visual(cx).simulate_input("exit");
    shell.visual(cx).simulate_keystrokes("enter");
    shell.wait(cx, "the closed banner", |s, cx| {
        s.find(cx, "terminal-closed").is_some() && s.find(cx, "terminal-reconnect").is_some()
    });
    assert!(view.read_with(cx, |v, _| v.is_closed()));

    let at = shell.find(cx, "terminal-reconnect").unwrap().center();
    shell.visual(cx).simulate_click(at, Modifiers::none());
    shell.wait(cx, "the fresh shell", |s, cx| {
        s.find(cx, "terminal-closed").is_none() && !view.read_with(cx, |v, _| v.is_closed())
    });
    let second = view.read_with(cx, |v, _| v.pid()).unwrap();
    assert_ne!(first, second);
    assert!(!alive(first), "the old shell is still running");
    shell.run(cx, scope, "echo markzz3", |t| has_line(t, "markzz3"));
}

#[gpui::test]
fn quitting_the_app_leaves_no_shell(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let (db, folder) = (tmp.path().join("naru.db"), tmp.path().join("proj"));
    std::fs::create_dir_all(&folder).unwrap();
    seed(&db, &folder);
    let shell = open(cx, &db, tmp.path(), "projects/1/terminal");
    shell.ready(cx, Scope::Project(1));
    let pid = shell
        .view(cx, Scope::Project(1))
        .unwrap()
        .read_with(cx, |v, _| v.pid())
        .unwrap();
    assert!(alive(pid));
    cx.update(|cx| cx.shutdown());
    until("the shell to end", || !alive(pid));
}

#[test]
fn a_blocked_pty_write_never_stalls_the_caller() {
    plain_shell();
    let tmp = tempfile::tempdir().unwrap();
    let (session, _wake) = Session::spawn(tmp.path(), &Launch::Shell).unwrap();
    let pid = session.pid().unwrap();
    // A program that is not reading: 4 MB fills the tty queue many times over.
    session.write(b"sleep 30\n");
    let started = Instant::now();
    for _ in 0..64 {
        session.write(&vec![b'x'; 64 * 1024]);
    }
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "write blocked for {:?}",
        started.elapsed()
    );
    drop(session);
    until("the shell to die", || !alive(pid));
}

#[test]
fn pasted_text_is_cleaned_and_wrapped_by_mode() {
    // Bracketed: ESC and ETX dropped, so `ESC [ 201 ~` cannot end the bracket.
    assert_eq!(
        paste_bytes("a\x1b[201~b\x03c\nd", true),
        b"\x1b[200~a[201~bc\nd\x1b[201~"
    );
    // Not bracketed: every line break is one Return.
    assert_eq!(paste_bytes("a\r\nb\nc\rd", false), b"a\rb\rc\rd");
    assert_eq!(paste_bytes("x\x1by\x03", false), b"xy");
    // Alt-Shift takes the platform's shifted ASCII character.
    let alt = |key: &str, ch: Option<&str>, shift: bool| {
        let mut k = Keystroke::parse(Box::leak(
            if shift { "alt-shift-a" } else { "alt-a" }
                .to_string()
                .into_boxed_str(),
        ))
        .unwrap();
        k.key = key.to_string();
        k.key_char = ch.map(String::from);
        key_bytes(&k, false)
    };
    assert_eq!(alt("1", Some("!"), true), Some(b"\x1b!".to_vec()));
    assert_eq!(alt("a", Some("\u{e5}"), false), Some(b"\x1ba".to_vec()));
    assert_eq!(alt("a", None, true), Some(b"\x1bA".to_vec()));
}

#[gpui::test]
fn paste_reaches_the_shell_in_both_modes(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let (db, folder) = (tmp.path().join("naru.db"), tmp.path().join("proj"));
    std::fs::create_dir_all(&folder).unwrap();
    seed(&db, &folder);
    let shell = open(cx, &db, tmp.path(), "projects/1/terminal");
    let scope = Scope::Project(1);
    shell.ready(cx, scope);
    let view = shell.view(cx, scope).unwrap();
    let paste = |cx: &mut TestAppContext, text: &str| {
        let item = ClipboardItem::new_string(text.to_string());
        view.update_in(&mut shell.visual(cx), |v, window, cx| {
            v.paste(item, window, cx)
        });
    };

    // Not bracketed: CRLF and LF both run the line.
    paste(cx, "echo pasted1\r\necho pasted2\n");
    shell.wait(cx, "the pasted lines", |s, cx| {
        let t = s.text(cx, scope);
        has_line(&t, "pasted1") && has_line(&t, "pasted2")
    });

    // Bracketed: an embedded end marker loses its ESC and cannot close the bracket.
    shell.run(cx, scope, "printf '\\033[?2004h'; cat -v", |_| true);
    shell.wait(cx, "cat", |s, cx| s.text(cx, scope).contains("cat -v"));
    std::thread::sleep(Duration::from_millis(300));
    paste(cx, "one\x1b[201~two\n");
    shell.wait(cx, "the bracketed paste", |s, cx| {
        s.text(cx, scope)
            .lines()
            .any(|l| l.contains("^[[200~one[201~two"))
    });
    assert!(!shell.text(cx, scope).contains("one^[[201~two"));
}
