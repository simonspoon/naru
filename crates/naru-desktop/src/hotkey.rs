//! The global mic shortcut (task 2896): Ctrl-Opt-Cmd-M, naru-mac's, works
//! while another app is frontmost and toggles the mic intent exactly as the
//! Live screen's switch does ([`crate::Main::toggle_mic`]). It does not
//! activate the window.
//!
//! `global-hotkey` registers the key with Carbon on the main thread (macOS
//! requires the manager to be created there, so [`register`] runs inside the
//! app's `run` closure, never in headless tests) and reports presses on a
//! process-wide channel; a thread forwards them into GPUI's foreground task.

use crate::Main;
use futures::StreamExt as _;
use futures::channel::mpsc::unbounded;
use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use gpui::{App, Entity, Global};

/// The chord: Ctrl-Opt-Cmd-M.
pub fn chord() -> HotKey {
    HotKey::new(
        Some(Modifiers::CONTROL | Modifiers::ALT | Modifiers::META),
        Code::KeyM,
    )
}

/// Keeps the registration alive for the life of the app.
struct Registered(#[allow(dead_code)] GlobalHotKeyManager);

impl Global for Registered {}

/// Registers the chord and routes its presses to `main`'s mic toggle. An
/// error (the chord is taken by another app, no permission) is logged by the
/// caller; the app runs without the shortcut. Call on the main thread.
pub fn register(cx: &mut App, main: &Entity<Main>) -> Result<(), String> {
    let manager = GlobalHotKeyManager::new().map_err(|e| e.to_string())?;
    let hotkey = chord();
    manager.register(hotkey).map_err(|e| e.to_string())?;
    let id = hotkey.id();
    let (tx, mut presses) = unbounded::<()>();
    std::thread::spawn(move || {
        let receiver = GlobalHotKeyEvent::receiver();
        while let Ok(event) = receiver.recv() {
            if event.id == id
                && event.state == HotKeyState::Pressed
                && tx.unbounded_send(()).is_err()
            {
                break;
            }
        }
    });
    let main = main.downgrade();
    cx.spawn(async move |cx| {
        while presses.next().await.is_some() {
            if main.update(cx, |m, _| m.toggle_mic()).is_err() {
                break;
            }
        }
    })
    .detach();
    cx.set_global(Registered(manager));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_chord_is_ctrl_opt_cmd_m() {
        let chord = chord();
        assert_eq!(chord.key, Code::KeyM);
        assert_eq!(
            chord.mods,
            Modifiers::CONTROL | Modifiers::ALT | Modifiers::META
        );
    }
}
