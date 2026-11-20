//! The Terminal: the global screen (`terminal`, a shell in `~/.naru/workspace`)
//! and a project's tab (`projects/<id>/terminal`, a shell in the project's
//! `local_path`), each a real `$SHELL` in a pty drawn natively (task 2935).
//! One session lives per scope and survives navigation, as the web's shells
//! do; dropping it kills the shell. See `docs/desktop.md`, "Terminal
//! (phase 9)".
//!
//! `pty` is the shell and its emulator (threads, no GPUI); `grid` the pure
//! rules (cells into styled runs, keys into bytes, the resize frame). This
//! file is the GPUI side: the view with the grid element, the keyboard and
//! the input method, and the per-scope sessions in `Main`. `selection` and
//! `input` (task 2936) are the pure rules of mouse selection, Cmd-C / Cmd-V,
//! the scrollback keys and the wheel.

pub mod grid;
pub mod input;
pub mod pty;
pub mod selection;

use crate::panels::tagged;
use crate::{Main, route};
use alacritty_terminal::grid::Scroll;
use alacritty_terminal::term::TermMode;
use gpui::{
    AnyElement, App, AppContext as _, Bounds, ClipboardItem, Context, ElementInputHandler, Entity,
    EntityInputHandler, FocusHandle, Focusable, FontStyle, FontWeight, InteractiveElement,
    IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, ParentElement, Pixels,
    Render, Role, ScrollEvent, StatefulInteractiveElement, StrikethroughStyle, Styled,
    Subscription, Task, TextAlign, TextRun, UTF16Selection, UnderlineStyle, WeakEntity, Window,
    canvas, div, fill, font, outline, point, px, size,
};
use gpui_component::ActiveTheme;
use grid::{Geometry, Palette, Snapshot, key_bytes, next_resize_frame, paste_bytes, snapshot};
use input::{Clip, Wheel, clipboard_key, scroll_key, wheel, wheel_lines};
use naru::core::config::workspace_dir;
use pty::{Session, Size};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};

/// The global route, and the route suffix of the project tab.
pub const ROUTE: &str = "terminal";

/// The grid's font size and line height, in pixels (the web's
/// `--pty-font-size` default is 13).
const FONT_SIZE: f32 = 13.0;
const LINE_HEIGHT: f32 = 17.0;

/// The banner's words once the shell has exited (`PtyTerminal`'s
/// `closedMessage` on the Terminal page).
pub const CLOSED: &str = "shell closed";

/// Which terminal a route opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Scope {
    Global,
    Project(i64),
}

/// What a scope holds: a shell on screen, or why there is none.
enum Entry {
    Live(Entity<TerminalView>),
    /// The project has no usable folder (the text `terminal_attach` rejects
    /// with), or the shell would not start.
    Unavailable(String),
}

/// What `Main` holds: the terminal it is pointed at and every scope's shell.
#[derive(Default)]
pub struct Terminal {
    pub scope: Option<Scope>,
    sessions: HashMap<Scope, Entry>,
    /// Projects whose folder is being read.
    loading: HashSet<i64>,
    /// The scope whose grid was handed the keyboard when it opened.
    focused: Option<Scope>,
}

/// `terminal_attach`'s refusals for a project without a usable folder.
fn folder_of(id: i64, local_path: Option<String>) -> Result<PathBuf, String> {
    let Some(path) = local_path else {
        return Err(format!(
            "project {id} has no local_path; run `mesa project resolve` in its repo \
             or `mesa project update {id} --path <dir>`"
        ));
    };
    if !Path::new(&path).is_dir() {
        return Err(format!(
            "project {id} local_path {path:?} is not a directory on this machine"
        ));
    }
    Ok(PathBuf::from(path))
}

/// How the grid element measured itself in its last layout.
#[derive(Clone, Copy)]
struct Metrics {
    cell: gpui::Size<Pixels>,
    origin: gpui::Point<Pixels>,
}

