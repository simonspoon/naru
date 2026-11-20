//! The Terminal's pure rules: the emulator's grid read into styled runs (16
//! named colors, 256 indexed, truecolor, bold, italic, underline, strike,
//! dim, inverse, the block cursor), keystrokes into the bytes a shell
//! expects, and the resize-frame rule. No GPUI windows or threads here, so
//! each is testable on its own. See `docs/desktop.md`, "Terminal (phase 9)".

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Term, TermMode, point_to_viewport};
use alacritty_terminal::vte::ansi::{Color, CursorShape, NamedColor};
use gpui::{Hsla, Keystroke};

/// The screen's own colors: what a default cell, the cursor and the plain
/// foreground draw as (the web's `xtermTheme`: the page background and
/// text, the accent for the cursor).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub fg: Hsla,
    pub bg: Hsla,
    pub cursor: Hsla,
}

/// How a run of cells draws. `bg` is `None` for the default background,
/// which the screen's own fill already covers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Style {
    pub fg: Hsla,
    pub bg: Option<Hsla>,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    /// Inside the selection: the screen lays its selection tint over it.
    pub selected: bool,
}

/// Adjacent cells of one row with identical style, drawn from column `col`.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub col: usize,
    /// The columns the run covers (a wide character covers two).
    pub cells: usize,
    pub text: String,
    pub style: Style,
}

impl Run {
    /// Whether drawing it shows nothing the screen's fill does not.
    pub fn is_blank(&self) -> bool {
        self.style.bg.is_none()
            && !self.style.selected
            && !self.style.underline
            && !self.style.strike
            && self.text.chars().all(|c| c == ' ')
    }
}

/// The visible grid, read once under the term's lock.
#[derive(Clone, Debug, PartialEq)]
pub struct Snapshot {
    pub cols: usize,
    pub rows: Vec<Vec<Run>>,
    /// The visible text, one line per row, trailing blanks (and trailing
    /// empty rows) trimmed: the grid's accessibility label.
    pub text: String,
    /// The cursor cell when it is shown but not filled (the screen is not
    /// focused): drawn as an outline.
    pub hollow_cursor: Option<(usize, usize)>,
    pub app_cursor: bool,
    pub bracketed_paste: bool,
    /// The cursor's cell, `(row, col)`, for the input method's candidate box.
    pub cursor: (usize, usize),
}

/// The 16 named colours are xterm.js's own defaults: the web's `xtermTheme`
/// sets only the background, foreground, cursor and selection, so every ANSI
/// colour there is xterm.js's table (`DEFAULT_ANSI_COLORS`) in any theme.
const NAMED: [u32; 16] = [
    0x2e3436, 0xcc0000, 0x4e9a06, 0xc4a000, 0x3465a4, 0x75507b, 0x06989a, 0xd3d7cf, 0x555753,
    0xef2929, 0x8ae234, 0xfce94f, 0x729fcf, 0xad7fa8, 0x34e2e2, 0xeeeeec,
];

fn hsla(rgb: u32) -> Hsla {
    gpui::rgb(rgb).into()
}

/// The xterm 256-color table: 16 named, a 6x6x6 cube, 24 grays.
pub fn indexed(i: u8) -> Hsla {
    const LEVELS: [u32; 6] = [0, 95, 135, 175, 215, 255];
    let i = i as usize;
    match i {
        0..=15 => hsla(NAMED[i]),
        16..=231 => {
            let n = i - 16;
            hsla(LEVELS[n / 36] << 16 | LEVELS[(n / 6) % 6] << 8 | LEVELS[n % 6])
        }
        _ => {
            let v = (8 + 10 * (i - 232)) as u32;
            hsla(v << 16 | v << 8 | v)
        }
    }
}

fn dimmed(c: Hsla) -> Hsla {
    Hsla { l: c.l * 0.66, ..c }
}

/// A cell color on the palette.
pub fn resolve(color: Color, palette: &Palette) -> Hsla {
    match color {
        Color::Spec(rgb) => hsla((rgb.r as u32) << 16 | (rgb.g as u32) << 8 | rgb.b as u32),
        Color::Indexed(i) => indexed(i),
        Color::Named(named) => match named {
            NamedColor::Foreground | NamedColor::BrightForeground => palette.fg,
            NamedColor::DimForeground => dimmed(palette.fg),
            NamedColor::Background => palette.bg,
            NamedColor::Cursor => palette.cursor,
            n => {
                let n = n as usize;
                match n {
                    0..=15 => indexed(n as u8),
                    // DimBlack .. DimWhite
                    259..=266 => dimmed(indexed((n - 259) as u8)),
                    _ => palette.fg,
                }
            }
        },
    }
}

fn is_default_bg(color: Color) -> bool {
    matches!(color, Color::Named(NamedColor::Background))
}

