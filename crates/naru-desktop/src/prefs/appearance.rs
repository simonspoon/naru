//! The Settings screen's Appearance tab: the colour theme, the editor of a
//! custom theme, the live mark's skin and the nav mark switch
//! (`AppearanceSection.tsx`, `ThemeEditor.tsx`).
//!
//! Like the web there is no draft for the picks: a pick is saved at once and the
//! shell, which reads the appearance on every reload, applies it live. The
//! calls are the ones the API handlers make, on the data thread behind the
//! config guard:
//! - pick: `theme::save_appearance(store, {theme: id | None for system})`
//!   (`update_config_appearance`; it refuses a custom theme that does not exist);
//! - Duplicate: `theme::create_from(store, id, None)` then picks the copy;
//! - Delete: `theme::delete(store, id)` (clears the saved setting when it was
//!   the active one);
//! - the editor's Save: `theme::update(store, id, name, &CustomThemeSlotsPatch)`
//!   with the changed slots only; its contrast warnings are `theme::preview`;
//! - mark skin: `theme::save_appearance` with `mark-skin`, `theme::delete_mark_skin`,
//!   `Store::create_mark_skin` for an import, the nav mark `save_appearance` with
//!   `nav-mark` (`off` stored, on removes the key).
//!
//! The pure parts are `theme.ts`'s `parseSetting`, `normalizeHex`, `SLOT_ROWS`,
//! `warningText` and `themeSwatch`, and `markSkinCustom.ts`'s `importName`.
//!
//! **Not ported**: the mark previews (web canvases and sandboxed iframes), the
//! skin export (a browser download), and the editor's live preview while typing
//! (the colours apply when saved, not per keystroke), and its colour pickers
//! (hex text only).

use super::{button, core_err, error_label, heading, label, line_input, muted, switch};
use crate::Main;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, IntoElement, ParentElement,
    PathPromptOptions, StatefulInteractiveElement, Styled, Subscription, WeakEntity, Window, div,
    px,
};
use gpui_component::ActiveTheme;
use gpui_component::input::{InputEvent, InputState};
use gpui_component::theme::try_parse_color;
use naru::core::config;
use naru::core::{ContrastWarning, CustomThemeSlotsPatch, Store, Theme, ThemeSlots};
use std::collections::HashMap;

/// The built-in theme ids, after `system` (`THEME_SETTINGS`).
pub const BUILTIN_THEMES: [&str; 4] = ["dark", "light", "contrast", "crimson"];

/// The built-in mark skins and their labels.
pub const SKINS: [(&str, &str); 3] = [("waveform", "Waveform"), ("face", "Face"), ("blob", "Blob")];

/// `custom-<digits>`.
pub fn is_custom_id(id: &str) -> bool {
    id.strip_prefix("custom-")
        .is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
}

/// A stored or configured value as a setting; anything unknown is `system`.
/// The pre-rename id `red` is `crimson`.
pub fn parse_setting(value: Option<&str>) -> String {
    let v = match value {
        Some("red") => "crimson",
        Some(v) => v,
        None => return "system".to_string(),
    };
    if is_custom_id(v) || v == "system" || BUILTIN_THEMES.contains(&v) {
        v.to_string()
    } else {
        "system".to_string()
    }
}

/// The nine slots, in the order the editor lists them: key, label.
pub const SLOT_ROWS: [(&str, &str); 9] = [
    ("bg", "Background"),
    ("panel", "Panel"),
    ("text", "Text"),
    ("muted", "Muted text"),
    ("accent", "Accent"),
    ("accent2", "Second accent"),
    ("good", "Good"),
    ("warn", "Warning"),
    ("bad", "Bad"),
];

/// A typed colour as the server's lowercase `#rrggbb`, or `None` when it is
/// not a complete hex colour. Accepts `#rgb` / `rgb` shorthand and a missing `#`.
pub fn normalize_hex(input: &str) -> Option<String> {
    let t = input.trim();
    let h = t.strip_prefix('#').unwrap_or(t);
    if !matches!(h.len(), 3 | 6) || !h.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let h = h.to_lowercase();
    Some(if h.len() == 3 {
        format!("#{}", h.chars().flat_map(|c| [c, c]).collect::<String>())
    } else {
        format!("#{h}")
    })
}

