//! The app's colours (task 2893): the person's Naru theme, mapped onto
//! gpui-component's. `naru::core::theme` owns the nine slots and everything
//! derived from them; nothing here derives a colour, it only chooses which
//! gpui-component field each core value lands on.

use gpui::{App, Hsla, rgb};
use gpui_component::theme::{Theme, ThemeColor, ThemeMode, try_parse_color};
use naru::core::Theme as CoreTheme;

/// The theme to show: the active custom one, else the built-in the setting
/// names, else (`system`, nothing set, an id this build does not know) the
/// built-in dark or light following the window.
pub fn resolve(setting: Option<&str>, custom: Option<&CoreTheme>, system_dark: bool) -> CoreTheme {
    let setting = setting.unwrap_or("system");
    custom
        .filter(|_| setting.starts_with("custom-"))
        .cloned()
        .or_else(|| CoreTheme::builtin(setting))
        .unwrap_or_else(|| {
            CoreTheme::builtin(if system_dark { "dark" } else { "light" })
                .expect("the dark and light built-ins exist")
        })
}

pub fn mode(theme: &CoreTheme) -> ThemeMode {
    if theme.scheme == "light" {
        ThemeMode::Light
    } else {
        ThemeMode::Dark
    }
}

/// `"r, g, b"` (the shape of core's `--edge-rgb`) as a colour.
fn triplet(text: &str) -> Option<Hsla> {
    let mut ch = text.split(',').map(|c| c.trim().parse::<u32>().ok());
    let (r, g, b) = (ch.next()??, ch.next()??, ch.next()??);
    (r < 256 && g < 256 && b < 256).then(|| rgb(r << 16 | g << 8 | b).into())
}

/// Lays the theme's slots (and the `--edge-rgb` / `--panel-raised` /
/// `--on-accent` variables core derived from them) over `c`. Fields this does
/// not name keep gpui-component's values for the same mode.
pub fn colors(c: &mut ThemeColor, theme: &CoreTheme) {
    let hex = |v: &str| try_parse_color(v).ok();
    let s = &theme.slots;
    let (Some(bg), Some(panel), Some(text), Some(muted), Some(accent)) = (
        hex(&s.bg),
        hex(&s.panel),
        hex(&s.text),
        hex(&s.muted),
        hex(&s.accent),
    ) else {
        return;
    };
    let var = |k: &str| theme.vars.get(k);
    let edge = var("--edge-rgb").and_then(|v| triplet(v)).unwrap_or(muted);
    let raised = var("--panel-raised").and_then(|v| hex(v)).unwrap_or(panel);
    let on_accent = var("--on-accent").and_then(|v| hex(v)).unwrap_or(bg);

    c.background = bg;
    c.foreground = text;
    c.muted = raised;
    c.muted_foreground = muted;
    for surface in [
        &mut c.sidebar,
        &mut c.popover,
        &mut c.list,
        &mut c.list_even,
        &mut c.title_bar,
        &mut c.tab_bar,
    ] {
        *surface = panel;
    }
    for ink in [
        &mut c.sidebar_foreground,
        &mut c.popover_foreground,
        &mut c.caret,
    ] {
        *ink = text;
    }
    for hot in [&mut c.list_active, &mut c.list_hover, &mut c.sidebar_accent] {
        *hot = raised;
    }
    c.sidebar_accent_foreground = text;
    for key in [
        &mut c.primary,
        &mut c.primary_hover,
        &mut c.primary_active,
        &mut c.ring,
        &mut c.accent,
        &mut c.sidebar_primary,
        &mut c.link,
    ] {
        *key = accent;
    }
    for ink in [
        &mut c.primary_foreground,
        &mut c.accent_foreground,
        &mut c.sidebar_primary_foreground,
    ] {
        *ink = on_accent;
    }
    if let Some(v) = hex(&s.accent2) {
        c.info = v;
    }
    if let Some(v) = hex(&s.good) {
        c.success = v;
    }
    if let Some(v) = hex(&s.warn) {
        c.warning = v;
    }
    if let Some(v) = hex(&s.bad) {
        c.danger = v;
    }
    for line in [
        &mut c.border,
        &mut c.sidebar_border,
        &mut c.title_bar_border,
        &mut c.input,
    ] {
        *line = edge;
    }
    c.selection = Hsla { a: 0.3, ..accent };
}

/// Makes `theme` the app's theme in every window.
pub fn apply(cx: &mut App, theme: &CoreTheme) {
    Theme::change(mode(theme), None, cx);
    Theme::update(cx, |t| colors(&mut t.colors, theme));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn colour(hex: &str) -> Hsla {
        try_parse_color(hex).unwrap()
    }

    #[test]
    fn the_light_builtin_lands_on_the_light_mode_and_its_background() {
        let light = CoreTheme::builtin("light").unwrap();
        let mut c = ThemeColor::default();
        colors(&mut c, &light);
        assert_eq!(mode(&light), ThemeMode::Light);
        assert_eq!(c.background, colour("#f4f7fa"));
        assert_eq!(c.foreground, colour("#162634"));
        assert_eq!(c.muted_foreground, colour("#546a7a"));
        assert_eq!(c.primary, colour("#00668a"));
        assert_eq!(c.success, colour("#0e7440"));
        assert_eq!(c.warning, colour("#965600"));
        assert_eq!(c.danger, colour("#be1c38"));
        // The panel slot is the surface of the sidebar and popovers.
        assert_eq!(c.sidebar, colour("#ffffff"));
        assert_eq!(c.popover, colour("#ffffff"));
        // The border is core's derived `--edge-rgb`, not a slot.
        assert_eq!(c.border, triplet(&light.vars["--edge-rgb"]).unwrap());
    }

    #[test]
    fn the_dark_builtin_is_dark_and_a_theme_with_a_bad_slot_is_left_alone() {
        let dark = CoreTheme::builtin("dark").unwrap();
        let mut c = ThemeColor::default();
        colors(&mut c, &dark);
        assert_eq!(mode(&dark), ThemeMode::Dark);
        assert_eq!(c.background, colour("#060a10"));
        let mut broken = dark.clone();
        broken.slots.bg = "nope".into();
        let mut untouched = ThemeColor::default();
        colors(&mut untouched, &broken);
        assert_eq!(untouched, ThemeColor::default());
    }

    #[test]
    fn the_setting_picks_the_theme_and_system_follows_the_window() {
        let custom = CoreTheme::builtin("crimson").map(|t| CoreTheme {
            id: "custom-3".into(),
            builtin: false,
            ..t
        });
        let id = |s, c, dark| resolve(s, c, dark).id;
        assert_eq!(id(Some("contrast"), None, false), "contrast");
        assert_eq!(id(Some("custom-3"), custom.as_ref(), false), "custom-3");
        // A custom id with no theme behind it (or an unknown one) is `system`.
        assert_eq!(id(Some("custom-9"), None, true), "dark");
        assert_eq!(id(Some("mystery"), None, false), "light");
        assert_eq!(id(Some("system"), None, true), "dark");
        assert_eq!(id(None, None, false), "light");
    }
}