/// One shell and the screen that draws it.
pub struct TerminalView {
    cwd: PathBuf,
    session: Session,
    focus: FocusHandle,
    metrics: Option<Metrics>,
    /// The last size told to the shell; `None` until the first layout and
    /// again after a reconnect, whose shell starts at the default size.
    last: Option<Geometry>,
    /// An input method's uncommitted text, drawn at the cursor.
    marked: Option<String>,
    /// Why a reconnect failed.
    error: Option<String>,
    /// A left-button press is dragging out a selection.
    selecting: bool,
    /// The wheel's pixels not yet a whole line.
    wheel_carry: f32,
    /// Wakes this view once per frame the shell's output changed.
    _pump: Task<()>,
    _quit: Subscription,
}

impl TerminalView {
    fn new(
        cwd: PathBuf,
        session: Session,
        wake: futures::channel::mpsc::UnboundedReceiver<()>,
        cx: &mut Context<Self>,
    ) -> Self {
        // A quit does not drop entities: end the shell now rather than leave
        // it to the pty's hangup.
        let quit = cx.on_app_quit(|this, _| {
            this.session.kill();
            async {}
        });
        TerminalView {
            cwd,
            session,
            focus: cx.focus_handle(),
            metrics: None,
            last: None,
            marked: None,
            error: None,
            selecting: false,
            wheel_carry: 0.0,
            _pump: Self::pump(wake, cx),
            _quit: quit,
        }
    }