/// One contrast warning as a sentence, e.g. `Text on panel 3.9:1 — below 4.5:1`.
pub fn warning_text(w: &ContrastWarning) -> String {
    let name = |k: &str| match k {
        "bg" => "background".to_string(),
        "panel" => "panel".to_string(),
        "text" => "text".to_string(),
        "muted" => "muted text".to_string(),
        other => other.to_string(),
    };
    let (fg, bg) = w.pair.split_once('/').unwrap_or((&w.pair, ""));
    let head = name(fg);
    let mut chars = head.chars();
    let head = chars
        .next()
        .map(|c| c.to_uppercase().collect::<String>() + chars.as_str())
        .unwrap_or_default();
    format!(
        "{head} on {} {:.1}:1 — below {}:1",
        name(bg),
        w.ratio,
        w.min
    )
}

/// The four swatch colours a picker row draws for a theme.
pub fn theme_swatch(t: &Theme) -> [String; 4] {
    [
        t.slots.bg.clone(),
        t.slots.panel.clone(),
        t.slots.text.clone(),
        t.slots.accent.clone(),
    ]
}

/// A picked file's skin name: its name without the extension, cut to 40
/// characters.
pub fn import_name(filename: &str) -> String {
    let stem = match filename.rfind('.') {
        Some(i) => &filename[..i],
        None => filename,
    }
    .trim();
    let stem = if stem.is_empty() { "Custom skin" } else { stem };
    let name: String = stem.chars().take(40).collect();
    let name = name.trim();
    if name.is_empty() {
        "Custom skin".to_string()
    } else {
        name.to_string()
    }
}

fn slot_of<'a>(s: &'a ThemeSlots, key: &str) -> &'a str {
    match key {
        "bg" => &s.bg,
        "panel" => &s.panel,
        "text" => &s.text,
        "muted" => &s.muted,
        "accent" => &s.accent,
        "accent2" => &s.accent2,
        "good" => &s.good,
        "warn" => &s.warn,
        _ => &s.bad,
    }
}

/// The slots the editor's boxes hold, if every one is a complete colour.
pub fn typed_slots(texts: &HashMap<&'static str, String>) -> Option<ThemeSlots> {
    let get = |k: &str| texts.get(k).and_then(|t| normalize_hex(t));
    Some(ThemeSlots {
        bg: get("bg")?,
        panel: get("panel")?,
        text: get("text")?,
        muted: get("muted")?,
        accent: get("accent")?,
        accent2: get("accent2")?,
        good: get("good")?,
        warn: get("warn")?,
        bad: get("bad")?,
    })
}

/// What the editor would save: the name when it changed, and the slots that
/// changed, in the API's patch shape. `Err` names a box that is not a colour.
pub fn editor_patch(
    theme: &Theme,
    name: &str,
    texts: &HashMap<&'static str, String>,
) -> Result<(Option<String>, CustomThemeSlotsPatch), String> {
    let mut patch = CustomThemeSlotsPatch::default();
    for (key, text) in SLOT_ROWS {
        let typed = texts.get(key).map_or("", String::as_str);
        let Some(hex) = normalize_hex(typed) else {
            return Err(format!(
                "{text}: \"{}\" is not a #rgb or #rrggbb colour",
                typed.trim()
            ));
        };
        if hex == slot_of(&theme.slots, key) {
            continue;
        }
        let slot = Some(hex);
        match key {
            "bg" => patch.bg = slot,
            "panel" => patch.panel = slot,
            "text" => patch.text = slot,
            "muted" => patch.muted = slot,
            "accent" => patch.accent = slot,
            "accent2" => patch.accent2 = slot,
            "good" => patch.good = slot,
            "warn" => patch.warn = slot,
            _ => patch.bad = slot,
        }
    }
    let name = name.trim();
    Ok(((name != theme.name).then(|| name.to_string()), patch))
}

/// True when a patch changes no slot.
pub fn patch_is_empty(p: &CustomThemeSlotsPatch) -> bool {
    [
        &p.bg, &p.panel, &p.text, &p.muted, &p.accent, &p.accent2, &p.good, &p.warn, &p.bad,
    ]
    .iter()
    .all(|s| s.is_none())
}

