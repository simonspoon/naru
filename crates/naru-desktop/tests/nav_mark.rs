//! Headless (GPUI TestPlatform) check of the nav's animated mark (task 3008):
//! drawn by default, gone when Settings > Appearance turns it off, back when
//! it is turned on, with no relaunch.
//!
//! Alone in its binary: the config file is process-wide (`NARU_CONFIG_FILE`).

mod common;

use gpui::{
    AnyWindowHandle, AppContext as _, Bounds, Modifiers, Pixels, TestAppContext, VisualTestContext,
};
use naru::core::Store;
use naru_desktop::data::Data;
use naru_desktop::layout::Layout;
use std::time::{Duration, Instant};

fn find(cx: &mut VisualTestContext, id: &str) -> Option<Bounds<Pixels>> {
    cx.debug_bounds(Box::leak(id.to_string().into_boxed_str()))
}

/// Draws until `id` is (or is not) on screen.
fn wait(
    cx: &mut TestAppContext,
    vcx: &mut VisualTestContext,
    window: AnyWindowHandle,
    id: &str,
    on: bool,
) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        cx.run_until_parked();
        cx.update_window(window, |_, w, cx| {
            w.refresh();
            w.draw(cx).clear(cx);
        })
        .unwrap();
        if find(vcx, id).is_some() == on {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {id} {on}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn click(cx: &mut TestAppContext, vcx: &mut VisualTestContext, window: AnyWindowHandle, id: &str) {
    wait(cx, vcx, window, id, true);
    let at = find(vcx, id).unwrap().center();
    vcx.simulate_click(at, Modifiers::none());
}

#[gpui::test]
fn the_nav_mark_follows_the_appearance_switch(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config.json");
    // SAFETY: set before the app starts, and this binary holds one test.
    unsafe {
        std::env::set_var("NARU_CONFIG_FILE", &config);
        std::env::set_var("NARU_HOME", dir.path().join("home"));
        std::env::set_var("NARU_SERVE_URL", "http://127.0.0.1:9");
        std::env::set_var("NARU_AUDIO_URL", "http://127.0.0.1:9");
    }
    let db = dir.path().join("naru.db");
    drop(Store::open(&db).unwrap());
    let layout = dir.path().join("layout.json");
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
    let (window, _main) = cx.update(|cx| {
        gpui_component::init(cx);
        common::open_main(cx, Data::open(db.clone()), layout).expect("open the main window")
    });
    let mut vcx = VisualTestContext::from_window(window.into(), cx);
    wait(cx, &mut vcx, window.into(), "nav-mark", true);
    click(cx, &mut vcx, window.into(), "prefs-nav-mark");
    wait(cx, &mut vcx, window.into(), "nav-mark", false);
    click(cx, &mut vcx, window.into(), "prefs-nav-mark");
    wait(cx, &mut vcx, window.into(), "nav-mark", true);
}
