//! The code editor's and viewer's syntax colours, from the web's.
//!
//! The web paints a file with the Prism palette for the colour scheme (`vs`
//! for a light theme, `vsc-dark-plus` for every other: `prismStyleFor`), and
//! the CodeMirror editor takes its token colours out of that same object
//! (`frontend/src/editorTheme.ts`, `TOKEN_SOURCES`: which Prism token each
//! highlight tag reads). This is that mapping over gpui-component's capture
//! names, built into the `HighlightTheme` the code editor reads
//! (`Theme::highlight_theme`), so a file looks the same as it does in the
//! browser. The chrome beside it follows `editorChrome`: the active line is
//! the accent at .05, the gutter is `--panel`, and the box is transparent over
//! the pane's own surface. `theme::apply` sets it with the rest of the theme,
//! so a custom theme recolours the editor as it does the web's.
//!
//! A Prism token with no colour in the palette leaves its captures unstyled,
//! as there: they read in the text colour. Plain identifiers (`variable`) are
//! deliberately unstyled, like the web's. Not expressible: Prism's
//! `keyword.control-flow` (`#c586c0` in the dark palette), since gpui-component
//! styles `keyword.*` captures by their `keyword` prefix.

use crate::theme::Palette;
use gpui::{Hsla, Rgba};
use gpui_component::highlighter::HighlightTheme;
use serde_json::{Map, Value, json};
use std::sync::Arc;

/// The Prism tokens the editor reads, in `TOKEN_SOURCES` order, as
/// `(token, dark, light)`; `None` is a token the palette does not colour.
const PRISM: [(&str, Option<u32>, Option<u32>); 15] = [
    ("comment", Some(0x6a9955), Some(0x008000)),
    ("prolog", Some(0x6a9955), Some(0x008000)),
    ("keyword", Some(0x569cd6), Some(0x0000ff)),
    ("string", Some(0xce9178), Some(0xa31515)),
    ("attr-value", Some(0xce9178), Some(0x0000ff)),
    ("regex", Some(0xd16969), Some(0xff0000)),
    ("escape", Some(0xd7ba7d), None),
    ("number", Some(0xb5cea8), Some(0x36acaa)),
    ("boolean", Some(0x569cd6), Some(0x36acaa)),
    ("function", Some(0xdcdcaa), Some(0x393a34)),
    ("class-name", Some(0x4ec9b0), Some(0x2b91af)),
    ("constant", Some(0x9cdcfe), Some(0x36acaa)),
    ("tag", Some(0x569cd6), Some(0x800000)),
    ("attr-name", Some(0x9cdcfe), Some(0xff0000)),
    ("operator", Some(0xd4d4d4), Some(0x393a34)),
];

/// `punctuation` (separate: it is a table row of its own in Prism).
const PUNCTUATION: (Option<u32>, Option<u32>) = (Some(0xd4d4d4), Some(0x393a34));

/// Which Prism token each of gpui-component's capture names takes its colour
/// from (`TOKEN_SOURCES`), with the extra style the web adds (`bold`,
/// `underline`, or none): `(capture, token, extra)`.
const CAPTURES: [(&str, &str, &str); 29] = [
    ("comment", "comment", ""),
    ("comment.doc", "comment", ""),
    ("preproc", "prolog", ""),
    ("keyword", "keyword", ""),
    ("string", "string", ""),
    ("string.special", "string", ""),
    ("string.special.symbol", "string", ""),
    ("string.escape", "escape", ""),
    ("string.regex", "regex", ""),
    ("attribute", "attr-name", ""),
    ("number", "number", ""),
    ("boolean", "boolean", ""),
    ("function", "function", ""),
    ("constructor", "class-name", ""),
    ("type", "class-name", ""),
    ("enum", "class-name", ""),
    ("constant", "constant", ""),
    ("property", "constant", ""),
    ("label", "constant", ""),
    ("tag", "tag", ""),
    ("operator", "operator", ""),
    ("punctuation", "punctuation", ""),
    ("punctuation.bracket", "punctuation", ""),
    ("punctuation.delimiter", "punctuation", ""),
    ("punctuation.special", "punctuation", ""),
    ("punctuation.list_marker", "punctuation", ""),
    ("title", "keyword", "bold"),
    ("link_text", "string", "underline"),
    ("link_uri", "string", "underline"),
];

/// `#rrggbbaa`.
fn hex(c: Hsla) -> String {
    let c: Rgba = c.into();
    let b = |v: f32| (v.clamp(0., 1.) * 255.).round() as u8;
    format!("#{:02x}{:02x}{:02x}{:02x}", b(c.r), b(c.g), b(c.b), b(c.a))
}

fn plain(rgb: u32) -> String {
    format!("#{rgb:06x}")
}

/// The Prism colour of `token` for the scheme, if the palette has one.
pub fn prism(token: &str, dark: bool) -> Option<u32> {
    if token == "punctuation" {
        return if dark { PUNCTUATION.0 } else { PUNCTUATION.1 };
    }
    PRISM
        .iter()
        .find(|(t, ..)| *t == token)
        .and_then(|(_, d, l)| if dark { *d } else { *l })
}