/// Reads the visible grid of `term`, through its scrollback offset (the rows
/// on screen, not always the newest). `filled` draws the cursor as a block;
/// otherwise it is reported as `hollow_cursor`. A cursor scrolled out of view
/// is not drawn.
pub fn snapshot<T: alacritty_terminal::event::EventListener>(
    term: &Term<T>,
    palette: &Palette,
    filled: bool,
) -> Snapshot {
    let grid = term.grid();
    let (cols, lines) = (term.columns(), term.screen_lines());
    let content = term.renderable_content();
    let (cursor, selection) = (content.cursor, content.selection);
    let offset = grid.display_offset();
    let in_view = point_to_viewport(offset, cursor.point).filter(|p| p.line < lines);
    let shown = cursor.shape != CursorShape::Hidden && in_view.is_some();
    let at = in_view.map_or(
        (cursor.point.line.0.max(0) as usize, cursor.point.column.0),
        |p| (p.line, p.column.0),
    );
    let mut rows = Vec::with_capacity(lines);
    let mut plain = Vec::with_capacity(lines);
    for line in 0..lines {
        let grid_line = Line(line as i32 - offset as i32);
        let row = &grid[grid_line];
        let mut runs: Vec<Run> = Vec::new();
        let mut text = String::new();
        for c in 0..cols {
            let cell = &row[Column(c)];
            let flags = cell.flags;
            let spacer =
                flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER);
            let mut fg = resolve(cell.fg, palette);
            let mut bg = (!is_default_bg(cell.bg)).then(|| resolve(cell.bg, palette));
            if flags.contains(Flags::INVERSE) {
                let under = bg.unwrap_or(palette.bg);
                bg = Some(fg);
                fg = under;
            }
            if flags.contains(Flags::DIM) {
                fg = dimmed(fg);
            }
            if flags.contains(Flags::HIDDEN) {
                fg = bg.unwrap_or(palette.bg);
            }
            if shown && filled && (line, c) == at {
                fg = palette.bg;
                bg = Some(palette.cursor);
            }
            let style = Style {
                fg,
                bg,
                bold: flags.intersects(Flags::BOLD),
                italic: flags.intersects(Flags::ITALIC),
                underline: flags.intersects(Flags::ALL_UNDERLINES),
                strike: flags.intersects(Flags::STRIKEOUT),
                selected: selection.is_some_and(|s| s.contains(Point::new(grid_line, Column(c)))),
            };
            let mut ch = String::new();
            if !spacer {
                ch.push(if flags.contains(Flags::HIDDEN) {
                    ' '
                } else {
                    cell.c
                });
                if let Some(extra) = cell.zerowidth() {
                    ch.extend(extra);
                }
            }
            text.push_str(&ch);
            match runs.last_mut() {
                Some(run) if run.style == style => {
                    run.text.push_str(&ch);
                    run.cells += 1;
                }
                _ => runs.push(Run {
                    col: c,
                    cells: 1,
                    text: ch,
                    style,
                }),
            }
        }
        // Blank runs of the default look draw nothing: leave them out.
        runs.retain(|r| !r.is_blank());
        rows.push(runs);
        plain.push(text.trim_end().to_string());
    }
    let text = plain.join("\n").trim_end().to_string();
    Snapshot {
        cols,
        rows,
        text,
        hollow_cursor: (shown && !filled).then_some(at),
        app_cursor: term.mode().contains(TermMode::APP_CURSOR),
        bracketed_paste: term.mode().contains(TermMode::BRACKETED_PASTE),
        cursor: at,
    }
}

/// A grid size in cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Geometry {
    pub cols: u16,
    pub rows: u16,
}

/// Which size is worth telling the shell about (`ptyResize.ts`'s
/// `nextResizeFrame`): the new one, or `None` for nothing. A size that is not
/// finite is a measurement that did not happen; 2x1 or less is a box with no
/// layout yet, not a tiny terminal; and a settled size announcing itself again
/// is a SIGWINCH (and a redraw) that tells the shell nothing.
pub fn next_resize_frame(last: Option<Geometry>, cols: f32, rows: f32) -> Option<Geometry> {
    if !cols.is_finite() || !rows.is_finite() {
        return None;
    }
    let (cols, rows) = (cols.floor(), rows.floor());
    if cols <= 2.0 || rows <= 1.0 {
        return None;
    }
    let next = Geometry {
        cols: cols.min(u16::MAX as f32) as u16,
        rows: rows.min(u16::MAX as f32) as u16,
    };
    (last != Some(next)).then_some(next)
}

/// xterm's modifier parameter: 1 + shift + 2 alt + 4 ctrl.
fn modifier_param(k: &Keystroke) -> u8 {
    1 + k.modifiers.shift as u8 + 2 * k.modifiers.alt as u8 + 4 * k.modifiers.control as u8
}

/// A cursor-style key: `ESC [ final`, `ESC O final` in application mode,
/// `ESC [ 1 ; m final` with modifiers.
fn csi_or_ss3(k: &Keystroke, final_byte: char, app: bool) -> Vec<u8> {
    let m = modifier_param(k);
    if m > 1 {
        format!("\x1b[1;{m}{final_byte}").into_bytes()
    } else if app {
        format!("\x1bO{final_byte}").into_bytes()
    } else {
        format!("\x1b[{final_byte}").into_bytes()
    }
}

