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
        let (window, main) =
            naru_desktop::open_main(cx, data, layout_path).expect("open the main window");
        // Live (task 2896): poll serve, hold the mic socket, and the global
        // shortcut. A shortcut that cannot register leaves the app without it.
        main.update(cx, |m, cx| {
            let serve = naru_desktop::serve::Serve::from_env();
            m.set_board_surface(naru_desktop::whiteboard::web_factory(serve.base()));
            m.set_artifact_surface(
                serve.base(),
                naru_desktop::artifacts::web_factory(serve.base()),
            );
            m.set_files_web(naru_desktop::files::preview::web_factory());
            m.attach_live(serve, cx);
        });
        if let Err(why) = naru_desktop::hotkey::register(cx, &main) {
            eprintln!("naru-desktop: Ctrl-Opt-Cmd-M not registered: {why}");
        }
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