/// The syntax half of the theme as the JSON gpui-component reads.
fn syntax(dark: bool) -> Value {
    let mut out = Map::new();
    for (capture, token, extra) in CAPTURES {
        let mut style = Map::new();
        if let Some(rgb) = prism(token, dark) {
            style.insert("color".into(), json!(plain(rgb)));
        }
        match extra {
            "bold" => {
                style.insert("font_weight".into(), json!(700));
            }
            "underline" => {
                style.insert("font_style".into(), json!("underline"));
            }
            _ => {}
        }
        if !style.is_empty() {
            out.insert(capture.into(), Value::Object(style));
        }
    }
    out.insert("emphasis".into(), json!({ "font_style": "italic" }));
    out.insert("emphasis.strong".into(), json!({ "font_weight": 700 }));
    Value::Object(out)
}

/// The highlight theme for a palette: Prism's colours for its colour scheme and
/// `editorChrome`'s active line, gutter and transparent box.
pub fn highlight_theme(p: &Palette) -> Option<Arc<HighlightTheme>> {
    let value = json!({
        "name": "naru",
        "appearance": if p.dark { "dark" } else { "light" },
        "style": {
            "editor.background": hex(p.cyan.opacity(0.)),
            "editor.foreground": hex(p.text),
            "editor.active_line.background": hex(p.cyan.opacity(0.05)),
            "editor.line_number": hex(p.muted),
            "editor.active_line_number": hex(p.text),
            "editor.gutter.background": hex(p.panel),
            "syntax": syntax(p.dark),
        },
    });
    serde_json::from_value::<HighlightTheme>(value)
        .ok()
        .map(Arc::new)
}

/// The colour a file name wears in the tree, a tab and the header
/// (`FilesView.tsx` `LANGUAGE_ACCENT` / `.files-accent-*`): by language family.
pub fn accent_of(language: Option<&str>) -> &'static str {
    match language.unwrap_or("") {
        "rust" | "go" | "c" | "cpp" | "csharp" | "swift" | "kotlin" | "java" | "objectivec"
        | "scala" | "dart" | "haskell" => "cyan",
        "python" | "ruby" | "shell" | "php" | "lua" | "perl" | "r" | "elixir" | "groovy"
        | "powershell" | "docker" | "makefile" => "green",
        "javascript" | "typescript" | "html" | "xml" | "css" | "scss" | "less" => "magenta",
        "json" | "yaml" | "toml" | "markdown" | "sql" | "csv" | "tsv" | "kql" | "diff" | "ini"
        | "protobuf" | "graphql" => "amber",
        _ => "muted",
    }
}

/// [`accent_of`] as the theme's colour.
pub fn accent_colour(language: Option<&str>, p: &Palette) -> Hsla {
    match accent_of(language) {
        "cyan" => p.cyan,
        "green" => p.green,
        "magenta" => p.magenta,
        "amber" => p.amber,
        _ => p.muted,
    }
}

/// The accent of a file by its name (what the tree knows before it is opened).
pub fn accent_of_name(name: &str, p: &Palette) -> Hsla {
    accent_colour(
        naru::core::files::language_for_path(std::path::Path::new(name)),
        p,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::Palette;
    use naru::core::Theme as CoreTheme;

    fn palette(id: &str) -> Palette {
        Palette::new(&CoreTheme::builtin(id).unwrap()).unwrap()
    }

    #[test]
    fn prism_colours_follow_the_colour_scheme() {
        assert_eq!(prism("keyword", true), Some(0x569cd6));
        assert_eq!(prism("keyword", false), Some(0x0000ff));
        assert_eq!(prism("string", true), Some(0xce9178));
        assert_eq!(prism("string", false), Some(0xa31515));
        // The light palette has no escape colour: left to the text colour.
        assert_eq!(prism("escape", false), None);
        assert_eq!(prism("punctuation", true), Some(0xd4d4d4));
    }

    #[test]
    fn the_highlight_theme_builds_for_dark_and_light() {
        for id in ["dark", "light"] {
            let theme = highlight_theme(&palette(id)).expect("the theme parses");
            let kw = theme.style.syntax.keyword.expect("keyword is coloured");
            let want: Hsla = gpui::rgb(prism("keyword", id == "dark").unwrap()).into();
            let style: gpui::HighlightStyle = kw.into();
            assert_eq!(style.color, Some(want), "{id}");
        }
    }

    #[test]
    fn accents_follow_the_language_family() {
        assert_eq!(accent_of(Some("rust")), "cyan");
        assert_eq!(accent_of(Some("python")), "green");
        assert_eq!(accent_of(Some("typescript")), "magenta");
        assert_eq!(accent_of(Some("markdown")), "amber");
        assert_eq!(accent_of(None), "muted");
        let p = palette("dark");
        assert_eq!(accent_of_name("main.rs", &p), p.cyan);
        assert_eq!(accent_of_name("README.md", &p), p.amber);
        assert_eq!(accent_of_name("notes.txt", &p), p.muted);
    }

    #[test]
    fn the_chrome_is_the_themes() {
        let p = palette("dark");
        let theme = highlight_theme(&p).unwrap();
        let active = theme.style.editor_active_line.unwrap();
        assert!((active.a - 0.05).abs() < 0.01);
        assert_eq!(theme.style.editor_gutter_background.unwrap().h, p.panel.h);
        assert_eq!(theme.style.editor_background.unwrap().a, 0.);
    }
}
