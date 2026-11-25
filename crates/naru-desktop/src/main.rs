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
    // The icons gpui-component draws are SVGs this source serves.
    gpui_platform::application()
        .with_assets(naru_desktop::icons::Assets)
        .run(|cx| {
            gpui_component::init(cx);
            // The web's fonts (task 2941); a failure leaves the system fonts.
            // NARU_DESKTOP_SYSTEM_FONTS skips them: desktop-fonts-live.sh's
            // fallback run.
            if std::env::var_os("NARU_DESKTOP_SYSTEM_FONTS").is_none()
                && let Err(why) = naru_desktop::theme::register_fonts(cx)
            {
                eprintln!("naru-desktop: bundled fonts not registered: {why}");
            }
            // Named now for anything drawn before the first theme load applies.
            gpui_component::theme::Theme::update(cx, naru_desktop::theme::set_fonts);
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
                m.attach_header(serve.clone(), cx);
                m.attach_plugins(
                    serve.clone(),
                    naru_desktop::plugins::web_factory(serve.base()),
                    cx,
                );
                m.attach_live(serve, cx);
            });
            if let Err(why) = naru_desktop::hotkey::register(cx, &main) {
                eprintln!("naru-desktop: Ctrl-Opt-Cmd-M not registered: {why}");
            }
            // Cmd-Q and the close button quit unless a Files draft is unsaved
            // (task 2967).
            naru_desktop::files::quit::install(window.into(), &main, cx);
            // In-app simulated input for the live tests (task 3003): compiled
            // into a debug build only, never the real app.
            #[cfg(debug_assertions)]
            if let Some(path) = std::env::var_os(naru_desktop::sim_input::ENV)
                && let Err(why) = naru_desktop::sim_input::listen(path.as_ref(), window.into(), cx)
            {
                eprintln!("naru-desktop: simulated input socket not opened: {why}");
            }
            cx.activate(true);
        });
}
