//! The bundled fonts (task 2941): registered on a real platform text system
//! (the default test platform's is a no-op), each family resolves to itself
//! rather than a fallback, and every theme reload names Inter and Share Tech
//! Mono on gpui-component's theme.

#![cfg(target_os = "macos")]

use gpui::{TestAppContext, TestDispatcher, font};
use gpui_component::ActiveTheme as _;
use naru::core::Theme as CoreTheme;
use naru_desktop::theme::{self, tokens};

fn real_text_system_app() -> TestAppContext {
    TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        std::sync::Arc::new(gpui_apple::AppleTextSystem::new()),
    )
}

#[test]
fn the_three_families_are_registered_and_resolve_to_themselves() {
    let cx = real_text_system_app();
    cx.update(|cx| {
        theme::register_fonts(cx).expect("register the bundled fonts");
        let ts = cx.text_system();
        let names = ts.all_font_names();
        for family in [tokens::FONT_SANS, tokens::FONT_MONO, tokens::FONT_BRAND] {
            assert!(
                names.iter().any(|n| n == family),
                "{family} not among the text system's fonts"
            );
            let resolved = ts
                .get_font_for_id(ts.resolve_font(&font(family)))
                .expect("a font for the resolved id");
            assert_eq!(resolved.family.as_ref(), family);
        }
    });
}

#[test]
fn every_theme_reload_names_the_bundled_families() {
    let cx = real_text_system_app();
    cx.update(|cx| {
        theme::register_fonts(cx).unwrap();
        gpui_component::init(cx);
        for id in ["light", "dark", "light"] {
            theme::apply(cx, &CoreTheme::builtin(id).unwrap());
            let t = cx.theme();
            assert_eq!(t.font_family.as_ref(), tokens::FONT_SANS, "after {id}");
            assert_eq!(t.mono_font_family.as_ref(), tokens::FONT_MONO, "after {id}");
        }
    });
}
