//! The Terminal's own keys and the wheel (task 2936): Cmd-C / Cmd-V, the
//! scrollback keys, and a wheel or trackpad turned into scrolled lines (or,
//! on a full-screen program's alternate screen, arrow keys, as xterm.js and
//! alacritty send). No GPUI windows here.

use alacritty_terminal::grid::Scroll;
use alacritty_terminal::term::TermMode;
use gpui::Keystroke;

/// A clipboard chord the terminal answers itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Clip {
    Copy,
    Paste,
}

/// Cmd-C copies the selection, Cmd-V pastes (no other modifier held).
pub fn clipboard_key(k: &Keystroke) -> Option<Clip> {
    let m = &k.modifiers;
    if !m.platform || m.control || m.alt || m.shift {
        return None;
    }
    match k.key.as_str() {
        "c" => Some(Clip::Copy),
        "v" => Some(Clip::Paste),
        _ => None,
    }
}

/// Shift-PageUp / Shift-PageDown page through the scrollback. On the
/// alternate screen there is none, so the keys go to the program.
pub fn scroll_key(k: &Keystroke, mode: TermMode) -> Option<Scroll> {
    let m = &k.modifiers;
    if !m.shift || m.platform || m.control || m.alt || mode.contains(TermMode::ALT_SCREEN) {
        return None;
    }
    match k.key.as_str() {
        "pageup" => Some(Scroll::PageUp),
        "pagedown" => Some(Scroll::PageDown),
        _ => None,
    }
}

/// Whole lines out of a wheel's pixel delta (`dy` up is positive), carrying
/// the remainder in `carry` so a trackpad's small steps add up.
pub fn wheel_lines(carry: &mut f32, dy: f32, line_height: f32) -> i32 {
    if !dy.is_finite() || line_height <= 0.0 {
        return 0;
    }
    *carry += dy;
    let lines = (*carry / line_height).trunc();
    *carry -= lines * line_height;
    lines as i32
}

/// What a wheel of `lines` (up is positive) does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Wheel {
    /// Scroll the view through the scrollback.
    Display(i32),
    /// Arrow keys for a full-screen program (alternate scroll).
    Keys(Vec<u8>),
}

/// The wheel scrolls the scrollback, except on the alternate screen with
/// alternate scroll on and no mouse reporting, where it is that many arrow
/// keys (`ESC O A` / `ESC O B`, alacritty's bytes).
pub fn wheel(mode: TermMode, lines: i32) -> Option<Wheel> {
    if lines == 0 {
        return None;
    }
    let alt = mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL)
        && !mode.intersects(TermMode::MOUSE_MODE);
    if !alt {
        return Some(Wheel::Display(lines));
    }
    let key: &[u8] = if lines > 0 { b"\x1bOA" } else { b"\x1bOB" };
    Some(Wheel::Keys(key.repeat(lines.unsigned_abs() as usize)))
}
