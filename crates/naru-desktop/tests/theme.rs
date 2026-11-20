//! The theme mapping (task 2940): for every built-in theme, each of the nine
//! slots and each variable core derives from them is consumed by at least one
//! mapped field (a [`Palette`] field or a gpui-component `ThemeColor` field)
//! and that field holds core's value. A variable core starts producing that
//! no field consumes counts as unmapped and fails the test.

use gpui::{Hsla, TestAppContext, px, rgb};
use gpui_component::ActiveTheme as _;
use gpui_component::theme::{ThemeColor, ThemeMode, try_parse_color};
use naru::core::Theme as CoreTheme;
use naru::core::theme::{BUILTIN_THEMES, SLOT_NAMES};
use naru_desktop::theme::{self, Palette, tokens};

/// Core's value as a colour, parsed here independently of the app's parser:
/// `#hex`, `r, g, b`, `rgba(r, g, b | var(--x), a)`.
fn expected(core: &CoreTheme, value: &str) -> Option<Hsla> {
    let three = |t: &str| -> Option<Hsla> {
        let n: Vec<u32> = t
            .split(',')
            .map(|c| c.trim().parse().ok())
            .collect::<Option<_>>()?;
        (n.len() == 3).then(|| rgb(n[0] << 16 | n[1] << 8 | n[2]).into())
    };
    if value.starts_with('#') {
        return try_parse_color(value).ok();
    }
    if let Some(inner) = value
        .strip_prefix("rgba(")
        .and_then(|v| v.strip_suffix(')'))
    {
        let (ch, a) = inner.rsplit_once(',')?;
        let ch = ch.trim();
        let ch = match ch.strip_prefix("var(").and_then(|v| v.strip_suffix(')')) {
            Some(name) => core.vars.get(name)?.as_str(),
            None => ch,
        };
        let mut c = three(ch)?;
        c.a = a.trim().parse().ok()?;
        return Some(c);
    }
    three(value)
}

/// The mapped fields consuming core's `key` (a slot name or a variable).
fn consumers(key: &str, p: &Palette, c: &ThemeColor) -> Vec<(&'static str, Hsla)> {
    let w = &p.wf;
    match key {
        // `background`, `sidebar`, `tab_bar` and `table` are the translucent
        // `bg_glass` / `panel_glass` (pinned below); a popover stays opaque.
        "bg" | "--bg-rgb" => vec![("palette.bg", p.bg)],
        "panel" | "--panel" => vec![("palette.panel", p.panel), ("popover", c.popover)],
        "text" | "--text-rgb" => vec![
            ("palette.text", p.text),
            ("foreground", c.foreground),
            ("caret", c.caret),
        ],
        "muted" | "--muted-rgb" => vec![
            ("palette.muted", p.muted),
            ("muted_foreground", c.muted_foreground),
            ("tab_foreground", c.tab_foreground),
        ],
        "accent" | "--cyan-rgb" => vec![
            ("palette.cyan", p.cyan),
            ("primary", c.primary),
            ("button_primary", c.button_primary),
            ("link", c.link),
            ("list_active_border", c.list_active_border),
            ("chart_1", c.chart_1),
        ],
        "accent2" | "--violet-rgb" => vec![
            ("palette.violet", p.violet),
            ("info", c.info),
            ("chart_2", c.chart_2),
        ],
        "good" | "--green-rgb" => vec![
            ("palette.green", p.green),
            ("success", c.success),
            ("chart_3", c.chart_3),
        ],
        "warn" | "--amber-rgb" => vec![
            ("palette.amber", p.amber),
            ("warning", c.warning),
            ("chart_4", c.chart_4),
        ],
        "bad" | "--red-rgb" => vec![
            ("palette.red", p.red),
            ("danger", c.danger),
            ("chart_bearish", c.chart_bearish),
        ],
        "--magenta-rgb" => vec![
            ("palette.magenta", p.magenta),
            ("magenta", c.magenta),
            ("chart_5", c.chart_5),
        ],
        "--violet-deep-rgb" => vec![("palette.violet_deep", p.violet_deep)],
        "--edge-rgb" => vec![("palette.edge", p.edge)],
        "--shadow-rgb" => vec![("palette.shadow", p.shadow)],
        "--white-rgb" => vec![("palette.white", p.white)],
        "--panel-raised" => vec![
            ("palette.panel_raised", p.panel_raised),
            ("muted", c.muted),
            ("tab_active", c.tab_active),
        ],
        "--text-h" => vec![
            ("palette.text_h", p.text_h),
            ("tab_active_foreground", c.tab_active_foreground),
        ],
        "--surface-field" => vec![("palette.surface_field", p.surface_field)],
        "--on-accent" => vec![
            ("palette.on_accent", p.on_accent),
            ("primary_foreground", c.primary_foreground),
            ("button_primary_foreground", c.button_primary_foreground),
        ],
        "--on-accent-alt" => vec![("palette.on_accent_alt", p.on_accent_alt)],
        "--magenta-soft" => vec![("palette.magenta_soft", p.magenta_soft)],
        "--stderr-text" => vec![("palette.stderr_text", p.stderr_text)],
        "--wf-trigger" => vec![("palette.wf.trigger", w.trigger)],
        "--wf-schedule" => vec![("palette.wf.schedule", w.schedule)],
        "--wf-prompt" => vec![("palette.wf.prompt", w.prompt)],
        "--wf-agent" => vec![("palette.wf.agent", w.agent)],
        "--wf-comment" => vec![("palette.wf.comment", w.comment)],
        "--wf-cli" => vec![("palette.wf.cli", w.cli)],
        "--wf-script" => vec![("palette.wf.script", w.script)],
        "--wf-branch" => vec![("palette.wf.branch", w.branch)],
        "--wf-decide" => vec![("palette.wf.decide", w.decide)],
        "--wf-switch" => vec![("palette.wf.switch", w.switch)],
        "--wf-task" => vec![("palette.wf.task", w.task)],
        "--wf-http" => vec![("palette.wf.http", w.http)],
        "--wf-flow" => vec![("palette.wf.flow", w.flow)],
        "--wf-output" => vec![("palette.wf.output", w.output)],
        "--wf-run" => vec![("palette.wf.run", w.run)],
        _ => vec![],
    }
}