    /// Notifies the view each time the reader says the grid changed. The
    /// reader sends one wake until the view draws, so a burst of output is one
    /// re-render, never one per byte.
    fn pump(
        wake: futures::channel::mpsc::UnboundedReceiver<()>,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        use futures::StreamExt as _;
        cx.spawn(async move |this, cx| {
            let mut wake = wake;
            while wake.next().await.is_some() {
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        })
    }

    /// The visible text, rows joined by newlines, trailing blanks trimmed.
    pub fn text(&self) -> String {
        let palette = Palette {
            fg: gpui::black(),
            bg: gpui::white(),
            cursor: gpui::black(),
        };
        snapshot(&self.session.term.lock(), &palette, true).text
    }

    /// The shell has exited.
    pub fn is_closed(&self) -> bool {
        self.session.is_closed()
    }

    /// The shell's pid.
    pub fn pid(&self) -> Option<u32> {
        self.session.pid()
    }

    /// The size the shell and the emulator hold now, `(cols, rows)`.
    pub fn grid_size(&self) -> (u16, u16) {
        let size = self.session.size();
        (size.cols, size.rows)
    }

    /// Whether the grid holds the keyboard.
    pub fn is_focused(&self, window: &Window) -> bool {
        self.focus.is_focused(window)
    }

    /// Sends text to the shell as typed.
    pub fn send(&self, text: &str) {
        self.input(text.as_bytes());
    }

    /// The person's input for the shell: the view jumps back to the newest
    /// output first (xterm.js's scroll-on-input), then the bytes go.
    fn input(&self, bytes: &[u8]) {
        self.to_bottom();
        self.session.write(bytes);
    }

    /// Scrolls the view back to the newest output, where the cursor is.
    fn to_bottom(&self) {
        let mut term = self.session.term.lock();
        if term.grid().display_offset() != 0 {
            term.scroll_display(Scroll::Bottom);
        }
    }

    /// The selected text, if any.
    pub fn selected_text(&self) -> Option<String> {
        selection::selected_text(&self.session.term.lock())
    }

    /// How many lines the view is scrolled back from the newest output.
    pub fn scrolled_back(&self) -> usize {
        self.session.term.lock().grid().display_offset()
    }

    fn mode(&self) -> TermMode {
        *self.session.term.lock().mode()
    }

    /// Pasted text, bracketed when the program asked for it.
    fn paste_text(&mut self, text: &str, cx: &mut Context<Self>) {
        let bracketed = self.mode().contains(TermMode::BRACKETED_PASTE);
        self.marked = None;
        self.input(&paste_bytes(text, bracketed));
        cx.notify();
    }

    /// The visible cell under a window position, `(row, col, side)`.
    fn cell_at(
        &self,
        at: gpui::Point<Pixels>,
    ) -> Option<(usize, usize, alacritty_terminal::index::Side)> {
        let m = self.metrics?;
        let size = self.session.size();
        Some(selection::cell_at(
            f32::from(at.x - m.origin.x),
            f32::from(at.y - m.origin.y),
            f32::from(m.cell.width),
            f32::from(m.cell.height),
            size.cols as usize,
            size.rows as usize,
        ))
    }

    /// A left press: takes the keyboard and starts a selection (a word on a
    /// double click, a line on a triple).
    fn on_press(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        let Some((row, col, side)) = self.cell_at(event.position) else {
            return;
        };
        let kind = selection::kind(event.click_count);
        selection::begin(&mut self.session.term.lock(), kind, row, col, side);
        self.selecting = true;
        cx.notify();
    }

    fn on_drag(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if !self.selecting || event.pressed_button != Some(MouseButton::Left) {
            return;
        }
        let Some((row, col, side)) = self.cell_at(event.position) else {
            return;
        };
        selection::extend(&mut self.session.term.lock(), row, col, side);
        cx.notify();
    }

    fn on_wheel(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let dy = f32::from(event.delta.pixel_delta(px(LINE_HEIGHT)).y);
        let lines = wheel_lines(&mut self.wheel_carry, dy, LINE_HEIGHT);
        match wheel(self.mode(), lines) {
            Some(Wheel::Display(n)) => {
                self.session.term.lock().scroll_display(Scroll::Delta(n));
                cx.notify();
            }
            Some(Wheel::Keys(bytes)) => self.session.write(&bytes),
            None => {}
        }
        cx.stop_propagation();
    }

    /// Starts a fresh shell in the same folder, after the old one closed.
    fn reconnect(&mut self, cx: &mut Context<Self>) {
        match Session::spawn(&self.cwd) {
            Ok((session, wake)) => {
                self.session.kill();
                self.session = session;
                self._pump = Self::pump(wake, cx);
                self.last = None;
                self.marked = None;
                self.error = None;
            }
            Err(e) => self.error = Some(e),
        }
        cx.notify();
    }

    fn on_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let clip = clipboard_key(&event.keystroke);
        if clip == Some(Clip::Copy) {
            // A closed shell's text can still be copied.
            // With nothing selected Cmd-C does nothing, as in xterm.js on a
            // Mac; it is never the shell's.
            if let Some(text) = self.selected_text() {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            }
            return cx.stop_propagation();
        }
        // The input method has the keys while it composes (Enter commits,
        // Backspace edits the composition).
        if self.session.is_closed() || self.marked.is_some() {
            return;
        }
        if clip == Some(Clip::Paste) {
            if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                self.paste_text(&text, cx);
            }
            return cx.stop_propagation();
        }
        let mode = self.mode();
        if let Some(scroll) = scroll_key(&event.keystroke, mode) {
            self.session.term.lock().scroll_display(scroll);
            cx.notify();
            return cx.stop_propagation();
        }
        if let Some(bytes) = key_bytes(&event.keystroke, mode.contains(TermMode::APP_CURSOR)) {
            self.input(&bytes);
            cx.stop_propagation();
        }
    }

    /// The centre of a visible cell, in window pixels, once the grid has
    /// been laid out.
    pub fn cell_center(&self, row: usize, col: usize) -> Option<gpui::Point<Pixels>> {
        let m = self.metrics?;
        Some(point(
            m.origin.x + m.cell.width * (col as f32 + 0.5),
            m.origin.y + m.cell.height * (row as f32 + 0.5),
        ))
    }

    /// The cell the cursor sits in, in window pixels.
    fn cursor_bounds(&self) -> Option<Bounds<Pixels>> {
        let m = self.metrics?;
        let (row, col) = {
            let term = self.session.term.lock();
            let p = term.grid().cursor.point;
            (p.line.0.max(0) as f32, p.column.0 as f32)
        };
        Some(Bounds::new(
            point(
                m.origin.x + m.cell.width * col,
                m.origin.y + m.cell.height * row,
            ),
            m.cell,
        ))
    }
}

impl Focusable for TerminalView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// Composed text reaches the shell through the platform's input method: a
/// committed string is written as typed (bracketed when the program asked),
/// an uncommitted one is shown at the cursor until it commits.
impl EntityInputHandler for TerminalView {
    fn text_for_range(
        &mut self,
        _: Range<usize>,
        _: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        None
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: 0..0,
            reversed: false,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.as_ref().map(|m| 0..m.encode_utf16().count())
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        cx.notify();
    }

    fn paste(&mut self, item: ClipboardItem, _: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = item.text() else { return };
        self.paste_text(&text, cx);
    }

