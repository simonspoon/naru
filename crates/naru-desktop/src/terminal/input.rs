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

/// What the pointer did, for a program that asked to hear about it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseEvent {
    Press,
    Release,
    /// Moved with a button held.
    Drag,
    /// Moved with none held.
    Motion,
    WheelUp,
    WheelDown,
}

/// The pointer's button: the report's low bits (left 0, middle 1, right 2).
pub const BUTTON_LEFT: u8 = 0;
pub const BUTTON_MIDDLE: u8 = 1;
pub const BUTTON_RIGHT: u8 = 2;

/// The modifier keys a report carries (+4 shift, +8 alt, +16 ctrl).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MouseMods {
    pub shift: bool,
    pub alt: bool,
    pub ctrl: bool,
}

/// The widest column or row the UTF-8 encoding names (32 + 1 + 1983).
const UTF8_MAX: usize = 2015 - 33;
/// The widest the plain encoding names (one byte: 32 + n + 1 <= 255).
const NORMAL_MAX: usize = 222;

/// The report xterm.js and alacritty send for a pointer event, or `None`
/// when the program did not ask for that kind of event (or the cell is out of
/// the encoding's reach). `col` and `row` are 0-based cells. A wheel is a
/// press of button 64 / 65 with no release, one per line. SGR
/// (`ESC [ < b ; x ; y M|m`, the release keeps its button) wins over UTF-8
/// (`ESC [ M` and 32+b, 32+x, 32+y as code points), which wins over the plain
/// bytes (a release is button 3, past column or row 222 nothing is sent).
pub fn mouse_report(
    mode: TermMode,
    event: MouseEvent,
    button: u8,
    mods: MouseMods,
    col: usize,
    row: usize,
) -> Option<Vec<u8>> {
    let sgr = mode.contains(TermMode::SGR_MOUSE);
    let wanted = match event {
        MouseEvent::Press | MouseEvent::Release | MouseEvent::WheelUp | MouseEvent::WheelDown => {
            mode.intersects(TermMode::MOUSE_MODE)
        }
        MouseEvent::Drag => mode.intersects(TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION),
        MouseEvent::Motion => mode.contains(TermMode::MOUSE_MOTION),
    };
    if !wanted {
        return None;
    }
    let mut b = match event {
        MouseEvent::Press => button,
        MouseEvent::Release if sgr => button,
        MouseEvent::Release => 3,
        MouseEvent::Drag => button + 32,
        MouseEvent::Motion => 3 + 32,
        MouseEvent::WheelUp => 64,
        MouseEvent::WheelDown => 65,
    };
    if mods.shift {
        b += 4;
    }
    if mods.alt {
        b += 8;
    }
    if mods.ctrl {
        b += 16;
    }
    if sgr {
        let end = if event == MouseEvent::Release {
            'm'
        } else {
            'M'
        };
        return Some(format!("\x1b[<{b};{};{}{end}", col + 1, row + 1).into_bytes());
    }
    let mut out = b"\x1b[M".to_vec();
    if mode.contains(TermMode::UTF8_MOUSE) {
        if col > UTF8_MAX || row > UTF8_MAX {
            return None;
        }
        for n in [32 + b as usize, 33 + col, 33 + row] {
            let c = char::from_u32(n as u32)?;
            let mut buf = [0u8; 4];
            out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
        }
    } else {
        if col > NORMAL_MAX || row > NORMAL_MAX {
            return None;
        }
        out.extend([32 + b, 33 + col as u8, 33 + row as u8]);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: MouseMods = MouseMods {
        shift: false,
        alt: false,
        ctrl: false,
    };

    fn report(mode: TermMode, ev: MouseEvent, b: u8, col: usize, row: usize) -> Option<Vec<u8>> {
        mouse_report(mode, ev, b, NONE, col, row)
    }

    #[test]
    fn nothing_is_reported_with_no_mouse_mode() {
        let mode = TermMode::SGR_MOUSE;
        for ev in [
            MouseEvent::Press,
            MouseEvent::Release,
            MouseEvent::Drag,
            MouseEvent::Motion,
            MouseEvent::WheelUp,
        ] {
            assert_eq!(report(mode, ev, 0, 1, 1), None);
        }
    }

    #[test]
    fn click_mode_reports_press_release_and_wheel_only() {
        let mode = TermMode::MOUSE_REPORT_CLICK | TermMode::SGR_MOUSE;
        assert_eq!(
            report(mode, MouseEvent::Press, 0, 4, 2).unwrap(),
            b"\x1b[<0;5;3M"
        );
        assert_eq!(
            report(mode, MouseEvent::Release, 0, 4, 2).unwrap(),
            b"\x1b[<0;5;3m"
        );
        assert_eq!(
            report(mode, MouseEvent::WheelUp, 0, 0, 0).unwrap(),
            b"\x1b[<64;1;1M"
        );
        assert_eq!(
            report(mode, MouseEvent::WheelDown, 0, 0, 0).unwrap(),
            b"\x1b[<65;1;1M"
        );
        assert_eq!(report(mode, MouseEvent::Drag, 0, 4, 2), None);
        assert_eq!(report(mode, MouseEvent::Motion, 0, 4, 2), None);
    }

    #[test]
    fn drag_mode_adds_motion_with_a_button() {
        let mode = TermMode::MOUSE_DRAG | TermMode::SGR_MOUSE;
        assert_eq!(
            report(mode, MouseEvent::Drag, 0, 0, 0).unwrap(),
            b"\x1b[<32;1;1M"
        );
        assert_eq!(
            report(mode, MouseEvent::Drag, BUTTON_RIGHT, 9, 9).unwrap(),
            b"\x1b[<34;10;10M"
        );
        assert_eq!(report(mode, MouseEvent::Motion, 0, 0, 0), None);
    }

    #[test]
    fn motion_mode_reports_everything() {
        let mode = TermMode::MOUSE_MOTION | TermMode::SGR_MOUSE;
        assert_eq!(
            report(mode, MouseEvent::Motion, 0, 2, 3).unwrap(),
            b"\x1b[<35;3;4M"
        );
        assert!(report(mode, MouseEvent::Drag, 1, 2, 3).is_some());
        assert!(report(mode, MouseEvent::Press, 1, 2, 3).is_some());
    }

    #[test]
    fn modifiers_add_to_the_button() {
        let mode = TermMode::MOUSE_REPORT_CLICK | TermMode::SGR_MOUSE;
        let all = MouseMods {
            shift: true,
            alt: true,
            ctrl: true,
        };
        assert_eq!(
            mouse_report(mode, MouseEvent::Press, BUTTON_MIDDLE, all, 0, 0).unwrap(),
            b"\x1b[<29;1;1M"
        );
        let ctrl = MouseMods { ctrl: true, ..NONE };
        assert_eq!(
            mouse_report(mode, MouseEvent::Press, 0, ctrl, 0, 0).unwrap(),
            b"\x1b[<16;1;1M"
        );
        let alt = MouseMods { alt: true, ..NONE };
        assert_eq!(
            mouse_report(mode, MouseEvent::WheelUp, 0, alt, 0, 0).unwrap(),
            b"\x1b[<72;1;1M"
        );
    }

    #[test]
    fn the_plain_encoding_offsets_by_32_and_releases_as_button_3() {
        let mode = TermMode::MOUSE_REPORT_CLICK;
        assert_eq!(
            report(mode, MouseEvent::Press, BUTTON_MIDDLE, 0, 0).unwrap(),
            vec![0x1b, b'[', b'M', 33, 33, 33]
        );
        assert_eq!(
            report(mode, MouseEvent::Release, BUTTON_MIDDLE, 9, 4).unwrap(),
            vec![0x1b, b'[', b'M', 35, 42, 37]
        );
        assert_eq!(
            report(mode, MouseEvent::WheelDown, 0, 0, 0).unwrap(),
            vec![0x1b, b'[', b'M', 97, 33, 33]
        );
    }

    #[test]
    fn the_plain_encoding_stops_past_column_223() {
        let mode = TermMode::MOUSE_REPORT_CLICK;
        assert_eq!(
            report(mode, MouseEvent::Press, 0, 222, 0).unwrap(),
            vec![0x1b, b'[', b'M', 32, 255, 33]
        );
        assert_eq!(report(mode, MouseEvent::Press, 0, 223, 0), None);
        assert_eq!(report(mode, MouseEvent::Press, 0, 0, 223), None);
    }

    #[test]
    fn the_utf8_encoding_reaches_2015() {
        let mode = TermMode::MOUSE_REPORT_CLICK | TermMode::UTF8_MOUSE;
        let mut want = b"\x1b[M ".to_vec();
        want.extend("\u{e9}!".bytes());
        assert_eq!(report(mode, MouseEvent::Press, 0, 200, 0).unwrap(), want);
        let far = report(mode, MouseEvent::Press, 0, 1982, 0).unwrap();
        assert!(far.ends_with(b"!") && far.len() == 3 + 1 + 2 + 1);
        assert_eq!(report(mode, MouseEvent::Press, 0, 1983, 0), None);
    }

    #[test]
    fn sgr_wins_over_utf8_and_has_no_limit() {
        let mode = TermMode::MOUSE_REPORT_CLICK | TermMode::UTF8_MOUSE | TermMode::SGR_MOUSE;
        assert_eq!(
            report(mode, MouseEvent::Press, 2, 500, 300).unwrap(),
            b"\x1b[<2;501;301M"
        );
    }
}
