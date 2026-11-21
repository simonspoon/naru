//! Headless (GPUI TestPlatform) checks of the Keyboard tab's chord recorder
//! (task 2963): `change` waits for a keystroke and binds the action to that one
//! chord in the web's canonical spelling, Escape and `cancel` abandon it, a
//! bare modifier keeps waiting, ⌘K is recorded rather than opening the
//! switcher, leaving the tab ends it, and Save stores the recorded chord.
//!
//! Alone in its binary: the config file is process-wide (`NARU_CONFIG_FILE`).

use gpui::{
    AppContext as _, Bounds, Entity, Modifiers, Pixels, TestAppContext, VisualTestContext,
    WindowHandle,
};
use gpui_component::Root;
use naru::core::Store;
use naru_desktop::Main;
use naru_desktop::data::Data;
use naru_desktop::layout::Layout;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn config_file(dir: &Path) -> PathBuf {
    let config = dir.join("config.json");
    // SAFETY: set before the app starts, and this binary holds one test.
    unsafe {
        std::env::set_var("NARU_CONFIG_FILE", &config);
        std::env::set_var("NARU_HOME", dir.join("home"));
        std::env::set_var("NARU_SERVE_URL", "http://127.0.0.1:9");
        std::env::set_var("NARU_AUDIO_URL", "http://127.0.0.1:9");
    }
    config
}

fn config_json(config: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(config).unwrap_or_else(|_| b"{}".to_vec())).unwrap()
}

struct Shell {
    window: WindowHandle<Root>,
    main: Entity<Main>,
}

