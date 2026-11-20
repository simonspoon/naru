//! The app's colours and styling tokens (tasks 2893, 2940): the person's Naru
//! theme, mapped onto gpui-component's. `naru::core::theme` owns the nine
//! slots and every variable derived from them; nothing here derives a colour
//! from the slots. [`Palette`] holds each of core's values as a colour (plus
//! the translucent tints `index.css` builds from core's triplets at fixed
//! alphas), [`colors`] chooses which gpui-component field each one lands on,
//! and [`tokens`] is the style guide's spacing, radii and type scale.

use std::sync::LazyLock;

use gpui::prelude::FluentBuilder;
use gpui::{
    App, BoxShadow, Global, Hsla, IntoElement, StatefulInteractiveElement, Styled, canvas, fill,
    point, px, relative, rgb, size,
};
use gpui_component::theme::{Theme, ThemeColor, ThemeMode, try_parse_color};
use naru::core::Theme as CoreTheme;

/// The style guide's (docs/style-guide.md) non-colour tokens, in pixels at the
/// web's 16px rem.
pub mod tokens {
    use gpui::{FontWeight, Pixels, px};

    /// The spacing ladder: 0.25 / 0.35 / 0.5 / 0.75 / 1 / 1.5 / 2.5 rem.
    pub const SPACE_0_25: Pixels = px(4.);
    pub const SPACE_0_35: Pixels = px(5.6);
    pub const SPACE_0_5: Pixels = px(8.);
    pub const SPACE_0_75: Pixels = px(12.);
    pub const SPACE_1: Pixels = px(16.);
    pub const SPACE_1_5: Pixels = px(24.);
    pub const SPACE_2_5: Pixels = px(40.);
    /// The whole ladder, smallest first.
    pub const SPACING: [Pixels; 7] = [
        SPACE_0_25, SPACE_0_35, SPACE_0_5, SPACE_0_75, SPACE_1, SPACE_1_5, SPACE_2_5,
    ];

    /// `--r-sm` chips, icons, buttons and fields; `--r-md` cards and panels;
    /// `--r-lg` bubbles and modals; `--r-pill`.
    pub const RADIUS_SM: Pixels = px(8.);
    pub const RADIUS_MD: Pixels = px(12.);
    pub const RADIUS_LG: Pixels = px(16.);
    pub const RADIUS_PILL: Pixels = px(999.);

    /// The type scale, smallest first; a range in the guide is at its top.
    /// `.live-meta`: mono, letter-spacing 1.2px.
    pub const TEXT_META: Pixels = px(10.5);
    /// 0.68-0.75rem: table headers, chips, nav meta, hints.
    pub const TEXT_XS: Pixels = px(12.);
    /// 0.8-0.85rem: badges, table cells, nav items.
    pub const TEXT_SM: Pixels = px(13.6);
    /// Chat bubbles (`.live-turn`), line-height 1.55.
    pub const TEXT_CHAT: Pixels = px(14.);
    /// Body, line-height 1.5.
    pub const TEXT_BODY: Pixels = px(14.5);
    /// 0.9rem: buttons (`button`).
    pub const TEXT_BUTTON: Pixels = px(14.4);
    /// 0.95rem: inputs.
    pub const TEXT_CONTROL: Pixels = px(15.2);
    /// `h2`, line-height 1.25.
    pub const TEXT_H2: Pixels = px(16.);
    /// `h1`, line-height 1.25.
    pub const TEXT_H1: Pixels = px(24.);

    /// A button's padding, `.3rem .9rem`.
    pub const BUTTON_PAD_Y: Pixels = px(4.8);
    pub const BUTTON_PAD_X: Pixels = px(14.4);
    /// The `--grid-line` backdrop's cell.
    pub const GRID_CELL: Pixels = px(32.);

    /// 400 body, 500 buttons, 600 headings, row titles and unread previews,
    /// 700 only the tiny uppercase `.live-who`.
    pub const WEIGHT_BODY: FontWeight = FontWeight::NORMAL;
    pub const WEIGHT_BUTTON: FontWeight = FontWeight::MEDIUM;
    pub const WEIGHT_HEADING: FontWeight = FontWeight::SEMIBOLD;
    pub const WEIGHT_STRONG: FontWeight = FontWeight::BOLD;

    /// The web's families (`index.css`): body, mono, and the wordmark's.
    pub const FONT_SANS: &str = "Inter";
    pub const FONT_MONO: &str = "Share Tech Mono";
    pub const FONT_BRAND: &str = "Orbitron";
}