/// True when the editor holds something other than the theme as read.
pub fn editor_dirty(theme: &Theme, name: &str, texts: &HashMap<&'static str, String>) -> bool {
    match editor_patch(theme, name, texts) {
        Err(_) => true,
        Ok((name, patch)) => name.is_some() || !patch_is_empty(&patch),
    }
}

/// What the tab shows.
#[derive(Clone)]
pub struct View {
    themes: Vec<Theme>,
    /// The saved theme setting, verbatim.
    theme: Option<String>,
    mark_skin: Option<String>,
    nav_mark: bool,
    /// Custom skins: id, name.
    skins: Vec<(String, String)>,
}

impl View {
    /// The setting in force: a dangling custom id (deleted behind our back)
    /// reads as `system`.
    pub fn current(&self) -> String {
        let s = parse_setting(self.theme.as_deref());
        if is_custom_id(&s) && !self.themes.iter().any(|t| t.id == s) {
            "system".to_string()
        } else {
            s
        }
    }

    /// The skin in force; an unknown id is the default.
    pub fn skin(&self) -> String {
        match self.mark_skin.as_deref() {
            Some(s)
                if SKINS.iter().any(|(id, _)| *id == s)
                    || self.skins.iter().any(|(id, _)| id == s) =>
            {
                s.to_string()
            }
            _ => config::DEFAULT_MARK_SKIN.to_string(),
        }
    }

    /// The active custom theme, if the setting names one.
    fn active_custom(&self) -> Option<&Theme> {
        let c = self.current();
        self.themes.iter().find(|t| t.id == c && !t.builtin)
    }
}

fn read(store: &mut Store) -> Result<View, String> {
    let themes = naru::core::theme::list(store).map_err(core_err)?;
    let a = naru::core::theme::appearance(store)?;
    let skins = store
        .list_mark_skins()
        .map_err(core_err)?
        .into_iter()
        .map(|s| (s.id, s.name))
        .collect();
    Ok(View {
        themes,
        theme: a.theme,
        mark_skin: a.mark_skin,
        nav_mark: a.nav_mark,
        skins,
    })
}

/// Which part of the tab an operation (and its error) belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Theme,
    Editor,
    Skin,
    Nav,
}

struct Editor {
    id: String,
    name: Entity<InputState>,
    slots: Vec<(&'static str, Entity<InputState>)>,
    _subs: Vec<Subscription>,
}

impl Editor {
    fn texts(&self, cx: &App) -> HashMap<&'static str, String> {
        self.slots
            .iter()
            .map(|(k, i)| (*k, i.read(cx).value().to_string()))
            .collect()
    }
}

/// The Appearance tab's state.
#[derive(Default)]
pub struct Appearance {
    seq: u64,
    loaded: Option<Result<View, String>>,
    editor: Option<Editor>,
    busy: bool,
    error: Option<(Part, String)>,
}

impl Appearance {
    pub fn loaded(&self) -> bool {
        matches!(self.loaded, Some(Ok(_)))
    }
    pub fn view(&self) -> Option<&View> {
        match &self.loaded {
            Some(Ok(v)) => Some(v),
            _ => None,
        }
    }
    pub fn busy(&self) -> bool {
        self.busy
    }
    pub fn error(&self) -> Option<(Part, &str)> {
        self.error.as_ref().map(|(p, e)| (*p, e.as_str()))
    }
    /// The editor's text for slot `key`.
    pub fn slot_text(&self, key: &str, cx: &App) -> Option<String> {
        let (_, i) = self
            .editor
            .as_ref()?
            .slots
            .iter()
            .find(|(k, _)| *k == key)?;
        Some(i.read(cx).value().to_string())
    }
}

impl Main {
    pub(crate) fn load_appearance(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.prefs.appearance.seq += 1;
        let seq = self.prefs.appearance.seq;
        let read = self.config_call(read);
        cx.spawn_in(window, async move |this, cx| {
            let read = read.await;
            this.update_in(cx, |this, window, cx| {
                this.appearance_read(seq, read, window, cx)
            })
            .ok();
        })
        .detach();
    }

