//! Headless (GPUI TestPlatform) checks of the Appearance tab's mark picker
//! (task 2963): each built-in skin's card holds a preview, the previews' clock
//! runs and cycles the modes, a custom skin has Export, and Export writes the
//! stored document, byte for byte, where the save dialog says.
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
}

const BODY: &str =
    "<!doctype html>\n<svg viewBox=\"0 0 64 64\"><circle cx=\"32\" cy=\"32\" r=\"20\"/></svg>\n";

#[gpui::test]
fn the_previews_run_and_a_custom_skin_exports_its_document(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let config = config_file(tmp.path());
    let db = tmp.path().join("naru.db");
    let mut store = Store::open(&db).unwrap();
    store.create_mark_skin("My/Skin", BODY).unwrap();
    let shell = open(cx, &db, tmp.path());

    // Each built-in skin has a preview inside its card, the custom one a tile.
    for id in ["waveform", "face", "blob", "custom-1"] {
        let preview = format!("prefs-skin-{id}-preview");
        shell.wait(cx, &preview, |s, cx| s.has(cx, &preview));
        let card = shell.find(cx, &format!("prefs-skin-{id}")).unwrap();
        let p = shell.find(cx, &preview).unwrap();
        assert!(card.contains(&p.center()), "{id}: preview inside its card");
        assert_eq!(f32::from(p.size.width), 64.0, "{id}: 4rem preview");
        assert_eq!(f32::from(p.size.height), 64.0, "{id}: 4rem preview");
    }
    assert!(shell.has(cx, "prefs-skin-custom-1-export"));
    assert!(
        !shell.has(cx, "prefs-skin-face-export"),
        "built-ins have no document to export"
    );

    // The clock runs, and the mode moves on from idle (the cycle itself is a unit test).
    let t0 = shell
        .main
        .read_with(cx, |m, _| m.prefs().appearance().clock());
    shell.wait(cx, "the clock to move", |s, cx| {
        s.main.read_with(cx, |m, _| m.prefs().appearance().clock()) > t0 + 0.3
    });
    let seen = std::cell::RefCell::new(std::collections::BTreeSet::new());
    shell.wait(cx, "the mode to change (idle, then hearing)", |s, cx| {
        let mode = s
            .main
            .read_with(cx, |m, _| m.prefs().appearance().preview_mode());
        seen.borrow_mut().insert(mode.name());
        seen.borrow().len() >= 2
    });

    // Export: the dialog suggests `<name>.html` (path-unsafe characters
    // dashed); the file written is the stored document.
    let out = tmp.path().join("exported.html");
    let target = out.clone();
    shell.click(cx, "prefs-skin-custom-1-export");
    shell.wait(cx, "the save dialog", |_, cx| cx.did_prompt_for_new_path());
    cx.simulate_new_path_selection(move |_| Some(target));
    shell.wait(cx, "the exported file", |_, _| out.exists());
    assert_eq!(std::fs::read_to_string(&out).unwrap(), BODY);
    assert!(
        shell
            .main
            .read_with(cx, |m, _| m.prefs().appearance().error().is_none())
    );

    // Nothing was written to the config by exporting.
    assert!(
        config_json(&config)["appearance"]
            .get("mark-skin")
            .is_none()
    );

    // A refused write (the path is a directory) shows under the picker.
    let dir = tmp.path().to_path_buf();
    shell.click(cx, "prefs-skin-custom-1-export");
    shell.wait(cx, "the second dialog", |_, cx| {
        cx.did_prompt_for_new_path()
    });
    cx.simulate_new_path_selection(move |_| Some(dir));
    shell.wait(cx, "the export error", |s, cx| {
        s.has(cx, "prefs-skin-error")
    });
}