/// The fonts the web loads from @fontsource (`main.tsx`), as the upstream
/// OFL TTFs under `assets/fonts` (task 2941): Inter 400/500/600, Share Tech
/// Mono 400, and Orbitron's variable font (its Reserved Font Name keeps it
/// unmodified, so it is not cut into static weights).
const FONTS: [&[u8]; 5] = [
    include_bytes!("../assets/fonts/Inter-Regular.ttf"),
    include_bytes!("../assets/fonts/Inter-Medium.ttf"),
    include_bytes!("../assets/fonts/Inter-SemiBold.ttf"),
    include_bytes!("../assets/fonts/ShareTechMono-Regular.ttf"),
    include_bytes!("../assets/fonts/Orbitron-VariableFont_wght.ttf"),
];

/// Adds the bundled fonts to the app's text system; once per app, before the
/// first window.
pub fn register_fonts(cx: &App) -> Result<(), String> {
    cx.text_system()
        .add_fonts(FONTS.iter().map(|f| (*f).into()).collect())
        .map_err(|e| e.to_string())
}

/// Names the bundled families on gpui-component's theme. [`apply`] calls it
/// after every reload, since `Theme::change` reloads the mode's theme config.
pub fn set_fonts(t: &mut Theme) {
    t.font_family = tokens::FONT_SANS.into();
    t.mono_font_family = tokens::FONT_MONO.into();
}

/// The workflow builder's per-kind node tints (`--wf-*`).
#[derive(Clone, Debug, PartialEq)]
pub struct WorkflowTints {
    pub trigger: Hsla,
    pub schedule: Hsla,
    pub prompt: Hsla,
    pub agent: Hsla,
    pub comment: Hsla,
    pub cli: Hsla,
    pub script: Hsla,
    pub branch: Hsla,
    pub decide: Hsla,
    pub switch: Hsla,
    pub task: Hsla,
    pub http: Hsla,
    pub flow: Hsla,
    pub output: Hsla,
    /// The Run pill.
    pub run: Hsla,
}

/// Every colour the web's stylesheet has, for one theme: core's slots and
/// derived variables as colours, and the tints `index.css` mixes from them.
/// Field names follow the web's variable names (`cyan` is the accent slot).
#[derive(Clone, Debug, PartialEq)]
pub struct Palette {
    /// `color-scheme` is dark.
    pub dark: bool,
    /// The `--text-glow*` neon shadows are on (`none` in a light theme).
    pub glow: bool,
    pub bg: Hsla,
    pub panel: Hsla,
    pub panel_raised: Hsla,
    pub text: Hsla,
    pub text_h: Hsla,
    pub muted: Hsla,
    pub cyan: Hsla,
    pub cyan_dim: Hsla,
    pub violet: Hsla,
    pub violet_deep: Hsla,
    pub violet_dim: Hsla,
    pub violet_edge: Hsla,
    pub magenta: Hsla,
    pub magenta_soft: Hsla,
    pub amber: Hsla,
    pub green: Hsla,
    pub red: Hsla,
    pub stderr_text: Hsla,
    pub on_accent: Hsla,
    pub on_accent_alt: Hsla,
    /// `--edge-rgb`, opaque; the edges below are it at an alpha.
    pub edge: Hsla,
    /// `--shadow-rgb`, opaque.
    pub shadow: Hsla,
    /// `--white-rgb`, opaque.
    pub white: Hsla,
    pub border: Hsla,
    pub border_bright: Hsla,
    pub hairline: Hsla,
    /// The colour of `--ring`, a 1px box-shadow.
    pub ring: Hsla,
    /// The colour of `--ring-focus`'s 1px line, and of its 18px glow.
    pub ring_focus: Hsla,
    pub ring_glow: Hsla,
    /// The colour of `--edge-cyan`, the inset 2px left edge.
    pub edge_cyan: Hsla,
    pub surface: Hsla,
    pub surface_raised: Hsla,
    pub surface_hover: Hsla,
    pub surface_field: Hsla,
    /// `--grid-line`, the 32px backdrop's 1px lines.
    pub grid_line: Hsla,
    /// The translucent fills of true backdrops (task 2953): `bg` and `panel`
    /// at the alpha that lets the grid show through faintly. Never a popover.
    pub bg_glass: Hsla,
    pub panel_glass: Hsla,
    /// `button`: the fill, the `:hover` fill, the hover's 12px glow, and the
    /// `:disabled` fill (muted at .1).
    pub button: Hsla,
    pub button_hover: Hsla,
    pub button_glow: Hsla,
    pub button_off: Hsla,
    pub wf: WorkflowTints,
}