    fn replace_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.marked.take().is_some() {
            cx.notify();
        }
        if !self.session.is_closed() {
            self.input(text.as_bytes());
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        new_text: &str,
        _: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.marked = (!new_text.is_empty()).then(|| new_text.to_string());
        // The composition is drawn, and its candidate box placed, at the
        // cursor: bring it into view.
        self.to_bottom();
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        self.cursor_bounds()
    }

    fn character_index_for_point(
        &mut self,
        _: gpui::Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

impl Render for TerminalView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let palette = Palette {
            fg: theme.foreground,
            bg: theme.background,
            cursor: theme.primary,
        };
        let tint = theme.selection;
        let (family, muted, border, hot) = (
            theme.mono_font_family.clone(),
            theme.muted_foreground,
            theme.border,
            theme.list_active,
        );
        let closed = self.session.is_closed();
        // Lowered before the read: output that lands during it wakes us again.
        self.session.clear_dirty();
        let focused = self.focus.is_focused(window);
        let snap = snapshot(&self.session.term.lock(), &palette, focused && !closed);
        let label = snap.text.clone();
        let view = cx.entity();
        let marked = self.marked.clone();
        let banner = closed.then(|| {
            div()
                .flex()
                .items_center()
                .gap_2()
                .px_2()
                .child(
                    tagged("terminal-closed".to_string(), CLOSED)
                        .role(Role::Label)
                        .text_color(muted)
                        .child(CLOSED),
                )
                .child(
                    tagged("terminal-reconnect".to_string(), "reconnect")
                        .px_2()
                        .h(px(24.))
                        .flex()
                        .items_center()
                        .rounded(theme.radius)
                        .border_1()
                        .border_color(border)
                        .hover(move |s| s.bg(hot))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.reconnect(cx);
                            // The click took the keyboard off the grid.
                            window.focus(&this.focus, cx);
                        }))
                        .child("reconnect"),
                )
                .children(
                    self.error
                        .clone()
                        .map(|e| div().text_color(theme.danger).child(e)),
                )
        });
        div()
            .flex_1()
            .min_h(px(0.))
            .min_w(px(0.))
            .flex()
            .flex_col()
            .gap_1()
            .children(banner)
            .child(
                tagged("terminal-grid".to_string(), label)
                    .role(Role::Label)
                    .key_context("Terminal")
                    .track_focus(&self.focus)
                    .on_key_down(cx.listener(Self::on_key))
                    .on_mouse_down(MouseButton::Left, cx.listener(Self::on_press))
                    .on_mouse_move(cx.listener(Self::on_drag))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, _| this.selecting = false),
                    )
                    .on_mouse_up_out(
                        MouseButton::Left,
                        cx.listener(|this, _, _, _| this.selecting = false),
                    )
                    .on_scroll(cx.listener(Self::on_wheel))
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_hidden()
                    .bg(palette.bg)
                    .font_family(family.clone())
                    .child(
                        canvas(
                            {
                                let view = view.clone();
                                move |bounds, window, cx| {
                                    measure(&view, &family, bounds, window, cx)
                                }
                            },
                            move |bounds, (metrics, family), window, cx| {
                                paint(
                                    &view,
                                    &snap,
                                    marked.as_deref(),
                                    &palette,
                                    tint,
                                    metrics,
                                    family,
                                    bounds,
                                    window,
                                    cx,
                                )
                            },
                        )
                        .size_full(),
                    ),
            )
    }
}

/// What a layout hands the paint: the cell size and the font.
#[derive(Clone, Copy)]
struct Measured {
    cell_width: Pixels,
}

/// Measures a cell from the font, then, when the grid's room holds a different
/// number of cells, tells the shell and the emulator (`nextResizeFrame`).
fn measure(
    view: &Entity<TerminalView>,
    family: &gpui::SharedString,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) -> (Measured, gpui::SharedString) {
    let text = window.text_system();
    let mono = font(family.clone());
    let advance = text
        .advance(text.resolve_font(&mono), px(FONT_SIZE), 'm')
        .map(|s| s.width)
        .unwrap_or(px(FONT_SIZE * 0.6));
    // A font that measures nothing is not a layout.
    let cell = gpui::Size {
        width: advance.max(px(1.)),
        height: px(LINE_HEIGHT),
    };
    view.update(cx, |v, cx| {
        v.metrics = Some(Metrics {
            cell,
            origin: bounds.origin,
        });
        let cols = bounds.size.width / cell.width;
        let rows = bounds.size.height / cell.height;
        if let Some(g) = next_resize_frame(v.last, cols, rows) {
            v.last = Some(g);
            v.session.resize(Size {
                cols: g.cols,
                rows: g.rows,
            });
            cx.notify();
        }
    });
    (
        Measured {
            cell_width: cell.width,
        },
        family.clone(),
    )
}