fn open(cx: &mut TestAppContext, db: &Path, dir: &Path) -> Shell {
    cx.executor().allow_parking();
    let layout = dir.join("layout.json");
    Layout {
        screen: "settings/keyboard".into(),
        window: Some(naru_desktop::layout::Rect {
            x: 0.,
            y: 0.,
            w: 1400.,
            h: 3000.,
        }),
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

    fn has(&self, cx: &mut TestAppContext, id: &str) -> bool {
        self.find(cx, id).is_some()
    }

    fn click(&self, cx: &mut TestAppContext, id: &str) {
        self.wait(cx, id, |s, cx| s.find(cx, id).is_some());
        let at = self.find(cx, id).unwrap().center();
        self.visual(cx).simulate_click(at, Modifiers::none());
    }

    fn keys(&self, cx: &mut TestAppContext, keys: &str) {
        cx.simulate_keystrokes(self.window.into(), keys);
        cx.run_until_parked();
    }

    fn recording(&self, cx: &mut TestAppContext) -> Option<String> {
        self.main.read_with(cx, |m, _| {
            m.prefs().keyboard().recording().map(str::to_string)
        })
    }

    fn text(&self, cx: &mut TestAppContext, action: &str) -> Option<String> {
        self.main
            .read_with(cx, |m, cx| m.prefs().keyboard().text(action, cx))
    }

    /// Presses `change` on `action` and waits until it is recording.
    fn record(&self, cx: &mut TestAppContext, action: &str) {
        self.click(cx, &format!("prefs-key-{action}-record"));
        self.wait(cx, "the recording", |s, cx| {
            s.recording(cx).as_deref() == Some(action)
        });
    }
}

#[gpui::test]
fn a_recorded_chord_replaces_the_box_and_save_stores_it(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let config = config_file(tmp.path());
    let db = tmp.path().join("naru.db");
    Store::open(&db).unwrap();
    let shell = open(cx, &db, tmp.path());
    shell.wait(cx, "the keymap", |s, cx| {
        s.has(cx, "prefs-key-create-task-record")
            && s.main.read_with(cx, |m, _| m.prefs().keyboard().loaded())
    });
    for id in ["command-palette", "focus-left", "live-cancel"] {
        assert!(shell.has(cx, &format!("prefs-key-{id}-record")), "{id}");
    }
    assert_eq!(shell.recording(cx), None);
    assert_eq!(shell.text(cx, "create-task").as_deref(), Some("a"));

    // Control: ⌘K opens the switcher when nothing is recording.
    shell.keys(cx, "cmd-k");
    shell.wait(cx, "the switcher", |s, cx| s.has(cx, "switcher-panel"));
    shell.keys(cx, "cmd-k");
    shell.wait(cx, "the switcher shut", |s, cx| {
        !s.has(cx, "switcher-panel")
    });

    // A chord is recorded: one chord, replacing what the box held, in the
    // canonical spelling; the recording is over.
    shell.record(cx, "create-task");
    shell.keys(cx, "cmd-alt-j");
    shell.wait(cx, "the chord", |s, cx| {
        s.text(cx, "create-task").as_deref() == Some("Mod+Alt+j")
    });
    assert_eq!(shell.recording(cx), None);
    assert!(!shell.has(cx, "switcher-panel"));
    // The key after it is an ordinary key again: the box takes no more.
    shell.keys(cx, "cmd-k");
    shell.wait(cx, "the switcher again", |s, cx| {
        s.has(cx, "switcher-panel")
    });
    shell.keys(cx, "cmd-k");
    shell.wait(cx, "the switcher shut again", |s, cx| {
        !s.has(cx, "switcher-panel")
    });
    assert_eq!(shell.text(cx, "create-task").as_deref(), Some("Mod+Alt+j"));

    // A named key keeps the web's name; ⌘K is recorded, not obeyed.
    shell.record(cx, "focus-left");
    shell.keys(cx, "alt-left");
    shell.wait(cx, "the arrow", |s, cx| {
        s.text(cx, "focus-left").as_deref() == Some("Alt+ArrowLeft")
    });
    shell.record(cx, "live-listen");
    shell.keys(cx, "cmd-k");
    shell.wait(cx, "cmd-k", |s, cx| {
        s.text(cx, "live-listen").as_deref() == Some("Mod+k")
    });
    assert!(!shell.has(cx, "switcher-panel"));
    // ...which the palette already holds, so the screen says so.
    shell.wait(cx, "the clash", |s, cx| {
        s.has(cx, "prefs-key-live-listen-error") && s.has(cx, "prefs-key-command-palette-error")
    });

    // Escape cancels and changes nothing; so does cancel.
    shell.record(cx, "focus-up");
    let before = shell.text(cx, "focus-up");
    shell.keys(cx, "escape");
    shell.wait(cx, "escape to end it", |s, cx| s.recording(cx).is_none());
    assert_eq!(shell.text(cx, "focus-up"), before);
    shell.record(cx, "focus-up");
    shell.click(cx, "prefs-key-focus-up-record");
    shell.wait(cx, "cancel to end it", |s, cx| s.recording(cx).is_none());
    assert_eq!(shell.text(cx, "focus-up"), before);

    // A bare modifier keeps waiting; recording another action moves it.
    shell.record(cx, "focus-up");
    shell.keys(cx, "shift");
    assert_eq!(shell.recording(cx).as_deref(), Some("focus-up"));
    shell.record(cx, "focus-down");
    assert_eq!(shell.recording(cx).as_deref(), Some("focus-down"));
    // Reset all ends it too.
    shell.click(cx, "prefs-keys-reset-all");
    shell.wait(cx, "reset all to end it", |s, cx| s.recording(cx).is_none());
    assert_eq!(
        shell.text(cx, "live-listen").as_deref(),
        Some("Mod+Shift+L")
    );

    // Save stores the recorded chord, alone.
    shell.record(cx, "create-task");
    shell.keys(cx, "cmd-shift-/");
    shell.wait(cx, "the shifted symbol", |s, cx| {
        s.text(cx, "create-task").as_deref() == Some("Mod+Shift+?")
    });
    shell.click(cx, "prefs-keys-save");
    shell.wait(cx, "the chord in the file", |_, _| {
        config_json(&config)["keymap"] == json!({"create-task": ["Mod+Shift+?"]})
    });

    // Leaving the tab ends the recording and the next key is not taken.
    shell.record(cx, "focus-right");
    shell.click(cx, "settings-tab-hooks");
    shell.wait(cx, "the hooks tab", |s, cx| {
        s.has(cx, "prefs-watchers-queue")
    });
    // At once, not at the next key: the recording and its hook are gone.
    assert_eq!(shell.recording(cx), None);
    shell.keys(cx, "cmd-k");
    shell.wait(cx, "the switcher over the hooks tab", |s, cx| {
        s.has(cx, "switcher-panel")
    });
    assert_eq!(shell.recording(cx), None);

    // Leaving Settings altogether ends one at once too.
    shell.keys(cx, "escape");
    shell.wait(cx, "the switcher closed", |s, cx| {
        !s.has(cx, "switcher-panel")
    });
    shell.click(cx, "settings-tab-keyboard");
    shell.wait(cx, "the keyboard tab", |s, cx| {
        s.has(cx, "prefs-key-focus-right-record")
    });
    shell.record(cx, "focus-right");
    assert_eq!(shell.recording(cx).as_deref(), Some("focus-right"));
    shell.click(cx, "nav-kb");
    shell.wait(cx, "the recording to end", |s, cx| {
        s.recording(cx).is_none()
    });
}