impl Global for Palette {}

/// The built-in dark theme's palette, for a read before any theme is applied.
static DARK: LazyLock<Palette> = LazyLock::new(|| {
    Palette::new(&CoreTheme::builtin("dark").expect("the dark built-in exists"))
        .expect("the dark built-in parses")
});

/// The palette of the theme last [`apply`]ed (the dark built-in before that).
pub fn palette(cx: &App) -> &Palette {
    cx.try_global::<Palette>().unwrap_or(&DARK)
}

/// `"r, g, b"` (the shape of core's `--*-rgb`) as a colour.
fn triplet(text: &str) -> Option<Hsla> {
    let mut ch = text.split(',').map(|c| c.trim().parse::<u32>().ok());
    let (r, g, b) = (ch.next()??, ch.next()??, ch.next()??);
    (ch.next().is_none() && r < 256 && g < 256 && b < 256).then(|| rgb(r << 16 | g << 8 | b).into())
}

/// One of core's values as a colour: `#hex`, `r, g, b`, or
/// `rgba(<r, g, b | var(--x)>, a)` with the `var()` read from `theme`'s vars.
pub fn css_colour(theme: &CoreTheme, value: &str) -> Option<Hsla> {
    let value = value.trim();
    if value.starts_with('#') {
        return try_parse_color(value).ok();
    }
    let Some(inner) = value
        .strip_prefix("rgba(")
        .and_then(|v| v.strip_suffix(')'))
    else {
        return triplet(value);
    };
    let (channels, alpha) = inner.rsplit_once(',')?;
    let alpha: f32 = alpha.trim().parse().ok()?;
    let channels = channels.trim();
    let channels = match channels
        .strip_prefix("var(")
        .and_then(|v| v.strip_suffix(')'))
    {
        Some(name) => theme.vars.get(name.trim())?.as_str(),
        None => channels,
    };
    triplet(channels).map(|c| c.opacity(alpha))
}

impl Palette {
    /// `None` when a slot, or a variable core should have derived, is missing
    /// or does not parse.
    pub fn new(theme: &CoreTheme) -> Option<Palette> {
        let s = &theme.slots;
        let slot = |v: &str| css_colour(theme, v);
        let var = |k: &str| theme.vars.get(k).and_then(|v| css_colour(theme, v));
        let edge = var("--edge-rgb")?;
        let cyan = slot(&s.accent)?;
        let violet = slot(&s.accent2)?;
        // The built-in contrast theme's firmer edges (themes.css keys them on
        // `data-theme='contrast'`, so a custom copy of it has the defaults).
        let firm = theme.id == "contrast";
        Some(Palette {
            dark: theme.vars.get("color-scheme").map(String::as_str) != Some("light"),
            glow: theme.vars.get("--text-glow").map(String::as_str) != Some("none"),
            bg: slot(&s.bg)?,
            panel: slot(&s.panel)?,
            panel_raised: var("--panel-raised")?,
            text: slot(&s.text)?,
            text_h: var("--text-h")?,
            muted: slot(&s.muted)?,
            cyan,
            cyan_dim: cyan.opacity(0.35),
            violet,
            violet_deep: var("--violet-deep-rgb")?,
            violet_dim: violet.opacity(0.12),
            violet_edge: violet.opacity(0.4),
            magenta: var("--magenta-rgb")?,
            magenta_soft: var("--magenta-soft")?,
            amber: slot(&s.warn)?,
            green: slot(&s.good)?,
            red: slot(&s.bad)?,
            stderr_text: var("--stderr-text")?,
            on_accent: var("--on-accent")?,
            on_accent_alt: var("--on-accent-alt")?,
            edge,
            shadow: var("--shadow-rgb")?,
            white: var("--white-rgb")?,
            border: edge.opacity(if firm { 0.7 } else { 0.28 }),
            border_bright: edge.opacity(if firm { 0.95 } else { 0.55 }),
            hairline: edge.opacity(if firm { 0.4 } else { 0.16 }),
            ring: edge.opacity(if firm { 0.8 } else { 0.45 }),
            ring_focus: cyan.opacity(0.6),
            ring_glow: cyan.opacity(0.08),
            edge_cyan: cyan.opacity(0.55),
            surface: cyan.opacity(0.04),
            surface_raised: cyan.opacity(0.07),
            surface_hover: cyan.opacity(0.11),
            surface_field: var("--surface-field")?,
            grid_line: cyan.opacity(0.05),
            bg_glass: slot(&s.bg)?.opacity(0.6),
            panel_glass: slot(&s.panel)?.opacity(0.85),
            button: cyan.opacity(0.08),
            button_hover: cyan.opacity(0.16),
            button_glow: cyan.opacity(0.15),
            button_off: slot(&s.muted)?.opacity(0.1),
            wf: WorkflowTints {
                trigger: var("--wf-trigger")?,
                schedule: var("--wf-schedule")?,
                prompt: var("--wf-prompt")?,
                agent: var("--wf-agent")?,
                comment: var("--wf-comment")?,
                cli: var("--wf-cli")?,
                script: var("--wf-script")?,
                branch: var("--wf-branch")?,
                decide: var("--wf-decide")?,
                switch: var("--wf-switch")?,
                task: var("--wf-task")?,
                http: var("--wf-http")?,
                flow: var("--wf-flow")?,
                output: var("--wf-output")?,
                run: var("--wf-run")?,
            },
        })
    }
}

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