#[test]
fn every_slot_and_derived_var_of_every_builtin_is_mapped_to_cores_value() {
    let (mut unmapped, mut mismatches) = (Vec::new(), Vec::new());
    for b in &BUILTIN_THEMES {
        let core = CoreTheme::builtin(b.id).unwrap();
        let p = Palette::new(&core).unwrap_or_else(|| panic!("{}: palette", b.id));
        let mut c = ThemeColor::default();
        theme::colors(&mut c, &core);
        let slots = serde_json::to_value(&core.slots).unwrap();
        let mut keys: Vec<(String, String)> = SLOT_NAMES
            .iter()
            .map(|k| (k.to_string(), slots[k].as_str().unwrap().to_string()))
            .collect();
        keys.extend(core.vars.iter().map(|(k, v)| (k.clone(), v.clone())));
        for (key, value) in keys {
            let id = b.id;
            // The two non-colour variables: the scheme and the glow switch.
            if key == "color-scheme" {
                let dark = value == "dark";
                if p.dark != dark || (theme::mode(&core) == ThemeMode::Dark) != dark {
                    mismatches.push(format!("{id} {key}={value}: palette.dark / mode"));
                }
                continue;
            }
            if key.starts_with("--text-glow") {
                if value != "none" || p.glow {
                    mismatches.push(format!("{id} {key}={value}: palette.glow"));
                }
                continue;
            }
            let fields = consumers(&key, &p, &c);
            if fields.is_empty() {
                unmapped.push(format!("{id} {key}"));
                continue;
            }
            let Some(want) = expected(&core, &value) else {
                mismatches.push(format!("{id} {key}={value}: not a colour"));
                continue;
            };
            for (field, got) in fields {
                if got != want {
                    mismatches.push(format!("{id} {key}={value}: {field} is {got:?}"));
                }
            }
        }
        // The light theme (the only one with no glow) is the glow-off case.
        assert_eq!(p.glow, b.id != "light", "{}: glow", b.id);
    }
    println!(
        "unmapped = {}, mismatches = {}",
        unmapped.len(),
        mismatches.len()
    );
    assert!(unmapped.is_empty(), "unmapped: {unmapped:#?}");
    assert!(mismatches.is_empty(), "mismatches: {mismatches:#?}");
}

#[test]
fn the_web_only_tints_are_cores_edge_and_accent_at_the_stylesheets_alphas() {
    let at = |c: Hsla, a: f32| Hsla { a, ..c };
    for (id, border, bright, hairline, ring) in [
        ("dark", 0.28, 0.55, 0.16, 0.45),
        ("light", 0.28, 0.55, 0.16, 0.45),
        ("crimson", 0.28, 0.55, 0.16, 0.45),
        // themes.css gives contrast firmer edges.
        ("contrast", 0.7, 0.95, 0.4, 0.8),
    ] {
        let core = CoreTheme::builtin(id).unwrap();
        let p = Palette::new(&core).unwrap();
        let mut c = ThemeColor::default();
        theme::colors(&mut c, &core);
        assert_eq!(p.border, at(p.edge, border), "{id}");
        assert_eq!(c.border, p.border, "{id}");
        assert_eq!(p.border_bright, at(p.edge, bright), "{id}");
        assert_eq!(c.scrollbar_thumb_hover, p.border_bright, "{id}");
        assert_eq!(p.hairline, at(p.edge, hairline), "{id}");
        assert_eq!(c.table_row_border, p.hairline, "{id}");
        assert_eq!(p.ring, at(p.edge, ring), "{id}");
        assert_eq!(c.input, p.ring, "{id}");
        assert_eq!(p.ring_focus, at(p.cyan, 0.6), "{id}");
        assert_eq!(c.ring, p.ring_focus, "{id}");
        assert_eq!(p.surface, at(p.cyan, 0.04), "{id}");
        assert_eq!(p.surface_raised, at(p.cyan, 0.07), "{id}");
        assert_eq!(c.list_active, p.surface_raised, "{id}");
        assert_eq!(p.surface_hover, at(p.cyan, 0.11), "{id}");
        assert_eq!(c.list_hover, p.surface_hover, "{id}");
        assert_eq!(p.cyan_dim, at(p.cyan, 0.35), "{id}");
        assert_eq!(p.violet_dim, at(p.violet, 0.12), "{id}");
        assert_eq!(p.violet_edge, at(p.violet, 0.4), "{id}");
        assert_eq!(p.edge_cyan, at(p.cyan, 0.55), "{id}");
    }
}

