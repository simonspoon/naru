//! Headless (GPUI TestPlatform) checks of the Appearance tab's theme editor
//! (task 2949): an edit previews live on the window with nothing written,
//! Cancel reverts both the boxes and the window, Save stores the draft and the
//! window keeps it, and each box drives its colour picker and back. The
//! window's colour is the `bg` of the palette the shell applied.
//!
//! Alone in its binary: the config file is process-wide (`NARU_CONFIG_FILE`).

use gpui::{
    AppContext as _, Bounds, Entity, Hsla, Modifiers, Pixels, TestAppContext, VisualTestContext,
    WindowHandle,
};
use gpui_component::Root;
use gpui_component::color_picker::ColorPickerEvent;
use gpui_component::theme::try_parse_color;
use naru::core::Store;
use naru_desktop::Main;
use naru_desktop::data::Data;
use naru_desktop::layout::Layout;
use serde_json::Value;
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
        screen: "settings/appearance".into(),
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

    fn type_over(&self, cx: &mut TestAppContext, id: &str, text: &str) {
        self.click(cx, id);
        cx.simulate_keystrokes(self.window.into(), "cmd-a");
        cx.simulate_input(self.window.into(), text);
    }

    fn slot(&self, cx: &mut TestAppContext, key: &str) -> Option<String> {
        self.main
            .read_with(cx, |m, cx| m.prefs().appearance().slot_text(key, cx))
    }

    fn picked(&self, cx: &mut TestAppContext, key: &str) -> Option<Hsla> {
        let p = self
            .main
            .read_with(cx, |m, _| m.prefs().appearance().picker(key))?;
        p.read_with(cx, |p, _| p.value())
    }
}

/// The window's background: the palette's `bg` the shell applied.
fn window_bg(cx: &mut TestAppContext) -> Hsla {
    cx.update(|cx| naru_desktop::theme::palette(cx).bg)
}

fn colour(hex: &str) -> Hsla {
    try_parse_color(hex).unwrap()
}

#[gpui::test]
fn the_editor_previews_live_cancel_reverts_and_save_keeps(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let config = config_file(tmp.path());
    let db = tmp.path().join("naru.db");
    let store = Store::open(&db).unwrap();
    let dark_bg = naru::core::theme::show(&store, "dark").unwrap().slots.bg;
    let shell = open(cx, &db, tmp.path());

    // Duplicate Dark: the copy is picked and its editor opens.
    shell.click(cx, "prefs-theme-dark-copy");
    shell.wait(cx, "the editor", |s, cx| {
        s.has(cx, "prefs-theme-slot-bg") && s.has(cx, "prefs-theme-pick-bg")
    });
    shell.wait(cx, "the copy applied", |_, cx| {
        window_bg(cx) == colour(&dark_bg)
    });
    let stored = config_json(&config);
    assert_eq!(stored["appearance"]["theme"], "custom-1");
    assert_eq!(shell.picked(cx, "bg"), Some(colour(&dark_bg)));
    assert!(
        shell
            .main
            .read_with(cx, |m, _| m.prefs().appearance().preview().is_none())
    );

    // A typed colour previews at once, with nothing written.
    shell.type_over(cx, "prefs-theme-slot-bg", "#102030");
    shell.wait(cx, "the preview", |_, cx| {
        window_bg(cx) == colour("#102030")
    });
    assert_eq!(shell.picked(cx, "bg"), Some(colour("#102030")));
    assert_eq!(config_json(&config), stored);
    assert_eq!(
        naru::core::theme::show(&store, "custom-1")
            .unwrap()
            .slots
            .bg,
        dark_bg
    );
    // A box mid-edit keeps the last preview.
    shell.type_over(cx, "prefs-theme-slot-bg", "#10");
    shell.wait(cx, "the colour error", |s, cx| {
        s.has(cx, "prefs-theme-slot-bg-error")
    });
    assert_eq!(window_bg(cx), colour("#102030"));

    // Cancel: the box and the window back to the stored theme.
    shell.click(cx, "prefs-theme-cancel");
    shell.wait(cx, "the revert", |s, cx| {
        window_bg(cx) == colour(&dark_bg) && s.slot(cx, "bg").as_deref() == Some(dark_bg.as_str())
    });
    assert_eq!(shell.picked(cx, "bg"), Some(colour(&dark_bg)));
    assert_eq!(config_json(&config), stored);

    // A picked colour fills the box and previews too.
    let picker = shell
        .main
        .read_with(cx, |m, _| m.prefs().appearance().picker("accent"))
        .unwrap();
    picker.update(cx, |_, cx| {
        cx.emit(ColorPickerEvent::Change(Some(colour("#ff8800"))))
    });
    shell.wait(cx, "the picked accent", |s, cx| {
        s.slot(cx, "accent").as_deref() == Some("#ff8800")
    });
    assert!(shell.main.read_with(cx, |m, _| {
        m.prefs()
            .appearance()
            .preview()
            .is_some_and(|p| p.slots.accent == "#ff8800")
    }));
    shell.click(cx, "prefs-theme-cancel");
    shell.wait(cx, "no preview", |s, cx| {
        s.main
            .read_with(cx, |m, _| m.prefs().appearance().preview().is_none())
    });

    // Save: stored in the db, and the window keeps the colour.
    shell.type_over(cx, "prefs-theme-slot-bg", "#102030");
    shell.wait(cx, "the preview again", |_, cx| {
        window_bg(cx) == colour("#102030")
    });
    shell.click(cx, "prefs-theme-save");
    shell.wait(cx, "the theme in the db", |_, _| {
        naru::core::theme::show(&store, "custom-1")
            .unwrap()
            .slots
            .bg
            == "#102030"
    });
    shell.wait(cx, "the re-read", |s, cx| {
        s.main
            .read_with(cx, |m, _| m.prefs().appearance().preview().is_none())
            && !s.main.read_with(cx, |m, _| m.prefs().appearance().busy())
    });
    assert_eq!(window_bg(cx), colour("#102030"));
    // Cancel now goes back to what was saved, not to the original.
    shell.type_over(cx, "prefs-theme-slot-bg", "#203040");
    shell.wait(cx, "a second preview", |_, cx| {
        window_bg(cx) == colour("#203040")
    });
    shell.click(cx, "prefs-theme-cancel");
    shell.wait(cx, "back to the saved colour", |s, cx| {
        window_bg(cx) == colour("#102030") && s.slot(cx, "bg").as_deref() == Some("#102030")
    });

    // Picking Dark drops the custom theme from the window.
    shell.click(cx, "prefs-theme-dark");
    shell.wait(cx, "dark again", |_, cx| window_bg(cx) == colour(&dark_bg));
}