/// Lays the theme's [`Palette`] over `c`. Fields this does not name keep
/// gpui-component's values for the same mode; a theme whose palette does not
/// parse leaves `c` alone.
pub fn colors(c: &mut ThemeColor, theme: &CoreTheme) {
    let Some(p) = Palette::new(theme) else {
        return;
    };
    c.background = p.bg_glass;
    c.foreground = p.text;
    c.muted = p.panel_raised;
    c.muted_foreground = p.muted;
    // Popovers and menus stay opaque; the true backdrops are translucent so
    // the shell's grid shows through (see `grid_backdrop`).
    c.popover = p.panel;
    for surface in [
        &mut c.sidebar,
        &mut c.list,
        &mut c.list_even,
        &mut c.list_head,
        &mut c.title_bar,
        &mut c.status_bar,
        &mut c.tab_bar,
        &mut c.tab,
        &mut c.table,
        &mut c.table_even,
        &mut c.table_head,
        &mut c.table_foot,
    ] {
        *surface = p.panel_glass;
    }
    for ink in [
        &mut c.sidebar_foreground,
        &mut c.sidebar_accent_foreground,
        &mut c.popover_foreground,
        &mut c.secondary_foreground,
        &mut c.table_foot_foreground,
        &mut c.caret,
    ] {
        *ink = p.text;
    }
    for meta in [&mut c.tab_foreground, &mut c.table_head_foreground] {
        *meta = p.muted;
    }
    c.tab_active = p.panel_raised;
    c.tab_active_foreground = p.text_h;
    for hover in [
        &mut c.list_hover,
        &mut c.table_hover,
        &mut c.sidebar_accent,
        &mut c.secondary_hover,
    ] {
        *hover = p.surface_hover;
    }
    for raised in [
        &mut c.list_active,
        &mut c.table_active,
        &mut c.secondary,
        &mut c.secondary_active,
    ] {
        *raised = p.surface_raised;
    }
    for key in [
        &mut c.primary,
        &mut c.primary_hover,
        &mut c.primary_active,
        &mut c.button_primary,
        &mut c.button_primary_hover,
        &mut c.button_primary_active,
        &mut c.accent,
        &mut c.sidebar_primary,
        &mut c.link,
        &mut c.link_hover,
        &mut c.link_active,
        &mut c.list_active_border,
        &mut c.table_active_border,
        &mut c.chart_1,
        &mut c.cyan,
    ] {
        *key = p.cyan;
    }
    for ink in [
        &mut c.primary_foreground,
        &mut c.button_primary_foreground,
        &mut c.accent_foreground,
        &mut c.sidebar_primary_foreground,
    ] {
        *ink = p.on_accent;
    }
    for (v, fields) in [
        (
            p.violet,
            [
                &mut c.info,
                &mut c.info_hover,
                &mut c.info_active,
                &mut c.chart_2,
                &mut c.blue,
            ],
        ),
        (
            p.green,
            [
                &mut c.success,
                &mut c.success_hover,
                &mut c.success_active,
                &mut c.chart_3,
                &mut c.green,
            ],
        ),
        (
            p.amber,
            [
                &mut c.warning,
                &mut c.warning_hover,
                &mut c.warning_active,
                &mut c.chart_4,
                &mut c.yellow,
            ],
        ),
        (
            p.red,
            [
                &mut c.danger,
                &mut c.danger_hover,
                &mut c.danger_active,
                &mut c.chart_bearish,
                &mut c.red,
            ],
        ),
    ] {
        for f in fields {
            *f = v;
        }
    }
    c.chart_bullish = p.green;
    c.chart_5 = p.magenta;
    c.magenta = p.magenta;
    for line in [
        &mut c.border,
        &mut c.sidebar_border,
        &mut c.title_bar_border,
        &mut c.status_bar_border,
        &mut c.window_border,
        &mut c.scrollbar_thumb,
    ] {
        *line = p.border;
    }
    c.scrollbar_thumb_hover = p.border_bright;
    c.scrollbar = Hsla::transparent_black();
    for line in [&mut c.table_row_border, &mut c.chart_grid] {
        *line = p.hairline;
    }
    c.input = p.ring;
    c.ring = p.ring_focus;
    c.selection = p.cyan.opacity(0.3);
}