    fn appearance_read(
        &mut self,
        seq: u64,
        read: Result<View, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.prefs.appearance.seq != seq {
            return;
        }
        match read {
            Err(e) => match self.prefs.appearance.loaded {
                Some(Ok(_)) => eprintln!("naru-desktop: appearance reload failed: {e}"),
                _ => self.prefs.appearance.loaded = Some(Err(e)),
            },
            Ok(view) => {
                let active = view.active_custom().cloned();
                let a = &mut self.prefs.appearance;
                match active {
                    None => a.editor = None,
                    Some(theme) => {
                        let same = a.editor.as_ref().is_some_and(|e| e.id == theme.id);
                        let clean = a.editor.as_ref().is_some_and(|e| {
                            !editor_dirty(
                                theme_of(&a.loaded, &e.id).unwrap_or(&theme),
                                &e.name.read(cx).value(),
                                &e.texts(cx),
                            )
                        });
                        if !same {
                            a.editor = Some(new_editor(&theme, window, cx));
                        } else if clean && let Some(e) = &a.editor {
                            e.name
                                .update(cx, |i, cx| i.set_value(theme.name.clone(), window, cx));
                            for (k, i) in &e.slots {
                                let v = slot_of(&theme.slots, k).to_string();
                                i.update(cx, |i, cx| i.set_value(v, window, cx));
                            }
                        }
                    }
                }
                self.prefs.appearance.loaded = Some(Ok(view));
            }
        }
        cx.notify();
    }

    /// Runs one write through the store, then reloads the shell (which applies
    /// the new theme) and this tab. One at a time; a failure shows under `part`.
    fn appearance_op(
        &mut self,
        part: Part,
        op: impl FnOnce(&mut Store) -> Result<(), String> + Send + 'static,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let a = &mut self.prefs.appearance;
        if a.busy {
            return;
        }
        a.busy = true;
        a.error = None;
        let write = self.config_call(op);
        cx.spawn_in(window, async move |this, cx| {
            let done = write.await;
            this.update_in(cx, |this, window, cx| {
                this.prefs.appearance.busy = false;
                if let Err(e) = done {
                    this.prefs.appearance.error = Some((part, e));
                }
                // Success or failure, show what the db and file hold: `reload`
                // applies the theme and reloads this tab (the open one).
                this.reload(window, cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Saves `setting` as the theme (`None` is system).
    fn save_appearance_key(
        &mut self,
        part: Part,
        key: &'static str,
        value: Option<String>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.appearance_op(
            part,
            move |store| {
                let updates = HashMap::from([(key.to_string(), value)]);
                naru::core::theme::save_appearance(store, &updates).map_err(super::save_error)
            },
            window,
            cx,
        );
    }

    fn pick_theme(&mut self, setting: String, window: &Window, cx: &mut Context<Self>) {
        let value = (setting != "system").then_some(setting);
        self.save_appearance_key(Part::Theme, config::THEME, value, window, cx);
    }

    fn copy_theme(&mut self, id: String, window: &Window, cx: &mut Context<Self>) {
        self.appearance_op(
            Part::Theme,
            move |store| {
                let copy = naru::core::theme::create_from(store, &id, None).map_err(core_err)?;
                let updates = HashMap::from([(config::THEME.to_string(), Some(copy.id))]);
                naru::core::theme::save_appearance(store, &updates).map_err(super::save_error)
            },
            window,
            cx,
        );
    }

    fn delete_theme(&mut self, id: String, window: &Window, cx: &mut Context<Self>) {
        self.appearance_op(
            Part::Editor,
            move |store| {
                naru::core::theme::delete(store, &id)
                    .map(drop)
                    .map_err(core_err)
            },
            window,
            cx,
        );
    }

    fn save_theme_editor(&mut self, window: &Window, cx: &mut Context<Self>) {
        let a = &self.prefs.appearance;
        let Some(editor) = &a.editor else {
            return;
        };
        let Some(theme) = theme_of(&a.loaded, &editor.id) else {
            return;
        };
        let name = editor.name.read(cx).value().to_string();
        match editor_patch(theme, &name, &editor.texts(cx)) {
            Err(e) => self.prefs.appearance.error = Some((Part::Editor, e)),
            Ok((new_name, patch)) => {
                if new_name.is_none() && patch_is_empty(&patch) {
                    return;
                }
                let id = theme.id.clone();
                self.appearance_op(
                    Part::Editor,
                    move |store| {
                        naru::core::theme::update(store, &id, new_name.as_deref(), &patch)
                            .map(drop)
                            .map_err(core_err)
                    },
                    window,
                    cx,
                );
            }
        }
        cx.notify();
    }

    fn pick_skin(&mut self, id: String, window: &Window, cx: &mut Context<Self>) {
        self.save_appearance_key(Part::Skin, config::MARK_SKIN, Some(id), window, cx);
    }

    fn delete_skin(&mut self, id: String, window: &Window, cx: &mut Context<Self>) {
        self.appearance_op(
            Part::Skin,
            move |store| {
                naru::core::theme::delete_mark_skin(store, &id)
                    .map(drop)
                    .map_err(core_err)
            },
            window,
            cx,
        );
    }

    /// On is the default, so turning it on removes the key.
    fn set_nav_mark(&mut self, on: bool, window: &Window, cx: &mut Context<Self>) {
        let value = (!on).then(|| "off".to_string());
        self.save_appearance_key(Part::Nav, config::NAV_MARK, value, window, cx);
    }

    /// Imports a skin from an HTML file the person picks (the native file
    /// dialog): `Store::create_mark_skin(name, body)`.
    fn import_skin(&mut self, window: &Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Import skin".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let name = import_name(
                &path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
            );
            let body =
                std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()));
            this.update_in(cx, |this, window, cx| match body {
                Err(e) => {
                    this.prefs.appearance.error = Some((Part::Skin, e));
                    cx.notify();
                }
                Ok(body) => this.appearance_op(
                    Part::Skin,
                    move |store| {
                        store
                            .create_mark_skin(&name, &body)
                            .map(drop)
                            .map_err(core_err)
                    },
                    window,
                    cx,
                ),
            })
            .ok();
        })
        .detach();
    }
}

fn theme_of<'a>(loaded: &'a Option<Result<View, String>>, id: &str) -> Option<&'a Theme> {
    match loaded {
        Some(Ok(v)) => v.themes.iter().find(|t| t.id == id),
        _ => None,
    }
}