/// Draws the snapshot: backgrounds, the selection's tint, then every run at
/// its own column (so a
/// fallback glyph's width cannot push the rest of a row out of its cells),
/// the hollow cursor, the uncommitted input-method text, and registers the
/// input handler.
#[allow(clippy::too_many_arguments)]
fn paint(
    view: &Entity<TerminalView>,
    snap: &Snapshot,
    marked: Option<&str>,
    palette: &Palette,
    tint: gpui::Hsla,
    measured: Measured,
    family: gpui::SharedString,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    let focus = view.read(cx).focus.clone();
    window.handle_input(&focus, ElementInputHandler::new(bounds, view.clone()), cx);
    let (cw, lh) = (measured.cell_width, px(LINE_HEIGHT));
    let at = |row: usize, col: usize| {
        point(
            bounds.origin.x + cw * col as f32,
            bounds.origin.y + lh * row as f32,
        )
    };
    let base = font(family);
    let text_run = |text: &str, style: &grid::Style| TextRun {
        len: text.len(),
        font: gpui::Font {
            weight: if style.bold {
                FontWeight::BOLD
            } else {
                FontWeight::NORMAL
            },
            style: if style.italic {
                FontStyle::Italic
            } else {
                FontStyle::Normal
            },
            ..base.clone()
        },
        color: style.fg,
        background_color: None,
        underline: style.underline.then_some(UnderlineStyle {
            thickness: px(1.),
            color: Some(style.fg),
            wavy: false,
        }),
        strikethrough: style.strike.then_some(StrikethroughStyle {
            thickness: px(1.),
            color: Some(style.fg),
        }),
    };
    let draw = |window: &mut Window,
                cx: &mut App,
                row: usize,
                col: usize,
                text: &str,
                style: &grid::Style| {
        if text.chars().all(|c| c == ' ') && !style.underline && !style.strike {
            return;
        }
        let line = window.text_system().shape_line(
            text.to_string().into(),
            px(FONT_SIZE),
            &[text_run(text, style)],
            None,
        );
        let _ = line.paint(at(row, col), lh, TextAlign::Left, None, window, cx);
    };
    for (row, runs) in snap.rows.iter().enumerate() {
        for run in runs {
            let cells = Bounds::new(at(row, run.col), size(cw * run.cells as f32, lh));
            if let Some(bg) = run.style.bg {
                window.paint_quad(fill(cells, bg));
            }
            if run.style.selected {
                window.paint_quad(fill(cells, tint));
            }
        }
    }
    for (row, runs) in snap.rows.iter().enumerate() {
        for run in runs {
            draw(window, cx, row, run.col, &run.text, &run.style);
        }
    }
    if let Some((row, col)) = snap.hollow_cursor {
        window.paint_quad(outline(
            Bounds::new(at(row, col), size(cw, lh)),
            palette.cursor,
            gpui::BorderStyle::Solid,
        ));
    }
    if let Some(text) = marked {
        let (row, col) = snap.cursor;
        let style = grid::Style {
            fg: palette.fg,
            bg: Some(palette.bg),
            bold: false,
            italic: false,
            underline: true,
            strike: false,
            selected: false,
        };
        let width = text.chars().count();
        window.paint_quad(fill(
            Bounds::new(at(row, col), size(cw * width as f32, lh)),
            palette.bg,
        ));
        draw(window, cx, row, col, text, &style);
    }
}

impl Main {
    /// The terminal the open route shows, if it is one.
    pub(crate) fn terminal_scope(&self) -> Option<Scope> {
        let screen = self.screen();
        if screen == ROUTE {
            return Some(Scope::Global);
        }
        (route::project_tab(&screen) == Some(ROUTE))
            .then(|| route::project_id(&screen).map(Scope::Project))
            .flatten()
    }

