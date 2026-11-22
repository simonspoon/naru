//! In-app simulated input for the desktop live tests (task 3003).
//!
//! loki drives the app with real OS input: it activates the app, moves the
//! person's cursor and posts keystrokes to the frontmost app, so a live test
//! takes over the Mac while it runs. With `NARU_DESKTOP_INPUT_SOCKET=<path>`
//! set, a debug build instead listens on that Unix socket and delivers
//! clicks, drags, wheel scrolls, keys and typed text to its own window
//! through GPUI's `Window::dispatch_event` / `dispatch_keystroke`, the same
//! path a real event takes once the platform hands it over. The app is never
//! activated and the system cursor never moves, so a test can run while the
//! person uses another app. A release build (the real app) never opens it.
//!
//! The protocol is one JSON object per line, answered by one JSON line,
//! `{"ok":true}` or `{"error":"..."}`. Coordinates are screen points, as
//! `loki find` reports them, converted here to the window's content:
//!
//! ```text
//! {"op":"ping"}                                    -> {"ok":true,"pid":N}
//! {"op":"click","x":X,"y":Y,"button":"left|right","count":1,"modifiers":"cmd+shift"}
//! {"op":"move","x":X,"y":Y}
//! {"op":"drag","x1":X,"y1":Y,"x2":X,"y2":Y,"steps":10}
//! {"op":"wheel","x":X,"y":Y,"dx":0,"dy":250}       (loki's sign: +dy scrolls down)
//! {"op":"key","combo":"cmd+s"}                     (loki's spelling; return = enter)
//! {"op":"type","text":"hello"}
//! ```
//!
//! `scripts/desktop-sim-input.py` is the client; `scripts/desktop-live-lib.sh`
//! routes its `loki` input commands here when `NARU_DESKTOP_INPUT=app`.

use futures::StreamExt as _;
use futures::channel::{mpsc, oneshot};
use gpui::{
    AnyWindowHandle, App, AsyncApp, Keystroke, Modifiers, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, PlatformInput, Point, ScrollDelta, ScrollEvent, Window, point,
    px,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::io::{BufRead as _, BufReader, Write as _};
use std::os::unix::net::UnixListener;
use std::path::Path;
use std::time::Duration;

/// The env var naming the socket.
pub const ENV: &str = "NARU_DESKTOP_INPUT_SOCKET";

/// The pause between the events of one command (a drag's moves, a text's
/// characters), so each is laid out and painted before the next hit-tests.
const STEP: Duration = Duration::from_millis(16);

#[derive(Deserialize, Debug, PartialEq)]
#[serde(tag = "op", rename_all = "lowercase")]
pub enum Command {
    Ping,
    Click {
        x: f32,
        y: f32,
        #[serde(default)]
        button: Option<String>,
        #[serde(default)]
        count: Option<usize>,
        #[serde(default)]
        modifiers: Option<String>,
    },
    Move {
        x: f32,
        y: f32,
    },
    Drag {
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
        #[serde(default)]
        steps: Option<usize>,
    },
    Wheel {
        x: f32,
        y: f32,
        #[serde(default)]
        dx: f32,
        #[serde(default)]
        dy: f32,
    },
    Key {
        combo: String,
    },
    Type {
        text: String,
    },
}

type Request = (Command, oneshot::Sender<Result<Value, String>>);

/// Listens on `path` (a stale file there is replaced) and serves commands to
/// `window` on the foreground. Call on the main thread, inside the app's run.
pub fn listen(path: &Path, window: AnyWindowHandle, cx: &mut App) -> std::io::Result<()> {
    let _ = std::fs::remove_file(path);
    let listener = UnixListener::bind(path)?;
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    let (tx, mut requests) = mpsc::unbounded::<Request>();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let tx = tx.clone();
            std::thread::spawn(move || {
                let Ok(mut out) = stream.try_clone() else {
                    return;
                };
                for line in BufReader::new(stream).lines() {
                    let Ok(line) = line else { return };
                    if line.trim().is_empty() {
                        continue;
                    }
                    let reply = match serde_json::from_str::<Command>(&line) {
                        Err(e) => Err(format!("bad command: {e}")),
                        Ok(cmd) => {
                            let (done, result) = oneshot::channel();
                            if tx.unbounded_send((cmd, done)).is_err() {
                                return;
                            }
                            futures::executor::block_on(result)
                                .unwrap_or_else(|_| Err("the app went away".into()))
                        }
                    };
                    let body = match reply {
                        Ok(v) => v,
                        Err(e) => json!({ "error": e }),
                    };
                    if writeln!(out, "{body}").is_err() {
                        return;
                    }
                }
            });
        }
    });
    cx.spawn(async move |cx| {
        while let Some((cmd, done)) = requests.next().await {
            let _ = done.send(run(cmd, window, cx).await);
        }
    })
    .detach();
    Ok(())
}