/// A tilde key: `ESC [ n ~`, `ESC [ n ; m ~` with modifiers.
fn tilde(k: &Keystroke, n: u8) -> Vec<u8> {
    let m = modifier_param(k);
    if m > 1 {
        format!("\x1b[{n};{m}~").into_bytes()
    } else {
        format!("\x1b[{n}~").into_bytes()
    }
}

/// The bytes a keystroke sends, or `None` when it is not the terminal's to
/// send: Cmd chords (the app's), and plain printable text, which arrives
/// through the input method (so a composed or dead-key character is whole).
/// `app_cursor` is the emulator's APP_CURSOR mode.
pub fn key_bytes(k: &Keystroke, app_cursor: bool) -> Option<Vec<u8>> {
    let m = &k.modifiers;
    if m.platform {
        return None;
    }
    let esc = |mut b: Vec<u8>| {
        if m.alt {
            b.insert(0, 0x1b);
        }
        b
    };
    let named = match k.key.as_str() {
        "enter" => Some(esc(vec![b'\r'])),
        "backspace" => Some(esc(vec![0x7f])),
        "tab" if m.shift => Some(b"\x1b[Z".to_vec()),
        "tab" => Some(esc(vec![b'\t'])),
        "escape" => Some(esc(vec![0x1b])),
        "up" => Some(csi_or_ss3(k, 'A', app_cursor)),
        "down" => Some(csi_or_ss3(k, 'B', app_cursor)),
        "right" => Some(csi_or_ss3(k, 'C', app_cursor)),
        "left" => Some(csi_or_ss3(k, 'D', app_cursor)),
        "home" => Some(csi_or_ss3(k, 'H', app_cursor)),
        "end" => Some(csi_or_ss3(k, 'F', app_cursor)),
        "pageup" => Some(tilde(k, 5)),
        "pagedown" => Some(tilde(k, 6)),
        "insert" => Some(tilde(k, 2)),
        "delete" => Some(tilde(k, 3)),
        "f1" => Some(csi_or_ss3(k, 'P', true)),
        "f2" => Some(csi_or_ss3(k, 'Q', true)),
        "f3" => Some(csi_or_ss3(k, 'R', true)),
        "f4" => Some(csi_or_ss3(k, 'S', true)),
        "f5" => Some(tilde(k, 15)),
        "f6" => Some(tilde(k, 17)),
        "f7" => Some(tilde(k, 18)),
        "f8" => Some(tilde(k, 19)),
        "f9" => Some(tilde(k, 20)),
        "f10" => Some(tilde(k, 21)),
        "f11" => Some(tilde(k, 23)),
        "f12" => Some(tilde(k, 24)),
        _ => None,
    };
    if named.is_some() {
        return named;
    }
    let mut chars = k.key.chars();
    let (key, None) = (chars.next()?, chars.next()) else {
        // "space" and any other named key.
        return (k.key == "space" && (m.control || m.alt))
            .then(|| esc(if m.control { vec![0] } else { vec![b' '] }));
    };
    if m.control {
        let byte = match key {
            'a'..='z' => Some(key as u8 - b'a' + 1),
            'A'..='Z' => Some(key as u8 - b'A' + 1),
            '@' | '2' | ' ' => Some(0),
            '[' | '3' => Some(0x1b),
            '\\' | '4' => Some(0x1c),
            ']' | '5' => Some(0x1d),
            '^' | '6' => Some(0x1e),
            '_' | '/' | '7' | '-' => Some(0x1f),
            _ => None,
        }?;
        return Some(esc(vec![byte]));
    }
    if m.alt {
        // Option composes characters on a Mac; a terminal wants ESC + the key.
        // The shifted character when the platform names an ASCII one (Alt-Shift-1
        // is `ESC !`); a composed one (Option-a is `å`) is not a terminal's.
        let typed = k
            .key_char
            .as_deref()
            .filter(|c| c.chars().count() == 1 && c.is_ascii());
        let key = match typed {
            Some(c) => c.to_string(),
            None if m.shift => key.to_ascii_uppercase().to_string(),
            None => key.to_string(),
        };
        let mut out = vec![0x1b];
        out.extend(key.into_bytes());
        return Some(out);
    }
    None
}

/// Clipboard text as the pty gets it. ESC and ETX are dropped (xterm's and
/// alacritty's rule), so pasted text can neither end a bracketed paste early
/// (`ESC [ 201 ~`) nor send an interrupt. Bracketed: wrapped, newlines kept.
/// Otherwise every line break is a Return (`\r\n` and `\n` both).
pub fn paste_bytes(text: &str, bracketed: bool) -> Vec<u8> {
    let clean: String = text
        .chars()
        .filter(|c| *c != '\x1b' && *c != '\x03')
        .collect();
    if bracketed {
        format!("\x1b[200~{clean}\x1b[201~").into_bytes()
    } else {
        clean.replace("\r\n", "\r").replace('\n', "\r").into_bytes()
    }
}