// ---- shared styles (task 2953): the web's button, card, field, selected row,
// headings and grid backdrop, in one place for every screen ----

fn shadow(color: Hsla, blur: f32, spread: f32) -> BoxShadow {
    let mut s = BoxShadow::new(px(0.), px(0.), color);
    s.blur_radius = px(blur);
    s.spread_radius = px(spread);
    s
}

/// The web's `button`: `--cyan` text on a cyan .08 fill, a transparent 1px
/// border, `--r-sm`, `.3rem .9rem` padding, 0.9rem / 500; hover raises the fill
/// to .16 with a 12px cyan .15 glow; disabled is muted text on muted .1 with no
/// hover. `on` (a selected tab or chip, no web equivalent) holds the hover
/// fill with a 1px `--edge-cyan` border. The glow is a box-shadow, which no
/// built-in theme turns off (themes.css only drops the `--text-glow*` shadows).
pub fn button<E: Styled + StatefulInteractiveElement + FluentBuilder>(
    el: E,
    on: bool,
    enabled: bool,
    cx: &App,
) -> E {
    let p = palette(cx).clone();
    let (fill, text, edge) = match (enabled, on) {
        (false, _) => (p.button_off, p.muted, Hsla::transparent_black()),
        (true, true) => (p.button_hover, p.cyan, p.edge_cyan),
        (true, false) => (p.button, p.cyan, Hsla::transparent_black()),
    };
    let (hover, glow) = (p.button_hover, vec![shadow(p.button_glow, 12., 0.)]);
    el.px(tokens::BUTTON_PAD_X)
        .py(tokens::BUTTON_PAD_Y)
        .flex()
        .items_center()
        .rounded(tokens::RADIUS_SM)
        .border_1()
        .border_color(edge)
        .bg(fill)
        .text_color(text)
        .text_size(tokens::TEXT_BUTTON)
        .font_weight(tokens::WEIGHT_BUTTON)
        .line_height(relative(1.5))
        .when(enabled, move |d| {
            d.hover(move |s| s.bg(hover).shadow(glow.clone()))
        })
}

/// A card or panel: `--surface` fill, `--border`, `--r-md`.
pub fn surface<E: Styled>(el: E, cx: &App) -> E {
    let p = palette(cx);
    el.bg(p.surface)
        .border_1()
        .border_color(p.border)
        .rounded(tokens::RADIUS_MD)
}

/// A selected row: `--surface-raised` wash and `--edge-cyan`, an inset 2px
/// cyan .55 line on the left.
pub fn selected_row<E: Styled>(el: E, cx: &App) -> E {
    let p = palette(cx);
    el.bg(p.surface_raised)
        .shadow(vec![BoxShadow::new(px(2.), px(0.), p.edge_cyan).inset()])
}

/// `h1`: 1.5rem / 600 / `--text-h`, line-height 1.25.
pub fn h1<E: Styled>(el: E, cx: &App) -> E {
    el.text_size(tokens::TEXT_H1)
        .font_weight(tokens::WEIGHT_HEADING)
        .text_color(palette(cx).text_h)
        .line_height(relative(1.25))
}

/// `h2`: 1rem / 600, line-height 1.25, keeping the inherited text colour (its
/// caller, prefs' `heading`, has no `cx`).
pub fn h2_scale<E: Styled>(el: E) -> E {
    el.text_size(tokens::TEXT_H2)
        .font_weight(tokens::WEIGHT_HEADING)
        .line_height(relative(1.25))
}