fn new_editor(theme: &Theme, window: &mut Window, cx: &mut Context<Main>) -> Editor {
    let name = cx.new(|cx| InputState::new(window, cx).default_value(theme.name.clone()));
    let mut subs = vec![cx.subscribe(&name, |_, _, _: &InputEvent, cx| cx.notify())];
    let slots = SLOT_ROWS
        .iter()
        .map(|(key, _)| {
            let i = cx.new(|cx| {
                InputState::new(window, cx).default_value(slot_of(&theme.slots, key).to_string())
            });
            subs.push(cx.subscribe(&i, |_, _, _: &InputEvent, cx| cx.notify()));
            (*key, i)
        })
        .collect();
    Editor {
        id: theme.id.clone(),
        name,
        slots,
        _subs: subs,
    }
}

pub fn render(main: &WeakEntity<Main>, prefs: &super::Prefs, cx: &App) -> AnyElement {
    let a = &prefs.appearance;
    let theme = cx.theme();
    let view = match &a.loaded {
        Some(Ok(v)) => v,
        other => {
            let error = match other {
                Some(Err(e)) => Some(e.as_str()),
                _ => None,
            };
            return div()
                .flex()
                .flex_col()
                .gap_2()
                .child(heading("Theme"))
                .child(super::unloaded("prefs-appearance", error, cx))
                .into_any_element();
        }
    };
    let busy = a.busy;
    let current = view.current();
    let error_in = |p: Part| {
        a.error()
            .filter(|(at, _)| *at == p)
            .map(|(_, e)| e.to_string())
    };
    let swatch = |colors: Vec<String>| {
        div()
            .flex()
            .w(px(56.))
            .h(px(14.))
            .rounded(theme.radius)
            .overflow_hidden()
            .children(colors.into_iter().map(|c| {
                let fill = try_parse_color(&c).unwrap_or(theme.muted);
                div().flex_1().bg(fill)
            }))
    };
    let system = {
        let main = main.clone();
        let on = current == "system";
        let dark = view
            .themes
            .iter()
            .find(|t| t.id == "dark")
            .map(|t| t.slots.bg.clone());
        let light = view
            .themes
            .iter()
            .find(|t| t.id == "light")
            .map(|t| t.slots.bg.clone());
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                button("prefs-theme-system".to_string(), "System", on, !busy, cx).on_click(
                    move |_, window, cx| {
                        main.update(cx, |m, cx| m.pick_theme("system".to_string(), window, cx))
                            .ok();
                    },
                ),
            )
            .child(swatch(dark.into_iter().chain(light).collect()))
    };
    let options = view.themes.iter().map(|t| {
        let (pick, copy) = (main.clone(), main.clone());
        let (a, b) = (t.id.clone(), t.id.clone());
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                button(
                    format!("prefs-theme-{}", t.id),
                    &t.name,
                    t.id == current,
                    !busy,
                    cx,
                )
                .on_click(move |_, window, cx| {
                    let a = a.clone();
                    pick.update(cx, |m, cx| m.pick_theme(a, window, cx)).ok();
                }),
            )
            .child(swatch(theme_swatch(t).to_vec()))
            .child(
                button(
                    format!("prefs-theme-{}-copy", t.id),
                    "Duplicate",
                    false,
                    !busy,
                    cx,
                )
                .on_click(move |_, window, cx| {
                    let b = b.clone();
                    copy.update(cx, |m, cx| m.copy_theme(b, window, cx)).ok();
                }),
            )
    });
    let builtin_active = view.themes.iter().any(|t| t.id == current && t.builtin);

    // The editor of the active custom theme.
    let editor = match (&a.editor, view.active_custom()) {
        (Some(e), Some(active)) if e.id == active.id => {
            let texts = e.texts(cx);
            let name = e.name.read(cx).value().to_string();
            let dirty = editor_dirty(active, &name, &texts);
            // Contrast of what is typed, when it is all colours.
            let warnings = match typed_slots(&texts) {
                Some(slots) => naru::core::theme::preview(&slots)
                    .map(|p| p.warnings)
                    .unwrap_or_default(),
                None => active.warnings.clone(),
            };
            let (save, delete) = (main.clone(), main.clone());
            let id = active.id.clone();
            Some(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .p_2()
                    .border_1()
                    .border_color(theme.border)
                    .rounded(theme.radius)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(div().w(px(240.)).child(line_input(
                                "prefs-theme-name",
                                "Theme name",
                                &e.name,
                            )))
                            .child(
                                button(
                                    "prefs-theme-delete".to_string(),
                                    "Delete",
                                    false,
                                    !busy,
                                    cx,
                                )
                                .on_click(move |_, window, cx| {
                                    let id = id.clone();
                                    delete
                                        .update(cx, |m, cx| m.delete_theme(id, window, cx))
                                        .ok();
                                }),
                            ),
                    )
                    .children(
                        SLOT_ROWS
                            .iter()
                            .zip(&e.slots)
                            .map(|((key, text), (_, input))| {
                                let ok = normalize_hex(texts.get(key).map_or("", String::as_str))
                                    .is_some();
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(div().w(px(120.)).child(*text))
                                    .child(div().w(px(110.)).child(line_input(
                                        &format!("prefs-theme-slot-{key}"),
                                        &format!("{text} hex"),
                                        input,
                                    )))
                                    .when(!ok, |d| {
                                        d.child(error_label(
                                            &format!("prefs-theme-slot-{key}-error"),
                                            "not a #rgb or #rrggbb colour".to_string(),
                                            cx,
                                        ))
                                    })
                            }),
                    )
                    .children(warnings.iter().enumerate().map(|(i, w)| {
                        label(&format!("prefs-theme-warning-{i}"), warning_text(w))
                            .text_color(theme.warning)
                    }))
                    .child(
                        button(
                            "prefs-theme-save".to_string(),
                            "save theme",
                            false,
                            dirty && !busy,
                            cx,
                        )
                        .on_click(move |_, window, cx| {
                            save.update(cx, |m, cx| m.save_theme_editor(window, cx))
                                .ok();
                        }),
                    )
                    .when_some(error_in(Part::Editor), |d, e| {
                        d.child(error_label("prefs-theme-editor-error", e, cx))
                    }),
            )
        }
        _ => None,
    };

    // The mark.
    let skin = view.skin();
    let builtin_skins = SKINS.iter().map(|(id, name)| {
        let main = main.clone();
        let sid = id.to_string();
        button(format!("prefs-skin-{id}"), name, *id == skin, !busy, cx).on_click(
            move |_, window, cx| {
                let sid = sid.clone();
                main.update(cx, |m, cx| m.pick_skin(sid, window, cx)).ok();
            },
        )
    });
    let custom_skins = view.skins.iter().map(|(id, name)| {
        let (pick, del) = (main.clone(), main.clone());
        let (a, b) = (id.clone(), id.clone());
        div()
            .flex()
            .items_center()
            .gap_1()
            .child(
                button(format!("prefs-skin-{id}"), name, *id == skin, !busy, cx).on_click(
                    move |_, window, cx| {
                        let a = a.clone();
                        pick.update(cx, |m, cx| m.pick_skin(a, window, cx)).ok();
                    },
                ),
            )
            .child(
                button(
                    format!("prefs-skin-{id}-delete"),
                    "Delete",
                    false,
                    !busy,
                    cx,
                )
                .on_click(move |_, window, cx| {
                    let b = b.clone();
                    del.update(cx, |m, cx| m.delete_skin(b, window, cx)).ok();
                }),
            )
    });
    let (nav, import) = (main.clone(), main.clone());
    let nav_on = view.nav_mark;
    div()
        .flex()
        .flex_col()
        .gap_2()
        .child(heading("Theme"))
        .child(muted(
            "Applies immediately and is remembered in the config file. System follows the \
             operating system's light or dark setting.",
            cx,
        ))
        .child(system)
        .children(options)
        .when_some(error_in(Part::Theme), |d, e| {
            d.child(error_label("prefs-theme-error", e, cx))
        })
        .when(builtin_active, |d| {
            d.child(muted("Built-in — duplicate to edit.", cx))
        })
        .children(editor)
        .child(heading("Mark"))
        .child(muted(
            "The live mark in the nav and conversation panel. Applies immediately. (The \
             previews are not drawn here.)",
            cx,
        ))
        .child(
            switch(
                "prefs-nav-mark",
                "Show the mark at the top of the nav",
                nav_on,
                cx,
            )
            .on_click(move |_, window, cx| {
                nav.update(cx, |m, cx| m.set_nav_mark(!nav_on, window, cx))
                    .ok();
            }),
        )
        .when_some(error_in(Part::Nav), |d, e| {
            d.child(error_label("prefs-nav-mark-error", e, cx))
        })
        .child(div().flex().flex_wrap().gap_1().children(builtin_skins))
        .child(div().flex().flex_wrap().gap_2().children(custom_skins))
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    button(
                        "prefs-skin-import".to_string(),
                        "Import skin…",
                        false,
                        !busy,
                        cx,
                    )
                    .on_click(move |_, window, cx| {
                        import.update(cx, |m, cx| m.import_skin(window, cx)).ok();
                    }),
                )
                .child(muted(
                    "A single self-contained HTML file, up to 64 KiB.",
                    cx,
                )),
        )
        .when_some(error_in(Part::Skin), |d, e| {
            d.child(error_label("prefs-skin-error", e, cx))
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn theme(id: &str, name: &str) -> Theme {
        let mut t = Theme::builtin("dark").unwrap();
        t.id = id.to_string();
        t.name = name.to_string();
        t.builtin = false;
        t
    }

    fn texts_of(t: &Theme) -> HashMap<&'static str, String> {
        SLOT_ROWS
            .iter()
            .map(|(k, _)| (*k, slot_of(&t.slots, k).to_string()))
            .collect()
    }

    #[test]
    fn a_setting_is_system_unless_it_names_a_theme() {
        assert_eq!(parse_setting(None), "system");
        assert_eq!(parse_setting(Some("dark")), "dark");
        assert_eq!(parse_setting(Some("crimson")), "crimson");
        assert_eq!(parse_setting(Some("red")), "crimson");
        assert_eq!(parse_setting(Some("custom-12")), "custom-12");
        assert_eq!(parse_setting(Some("custom-")), "system");
        assert_eq!(parse_setting(Some("custom-x")), "system");
        assert_eq!(parse_setting(Some("neon")), "system");
        assert!(is_custom_id("custom-3"));
        assert!(!is_custom_id("custom-3a"));
    }

    #[test]
    fn a_typed_colour_is_the_servers_lowercase_hex_or_nothing() {
        assert_eq!(normalize_hex("#ABCDEF").as_deref(), Some("#abcdef"));
        assert_eq!(normalize_hex(" abc ").as_deref(), Some("#aabbcc"));
        assert_eq!(normalize_hex("#0F0").as_deref(), Some("#00ff00"));
        assert_eq!(normalize_hex("#abcd"), None);
        assert_eq!(normalize_hex("#abcdeg"), None);
        assert_eq!(normalize_hex(""), None);
        assert_eq!(normalize_hex("#"), None);
        assert_eq!(normalize_hex("##abc"), None);
    }

    #[test]
    fn a_contrast_warning_reads_as_a_sentence() {
        let w = ContrastWarning {
            pair: "text/panel".to_string(),
            ratio: 3.94,
            min: 4.5,
        };
        assert_eq!(warning_text(&w), "Text on panel 3.9:1 — below 4.5:1");
        let w = ContrastWarning {
            pair: "muted/bg".to_string(),
            ratio: 2.0,
            min: 3.0,
        };
        assert_eq!(
            warning_text(&w),
            "Muted text on background 2.0:1 — below 3:1"
        );
    }

    #[test]
    fn a_picker_row_draws_four_colours() {
        let t = Theme::builtin("dark").unwrap();
        assert_eq!(
            theme_swatch(&t),
            [
                t.slots.bg.clone(),
                t.slots.panel.clone(),
                t.slots.text.clone(),
                t.slots.accent.clone()
            ]
        );
    }

    #[test]
    fn an_imported_skin_is_named_after_its_file() {
        assert_eq!(import_name("My Skin.html"), "My Skin");
        assert_eq!(import_name("noext"), "noext");
        assert_eq!(import_name(".html"), "Custom skin");
        assert_eq!(import_name(""), "Custom skin");
        assert_eq!(import_name("a.b.html"), "a.b");
        assert_eq!(
            import_name(&format!("{}.html", "x".repeat(60)))
                .chars()
                .count(),
            40
        );
    }

    #[test]
    fn the_editor_sends_only_what_changed() {
        let t = theme("custom-1", "Mine");
        let mut texts = texts_of(&t);
        assert!(!editor_dirty(&t, "Mine", &texts));
        assert!(!editor_dirty(&t, "  Mine ", &texts));
        // A re-spelling of a colour is no change.
        texts.insert("bg", t.slots.bg.to_uppercase());
        assert!(!editor_dirty(&t, "Mine", &texts));
        texts.insert("accent", "#FF0000".to_string());
        let (name, patch) = editor_patch(&t, "Renamed", &texts).unwrap();
        assert_eq!(name.as_deref(), Some("Renamed"));
        assert_eq!(patch.accent.as_deref(), Some("#ff0000"));
        assert!(patch.bg.is_none() && patch.panel.is_none());
        assert!(editor_dirty(&t, "Mine", &texts));
        // A box that is not a colour names itself and blocks the save.
        texts.insert("good", "green".to_string());
        assert_eq!(
            editor_patch(&t, "Mine", &texts).unwrap_err(),
            "Good: \"green\" is not a #rgb or #rrggbb colour"
        );
        assert!(editor_dirty(&t, "Mine", &texts));
        assert!(typed_slots(&texts).is_none());
        assert!(typed_slots(&texts_of(&t)).is_some());
    }

    #[test]
    fn a_deleted_custom_theme_reads_as_system() {
        let mut view = View {
            themes: vec![theme("custom-1", "Mine")],
            theme: Some("custom-2".to_string()),
            mark_skin: Some("custom-9".to_string()),
            nav_mark: true,
            skins: vec![("custom-3".to_string(), "S".to_string())],
        };
        assert_eq!(view.current(), "system");
        assert_eq!(view.skin(), "waveform");
        view.theme = Some("custom-1".to_string());
        view.mark_skin = Some("custom-3".to_string());
        assert_eq!(view.current(), "custom-1");
        assert_eq!(view.skin(), "custom-3");
        assert_eq!(view.active_custom().map(|t| t.name.as_str()), Some("Mine"));
        view.mark_skin = Some("face".to_string());
        assert_eq!(view.skin(), "face");
    }
}
