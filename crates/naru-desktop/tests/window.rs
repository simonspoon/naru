//! Headless (GPUI TestPlatform) checks of the main window.

use gpui::{TestAppContext, px};
use naru_desktop::data::Data;
use naru_desktop::layout::{FIRST_SCREEN, Layout, Rect};

/// The first screen is the CC Dashboard, whose load ingests transcripts and
/// asks the usage endpoint: point both at nothing, not the real `~/.claude`
/// (thousands of sessions would hold the data thread for seconds) or network.
fn isolate_cc() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let none = std::env::temp_dir().join("naru-desktop-test-no-transcripts");
        // SAFETY: once, before any app of this test binary opens.
        unsafe {
            std::env::set_var("NARU_CC_PROJECTS_DIR", &none);
            std::env::set_var("NARU_CC_LEDGER", none.join("headless.jsonl"));
            std::env::set_var("NARU_CC_TOKEN", "test");
            std::env::set_var("NARU_CC_USAGE_URL", "http://127.0.0.1:9/");
        }
    });
}

#[gpui::test]
fn opens_one_main_window_on_the_first_screen(cx: &mut TestAppContext) {
    // The data thread is a real one, outside the test scheduler.
    isolate_cc();
    cx.executor().allow_parking();
    let tmp = tempfile::tempdir().unwrap();
    let (_, main) = cx.update(|cx| {
        gpui_component::init(cx);
        naru_desktop::open_main(
            cx,
            Data::open(tmp.path().join("naru.db")),
            tmp.path().join("layout.json"),
        )
        .expect("open the main window")
    });
    cx.run_until_parked();
    assert_eq!(cx.windows().len(), 1);
    // No layout file yet: the first launch ever opens the dashboard.
    assert_eq!(
        main.read_with(cx, |m, _| m.layout().screen.clone()),
        FIRST_SCREEN
    );
}

#[gpui::test]
fn reopens_where_the_saved_layout_left_the_window(cx: &mut TestAppContext) {
    // The data thread is a real one, outside the test scheduler.
    isolate_cc();
    cx.executor().allow_parking();
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("desktop").join("layout.json");
    let saved = Layout {
        screen: "projects/2".into(),
        window: Some(Rect {
            x: 120.,
            y: 80.,
            w: 900.,
            h: 600.,
        }),
        ..Layout::default()
    };
    saved.save(&path).unwrap();
    let (window, main) = cx.update(|cx| {
        gpui_component::init(cx);
        naru_desktop::open_main(cx, Data::open(tmp.path().join("naru.db")), path.clone())
            .expect("open the main window")
    });
    cx.run_until_parked();
    let bounds = window
        .update(cx, |_, window, _| window.window_bounds().get_bounds())
        .unwrap();
    assert_eq!(bounds.origin.x, px(120.));
    assert_eq!(bounds.origin.y, px(80.));
    assert_eq!(bounds.size.width, px(900.));
    assert_eq!(bounds.size.height, px(600.));
    // The shell adds its dock state to the layout; the rest is as saved.
    let layout = main.read_with(cx, |m, _| m.layout().clone());
    assert_eq!(layout.screen, saved.screen);
    assert_eq!(layout.window, saved.window);
}

#[gpui::test]
fn a_saved_window_that_is_off_every_display_or_tiny_opens_centered(cx: &mut TestAppContext) {
    isolate_cc();
    cx.executor().allow_parking();
    cx.update(gpui_component::init);
    for (x, w) in [(900_000., 900.), (120., 10.)] {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("layout.json");
        let saved = Layout {
            window: Some(Rect {
                x,
                y: 80.,
                w,
                h: 600.,
            }),
            ..Layout::default()
        };
        saved.save(&path).unwrap();
        let (window, _) = cx.update(|cx| {
            naru_desktop::open_main(cx, Data::open(tmp.path().join("naru.db")), path.clone())
                .expect("open the main window")
        });
        cx.run_until_parked();
        let bounds = window
            .update(cx, |_, window, _| window.window_bounds().get_bounds())
            .unwrap();
        assert_eq!(bounds.size.width, px(1000.), "x {x} w {w}");
        assert_ne!(bounds.origin.x, px(x), "x {x} w {w}");
    }
}