    /// The shell of a scope, if it has one.
    pub fn terminal_view(&self, scope: Scope) -> Option<Entity<TerminalView>> {
        match self.terminal.sessions.get(&scope)? {
            Entry::Live(view) => Some(view.clone()),
            Entry::Unavailable(_) => None,
        }
    }

    /// Why a scope has no shell, if it does not.
    pub fn terminal_unavailable(&self, scope: Scope) -> Option<&str> {
        match self.terminal.sessions.get(&scope)? {
            Entry::Unavailable(why) => Some(why),
            Entry::Live(_) => None,
        }
    }

    /// Starts a shell in `cwd`, or records why it would not.
    fn start_terminal(scope: Scope, cwd: PathBuf, cx: &mut Context<Self>) -> Entry {
        match Session::spawn(&cwd) {
            Ok((session, wake)) => {
                Entry::Live(cx.new(|cx| TerminalView::new(cwd, session, wake, cx)))
            }
            Err(e) => {
                eprintln!("naru-desktop: terminal {scope:?}: {e}");
                Entry::Unavailable(e)
            }
        }
    }

    /// Hands the keyboard to a scope's grid the first time its screen opens
    /// (and again after leaving the screen), not on every reload.
    fn focus_terminal(&mut self, scope: Scope, window: &Window, cx: &mut Context<Self>) {
        if self.terminal.focused == Some(scope) {
            return;
        }
        let Some(view) = self.terminal_view(scope) else {
            return;
        };
        self.terminal.focused = Some(scope);
        let focus = view.read(cx).focus.clone();
        cx.defer_in(window, move |_, window, cx| window.focus(&focus, cx));
    }

    /// Points the screen at the open terminal and starts its shell the first
    /// time: the global one in the workspace folder, a project's in its
    /// `local_path` (read off the UI thread). Nothing off a terminal route.
    pub(crate) fn sync_terminal(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(scope) = self.terminal_scope() else {
            self.terminal.focused = None;
            return;
        };
        self.terminal.scope = Some(scope);
        if matches!(self.terminal.sessions.get(&scope), Some(Entry::Live(_))) {
            return self.focus_terminal(scope, window, cx);
        }
        match scope {
            Scope::Global => {
                let entry = Self::start_terminal(scope, workspace_dir(), cx);
                self.terminal.sessions.insert(scope, entry);
                self.focus_terminal(scope, window, cx);
            }
            Scope::Project(id) => {
                if !self.terminal.loading.insert(id) {
                    return;
                }
                let read = self.data.call(move |store| store.get_project(id));
                let executor = cx.background_executor().clone();
                cx.spawn_in(window, async move |this, cx| {
                    let read = read
                        .await
                        .map_err(|e| format!("Could not load the project: {e}"));
                    let folder = executor
                        .spawn(async move { read.and_then(|p| folder_of(id, p.local_path)) })
                        .await;
                    this.update_in(cx, |this, window, cx| {
                        this.terminal.loading.remove(&id);
                        let scope = Scope::Project(id);
                        let entry = match folder {
                            Ok(cwd) => Self::start_terminal(scope, cwd, cx),
                            Err(why) => Entry::Unavailable(why),
                        };
                        this.terminal.sessions.insert(scope, entry);
                        if this.terminal_scope() == Some(scope) {
                            this.focus_terminal(scope, window, cx);
                        }
                        cx.notify();
                    })
                    .ok();
                })
                .detach();
            }
        }
    }
}

/// The Terminal screen when its route is open.
pub fn render(_main: &WeakEntity<Main>, state: &Main, cx: &App) -> Option<AnyElement> {
    let scope = state.terminal_scope()?;
    let screen = tagged("terminal-screen".to_string(), "Terminal")
        .role(Role::Group)
        .flex_1()
        .min_h(px(0.))
        .min_w(px(0.))
        .flex()
        .flex_col();
    Some(match state.terminal.sessions.get(&scope) {
        Some(Entry::Live(view)) => screen.child(view.clone()).into_any_element(),
        Some(Entry::Unavailable(why)) => screen
            .child(
                tagged("terminal-error".to_string(), why.clone())
                    .role(Role::Label)
                    .text_color(cx.theme().muted_foreground)
                    .child(why.clone()),
            )
            .into_any_element(),
        None => screen.into_any_element(),
    })
}