async fn run(cmd: Command, window: AnyWindowHandle, cx: &mut AsyncApp) -> Result<Value, String> {
    let ok = json!({ "ok": true });
    match cmd {
        Command::Ping => Ok(json!({ "ok": true, "pid": std::process::id() })),
        Command::Move { x, y } => {
            let at = local(window, cx, x, y)?;
            send(window, cx, mouse_move(at, None, Modifiers::default()))?;
            Ok(ok)
        }
        Command::Click {
            x,
            y,
            button,
            count,
            modifiers,
        } => {
            let button = match button.as_deref() {
                None | Some("left") => MouseButton::Left,
                Some("right") => MouseButton::Right,
                Some(other) => return Err(format!("unknown button {other}")),
            };
            let modifiers = parse_modifiers(modifiers.as_deref().unwrap_or(""))?;
            let at = local(window, cx, x, y)?;
            send(window, cx, mouse_move(at, None, modifiers))?;
            pause(cx).await;
            for click_count in 1..=count.unwrap_or(1).max(1) {
                send(
                    window,
                    cx,
                    PlatformInput::MouseDown(MouseDownEvent {
                        button,
                        position: at,
                        modifiers,
                        click_count,
                        first_mouse: false,
                    }),
                )?;
                send(
                    window,
                    cx,
                    PlatformInput::MouseUp(MouseUpEvent {
                        button,
                        position: at,
                        modifiers,
                        click_count,
                    }),
                )?;
                pause(cx).await;
            }
            Ok(ok)
        }
        Command::Drag {
            x1,
            y1,
            x2,
            y2,
            steps,
        } => {
            let from = local(window, cx, x1, y1)?;
            let to = local(window, cx, x2, y2)?;
            let none = Modifiers::default();
            send(window, cx, mouse_move(from, None, none))?;
            pause(cx).await;
            send(
                window,
                cx,
                PlatformInput::MouseDown(MouseDownEvent {
                    button: MouseButton::Left,
                    position: from,
                    modifiers: none,
                    click_count: 1,
                    first_mouse: false,
                }),
            )?;
            let steps = steps.unwrap_or(10).max(1);
            for i in 1..=steps {
                pause(cx).await;
                let t = i as f32 / steps as f32;
                let at = point(from.x + (to.x - from.x) * t, from.y + (to.y - from.y) * t);
                send(window, cx, mouse_move(at, Some(MouseButton::Left), none))?;
            }
            pause(cx).await;
            send(
                window,
                cx,
                PlatformInput::MouseUp(MouseUpEvent {
                    button: MouseButton::Left,
                    position: to,
                    modifiers: none,
                    click_count: 1,
                }),
            )?;
            Ok(ok)
        }
        Command::Wheel { x, y, dx, dy } => {
            let at = local(window, cx, x, y)?;
            send(window, cx, mouse_move(at, None, Modifiers::default()))?;
            pause(cx).await;
            // loki's +dy scrolls the content down (shows what is below);
            // GPUI's delta is the platform's, where that is negative.
            send(
                window,
                cx,
                PlatformInput::Scroll(ScrollEvent {
                    position: at,
                    delta: ScrollDelta::Pixels(point(px(-dx), px(-dy))),
                    ..Default::default()
                }),
            )?;
            Ok(ok)
        }
        Command::Key { combo } => {
            let keystroke = parse_combo(&combo)?;
            window
                .update(cx, |_, window, cx| {
                    window.dispatch_keystroke(keystroke, cx);
                })
                .map_err(|e| e.to_string())?;
            Ok(ok)
        }
        Command::Type { text } => {
            for c in text.chars() {
                let keystroke = char_keystroke(c);
                window
                    .update(cx, |_, window, cx| {
                        window.dispatch_keystroke(keystroke, cx);
                    })
                    .map_err(|e| e.to_string())?;
                pause(cx).await;
            }
            Ok(ok)
        }
    }
}

async fn pause(cx: &mut AsyncApp) {
    cx.background_executor().timer(STEP).await;
}

fn send(window: AnyWindowHandle, cx: &mut AsyncApp, event: PlatformInput) -> Result<(), String> {
    window
        .update(cx, |_, window, cx| {
            window.dispatch_event(event, cx);
        })
        .map_err(|e| e.to_string())
}

fn mouse_move(
    position: Point<gpui::Pixels>,
    pressed_button: Option<MouseButton>,
    modifiers: Modifiers,
) -> PlatformInput {
    PlatformInput::MouseMove(MouseMoveEvent {
        position,
        pressed_button,
        modifiers,
    })
}

/// A screen point as a point in the window's content (below the title bar).
fn local(
    window: AnyWindowHandle,
    cx: &mut AsyncApp,
    x: f32,
    y: f32,
) -> Result<Point<gpui::Pixels>, String> {
    window
        .update(cx, |_, window: &mut Window, _| {
            to_content(window.bounds(), window.viewport_size(), x, y)
        })
        .map_err(|e| e.to_string())
}

