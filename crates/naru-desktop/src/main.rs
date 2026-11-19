fn main() {
    gpui_platform::application().run(|cx| {
        gpui_component::init(cx);
        let window = naru_desktop::open_main(cx).expect("open the main window");
        window
            .update(cx, |_, window, cx| {
                window.on_window_should_close(cx, |_, cx| {
                    cx.quit();
                    true
                })
            })
            .ok();
        cx.activate(true);
    });
}
