fn main() {
    // Before anything is opened: a dev build never runs on the real data.
    if let Err(why) = naru_desktop::guard::check() {
        eprintln!("naru-desktop: refusing to start: {why}");
        std::process::exit(1);
    }
    let Some(layout_path) = naru_desktop::layout::default_path() else {
        eprintln!("naru-desktop: no home directory");
        std::process::exit(1);
    };
    gpui_platform::application().run(|cx| {
        gpui_component::init(cx);
        let data = naru_desktop::data::Data::open_default();
        let (window, _main) =
            naru_desktop::open_main(cx, data, layout_path).expect("open the main window");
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