/// `bounds` is the window's frame in screen points, title bar included;
/// the content (`viewport`) sits at its bottom.
pub fn to_content(
    bounds: gpui::Bounds<gpui::Pixels>,
    viewport: gpui::Size<gpui::Pixels>,
    x: f32,
    y: f32,
) -> Point<gpui::Pixels> {
    let titlebar = bounds.size.height - viewport.height;
    point(px(x) - bounds.origin.x, px(y) - bounds.origin.y - titlebar)
}

/// loki's `cmd+shift+s` (also `ctrl`, `alt`/`option`, `shift`, `fn`) as
/// modifiers alone.
fn parse_modifiers(spec: &str) -> Result<Modifiers, String> {
    let mut m = Modifiers::default();
    for part in spec.split('+').filter(|p| !p.is_empty()) {
        match part.to_ascii_lowercase().as_str() {
            "cmd" | "command" => m.platform = true,
            "ctrl" | "control" => m.control = true,
            "alt" | "option" | "opt" => m.alt = true,
            "shift" => m.shift = true,
            "fn" => m.function = true,
            other => return Err(format!("unknown modifier {other}")),
        }
    }
    Ok(m)
}

/// loki's key combo (`cmd+s`, `return`, `ctrl+alt+cmd+m`) as a GPUI
/// keystroke. Its last `+` part is the key; `return` is GPUI's `enter`,
/// `esc` its `escape`, `delete` its `backspace` (the Mac key's name).
pub fn parse_combo(combo: &str) -> Result<Keystroke, String> {
    let (mods, key) = match combo.rsplit_once('+') {
        Some((mods, "")) => (mods.trim_end_matches('+'), "+"),
        Some((mods, key)) => (mods, key),
        None => ("", combo),
    };
    let modifiers = parse_modifiers(mods)?;
    let key = match key.to_ascii_lowercase().as_str() {
        "" => return Err(format!("no key in {combo:?}")),
        "return" => "enter".to_string(),
        "esc" => "escape".to_string(),
        "delete" => "backspace".to_string(),
        "forwarddelete" => "delete".to_string(),
        "page_up" | "pageup" => "pageup".to_string(),
        "page_down" | "pagedown" => "pagedown".to_string(),
        k => k.to_string(),
    };
    Ok(Keystroke {
        modifiers,
        key,
        key_char: None,
    })
}

/// One typed character: its key with the shift an uppercase letter needs,
/// and the character itself as the text it inserts.
pub fn char_keystroke(c: char) -> Keystroke {
    match c {
        '\n' => Keystroke {
            modifiers: Modifiers::default(),
            key: "enter".into(),
            key_char: Some("\n".into()),
        },
        '\t' => Keystroke {
            modifiers: Modifiers::default(),
            key: "tab".into(),
            key_char: Some("\t".into()),
        },
        ' ' => Keystroke {
            modifiers: Modifiers::default(),
            key: "space".into(),
            key_char: Some(" ".into()),
        },
        c => Keystroke {
            modifiers: Modifiers {
                shift: c.is_uppercase(),
                ..Default::default()
            },
            key: c.to_lowercase().collect(),
            key_char: Some(c.to_string()),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Bounds, size};

    #[test]
    fn a_screen_point_lands_below_the_title_bar() {
        let bounds = Bounds::new(point(px(100.), px(50.)), size(px(800.), px(628.)));
        let p = to_content(bounds, size(px(800.), px(600.)), 150., 108.);
        assert_eq!(p, point(px(50.), px(30.)));
    }

    #[test]
    fn loki_combos_parse() {
        let k = parse_combo("cmd+shift+s").unwrap();
        assert!(k.modifiers.platform && k.modifiers.shift && !k.modifiers.control);
        assert_eq!(k.key, "s");
        assert_eq!(parse_combo("return").unwrap().key, "enter");
        assert_eq!(parse_combo("ctrl+g").unwrap().key, "g");
        assert!(parse_combo("ctrl+g").unwrap().modifiers.control);
        assert_eq!(parse_combo("cmd++").unwrap().key, "+");
        assert!(parse_combo("hyper+x").is_err());
    }

    #[test]
    fn typed_characters_carry_their_text() {
        let k = char_keystroke('A');
        assert_eq!((k.key.as_str(), k.key_char.as_deref()), ("a", Some("A")));
        assert!(k.modifiers.shift);
        assert_eq!(char_keystroke(' ').key, "space");
        assert_eq!(char_keystroke('/').key_char.as_deref(), Some("/"));
    }

    #[test]
    fn commands_parse_from_json() {
        let c: Command = serde_json::from_str(r#"{"op":"key","combo":"cmd+s"}"#).unwrap();
        assert_eq!(
            c,
            Command::Key {
                combo: "cmd+s".into()
            }
        );
        let c: Command = serde_json::from_str(r#"{"op":"click","x":1,"y":2}"#).unwrap();
        assert!(matches!(c, Command::Click { count: None, .. }));
    }
}
