//! Headless (GPUI TestPlatform) check that the main window opens.

use gpui::TestAppContext;

#[gpui::test]
fn opens_one_main_window(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
        naru_desktop::open_main(cx).expect("open the main window");
    });
    cx.run_until_parked();
    assert_eq!(cx.windows().len(), 1);
}