/// Meta text: `--font-mono` (Share Tech Mono) at the hint size in `--muted`.
pub fn mono_meta<E: Styled>(el: E, cx: &App) -> E {
    el.font_family(tokens::FONT_MONO)
        .text_size(tokens::TEXT_XS)
        .text_color(palette(cx).muted)
}

/// The static grid backdrop (`body`'s `--grid-line` 1px lines every 32px),
/// drawn once behind the dock; the translucent panels let it show.
pub fn grid_backdrop(cx: &App) -> impl IntoElement {
    let line = palette(cx).grid_line;
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let cell = f32::from(tokens::GRID_CELL);
            let (w, h) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
            let mut x = 0.;
            while x < w {
                let at = point(bounds.origin.x + px(x), bounds.origin.y);
                window.paint_quad(fill(
                    gpui::Bounds::new(at, size(px(1.), bounds.size.height)),
                    line,
                ));
                x += cell;
            }
            let mut y = 0.;
            while y < h {
                let at = point(bounds.origin.x, bounds.origin.y + px(y));
                window.paint_quad(fill(
                    gpui::Bounds::new(at, size(bounds.size.width, px(1.))),
                    line,
                ));
                y += cell;
            }
        },
    )
    .absolute()
    .size_full()
}

/// Makes `theme` the app's theme in every window: gpui-component's colours,
/// radius, base font size and font families, and the [`palette`] screens read.
pub fn apply(cx: &mut App, theme: &CoreTheme) {
    Theme::change(mode(theme), None, cx);
    Theme::update(cx, |t| {
        colors(&mut t.colors, theme);
        t.radius = tokens::RADIUS_SM;
        t.radius_lg = tokens::RADIUS_LG;
        t.font_size = tokens::TEXT_BODY;
        set_fonts(t);
    });
    if let Some(p) = Palette::new(theme) {
        // The code editor's token colours and chrome (task 2952).
        if let Some(h) = crate::files::syntax::highlight_theme(&p) {
            Theme::update(cx, |t| t.highlight_theme = h);
        }
        cx.set_global(p);
    }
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
        // The background is the slot at the translucent backdrop alpha.
        assert_eq!(c.background, colour("#f4f7fa").opacity(0.6));
        assert_eq!(c.foreground, colour("#162634"));
        assert_eq!(c.muted_foreground, colour("#546a7a"));
        assert_eq!(c.primary, colour("#00668a"));
        assert_eq!(c.success, colour("#0e7440"));
        assert_eq!(c.warning, colour("#965600"));
        assert_eq!(c.danger, colour("#be1c38"));
        // The panel slot is the surface of the sidebar (translucent) and
        // popovers (opaque).
        assert_eq!(c.sidebar, colour("#ffffff").opacity(0.85));
        assert_eq!(c.popover, colour("#ffffff"));
        // The border is core's derived `--edge-rgb` at the web's alpha.
        let edge = triplet(&light.vars["--edge-rgb"]).unwrap();
        assert_eq!(c.border, edge.opacity(0.28));
    }

    #[test]
    fn the_dark_builtin_is_dark_and_a_theme_with_a_bad_slot_is_left_alone() {
        let dark = CoreTheme::builtin("dark").unwrap();
        let mut c = ThemeColor::default();
        colors(&mut c, &dark);
        assert_eq!(mode(&dark), ThemeMode::Dark);
        assert_eq!(c.background, colour("#060a10").opacity(0.6));
        let mut broken = dark.clone();
        broken.slots.bg = "nope".into();
        let mut untouched = ThemeColor::default();
        colors(&mut untouched, &broken);
        assert_eq!(untouched, ThemeColor::default());
    }

    #[test]
    fn css_colour_reads_every_shape_core_writes() {
        let dark = CoreTheme::builtin("dark").unwrap();
        assert_eq!(css_colour(&dark, "#060a10"), Some(colour("#060a10")));
        assert_eq!(css_colour(&dark, "6, 10, 16"), Some(colour("#060a10")));
        assert_eq!(
            css_colour(&dark, "rgba(var(--bg-rgb), 0.85)"),
            Some(colour("#060a10").opacity(0.85))
        );
        assert_eq!(
            css_colour(&dark, "rgba(255, 255, 255, 0.92)"),
            Some(colour("#ffffff").opacity(0.92))
        );
        assert_eq!(css_colour(&dark, "rgba(var(--nope), 0.5)"), None);
        assert_eq!(css_colour(&dark, "1, 2, 3, 4"), None);
        assert_eq!(css_colour(&dark, "none"), None);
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