#[test]
fn the_shared_styles_use_the_stylesheets_alphas_and_backdrops_are_translucent() {
    let at = |c: Hsla, a: f32| Hsla { a, ..c };
    for b in &BUILTIN_THEMES {
        let core = CoreTheme::builtin(b.id).unwrap();
        let p = Palette::new(&core).unwrap();
        let mut c = ThemeColor::default();
        theme::colors(&mut c, &core);
        let id = b.id;
        // `--grid-line`, and `button`'s fill, hover fill, glow and disabled fill.
        assert_eq!(p.grid_line, at(p.cyan, 0.05), "{id}");
        assert_eq!(p.button, at(p.cyan, 0.08), "{id}");
        assert_eq!(p.button_hover, at(p.cyan, 0.16), "{id}");
        assert_eq!(p.button_glow, at(p.cyan, 0.15), "{id}");
        assert_eq!(p.button_off, at(p.muted, 0.1), "{id}");
        // Backdrops are the slot at a translucent alpha; popovers are opaque.
        assert_eq!(p.bg_glass, at(p.bg, 0.6), "{id}");
        assert_eq!(p.panel_glass, at(p.panel, 0.85), "{id}");
        assert_eq!(c.background, p.bg_glass, "{id}");
        for (name, f) in [
            ("sidebar", c.sidebar),
            ("tab_bar", c.tab_bar),
            ("list", c.list),
            ("table", c.table),
        ] {
            assert_eq!(f, p.panel_glass, "{id} {name}");
        }
        assert_eq!(c.popover, p.panel, "{id}");
        assert_eq!(c.popover.a, 1.0, "{id}");
    }
}

#[test]
fn the_tokens_are_the_style_guides_ladder_radii_and_type_scale() {
    let rem = |r: f32| px(r * 16.);
    let ladder = [0.25, 0.35, 0.5, 0.75, 1., 1.5, 2.5].map(rem);
    assert_eq!(tokens::SPACING, ladder);
    assert_eq!(
        [tokens::RADIUS_SM, tokens::RADIUS_MD, tokens::RADIUS_LG],
        [px(8.), px(12.), px(16.)]
    );
    assert_eq!(tokens::TEXT_BODY, px(14.5));
    assert_eq!(tokens::TEXT_H1, rem(1.5));
    assert_eq!(tokens::TEXT_H2, rem(1.));
    // `button`: 0.9rem / 500, padding .3rem .9rem; `h1` / `h2`: 600.
    assert_eq!(tokens::TEXT_BUTTON, rem(0.9));
    assert_eq!(tokens::BUTTON_PAD_Y, rem(0.3));
    assert_eq!(tokens::BUTTON_PAD_X, rem(0.9));
    assert_eq!(tokens::WEIGHT_BUTTON, gpui::FontWeight::MEDIUM);
    assert_eq!(tokens::WEIGHT_HEADING, gpui::FontWeight::SEMIBOLD);
    assert_eq!(tokens::GRID_CELL, px(32.));
}

#[gpui::test]
fn apply_sets_the_colours_radius_font_size_and_palette(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
        // Before any theme is applied the palette is the dark built-in's.
        let dark = Palette::new(&CoreTheme::builtin("dark").unwrap()).unwrap();
        assert_eq!(theme::palette(cx), &dark);
        let light = CoreTheme::builtin("light").unwrap();
        theme::apply(cx, &light);
        let t = cx.theme();
        assert_eq!(t.mode, ThemeMode::Light);
        assert_eq!(
            t.colors.background,
            try_parse_color("#f4f7fa").unwrap().opacity(0.6)
        );
        assert_eq!(t.radius, tokens::RADIUS_SM);
        assert_eq!(t.radius_lg, tokens::RADIUS_LG);
        assert_eq!(t.font_size, tokens::TEXT_BODY);
        assert_eq!(theme::palette(cx), &Palette::new(&light).unwrap());
        // Applying again (as a theme switch does) keeps the tokens.
        theme::apply(cx, &CoreTheme::builtin("crimson").unwrap());
        assert_eq!(cx.theme().radius, tokens::RADIUS_SM);
        assert_eq!(
            cx.theme().colors.background,
            try_parse_color("#0f0608").unwrap().opacity(0.6)
        );
    });
}
