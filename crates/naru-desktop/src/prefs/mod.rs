//! The global Settings screen (task 2910): `settings` and `settings/<tab>`,
//! the port of `frontend/src/pages/SettingsView.tsx`. Not `settings.rs`, which
//! is the project's Settings tab (task 2909).
//!
//! One module per tab, each holding its own state, its pure draft rules (a
//! port of the web's `*Draft.ts`, unit tested), its loads and writes and its
//! drawing; this file is the shell: the tab row, the shared widgets and the
//! rules every tab follows. A new tab is a new module, a field on [`Prefs`], a
//! line in [`load`](Main::load_prefs) and one in [`render`].
//!
//! - **Config** (hooks, watchers, keyboard, pricing) is a file, not the db:
//!   `core::config`. Every read and write runs on the data thread
//!   ([`Main::config_call`]), which serializes them (the config layer is one
//!   read-modify-write over the whole document, so two sections saving at once
//!   must not interleave) and runs off the main thread. A `Changes` does not
//!   fire for the file, so a section reloads when its tab is opened and after
//!   each save of its own. A debug build refuses a config file that is a real
//!   data location ([`crate::guard::check_config`]).
//! - **Drafts live here**, in the inputs' own entities, not per render, so
//!   they survive a switch of tab (the web keeps every section mounted for the
//!   same reason). A reload re-seeds a section only when it is not dirty, so
//!   an outside edit never overwrites typing; a save re-seeds from what landed.
//! - **One write at a time** per section; its outcome shows under it.

pub mod appearance;
pub mod form;
pub mod hooks;
pub mod keyboard;
pub mod mark;
pub mod memory;
pub mod people;
pub mod pricing;
pub mod system;
pub mod voice;
pub mod voice_audio;
pub mod voice_tools;
pub mod wake;

use crate::board::describe;
use crate::panels::tagged;
use crate::theme;
use crate::{Main, route};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Context, Div, Entity, Hsla, InteractiveElement, IntoElement, ParentElement,
    Pixels, Role, StatefulInteractiveElement, Styled, StyledText, TextRun, WeakEntity, Window, div,
    font, px,
};
use gpui_component::ActiveTheme;
use gpui_component::input::{Input, InputState, Textarea, TextareaState};
use naru::core::Store;
use naru::core::config::SaveError;

/// What a section's last save did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Save {
    #[default]
    Idle,
    Saving,
    Saved,
    /// `<code>: <message>`.
    Failed(String),
}

/// Why a section is being (re)loaded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// The tab (or the app, on this tab) was just opened.
    Open,
    /// Another process committed to the db.
    Changes,
}

/// What `Main` holds for the Settings screen: one state per tab.
pub struct Prefs {
    pub(crate) hooks: hooks::Hooks,
    pub(crate) watchers: hooks::Watchers,
    pub(crate) keyboard: keyboard::Keyboard,
    pub(crate) appearance: appearance::Appearance,
    /// The Voice tab's config forms, indexed by [`form::Which`].
    pub(crate) forms: [form::Form; 4],
    /// Bumped by each voices-for-a-drafted-model read, so an older answer is dropped.
    pub(crate) voices_seq: u64,
    pub(crate) audio_test: voice::AudioTest,
    /// The Speech section's voice test, cloning, export, import and design (task 2963).
    pub(crate) tools: voice_tools::Tools,
    pub(crate) wake: wake::Wake,
    pub(crate) people: people::People,
    pub(crate) memory: memory::Memory,
    pub(crate) pricing: pricing::Pricing,
    pub(crate) system: system::System,
}

impl Default for Prefs {
    fn default() -> Prefs {
        Prefs {
            hooks: Default::default(),
            watchers: Default::default(),
            keyboard: Default::default(),
            appearance: Default::default(),
            forms: [
                form::Form::new(&voice::LIVE),
                form::Form::new(&voice::SPEECH),
                form::Form::new(&voice::AUDIO),
                form::Form::new(&voice::LISTEN),
            ],
            voices_seq: 0,
            audio_test: Default::default(),
            tools: Default::default(),
            wake: Default::default(),
            people: Default::default(),
            memory: Default::default(),
            pricing: Default::default(),
            system: Default::default(),
        }
    }
}

impl Prefs {
    pub fn hooks(&self) -> &hooks::Hooks {
        &self.hooks
    }
    pub fn watchers(&self) -> &hooks::Watchers {
        &self.watchers
    }
    pub fn keyboard(&self) -> &keyboard::Keyboard {
        &self.keyboard
    }
    pub fn memory(&self) -> &memory::Memory {
        &self.memory
    }
    pub fn pricing(&self) -> &pricing::Pricing {
        &self.pricing
    }
    pub fn appearance(&self) -> &appearance::Appearance {
        &self.appearance
    }
    /// One of the Voice tab's config sections.
    pub fn form(&self, which: form::Which) -> &form::Form {
        &self.forms[which as usize]
    }
    pub fn audio_test(&self) -> &voice::AudioTest {
        &self.audio_test
    }
    pub fn wake(&self) -> &wake::Wake {
        &self.wake
    }
    pub fn people(&self) -> &people::People {
        &self.people
    }
    pub fn system(&self) -> &system::System {
        &self.system
    }
}

/// `<code>: <message>` for a core error, as `board::describe` words it.
pub(crate) fn core_err(e: naru::core::Error) -> String {
    describe(&crate::data::Error::Store(e))
}

static WRITE: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Runs `f` holding the config write lock. The config layer is one
/// read-modify-write over the whole file, so two sections saving at once (one
/// on the data thread, one on the background executor) must not interleave.
pub(crate) fn locked<T>(f: impl FnOnce() -> T) -> T {
    let _held = WRITE.lock().unwrap_or_else(|e| e.into_inner());
    f()
}

/// `<code>: <message>`, as the API answers a refused config write.
pub fn save_error(e: SaveError) -> String {
    match e {
        SaveError::Validation(m) => format!("validation: {m}"),
        SaveError::Unavailable(m) => format!("unavailable: {m}"),
    }
}

impl Main {
    /// The Settings screen's state.
    pub fn prefs(&self) -> &Prefs {
        &self.prefs
    }

    /// The open Settings tab, `None` on any other screen.
    pub fn prefs_tab(&self) -> Option<&'static str> {
        route::settings_tab(&self.screen())
    }

    /// Runs `f` on the data thread behind the config guard, awaiting its
    /// answer; a dead data thread is an error string too. See the module doc.
    pub(crate) fn config_call<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut Store) -> Result<T, String> + Send + 'static,
    ) -> impl Future<Output = Result<T, String>> + Send + 'static {
        let call = self
            .data
            .call(move |store| Ok(crate::guard::check_config().and_then(|()| locked(|| f(store)))));
        async move {
            match call.await {
                Ok(answer) => answer,
                Err(e) => Err(describe(&e)),
            }
        }
    }

    /// The Settings tab changed (or the screen was left): ends what only
    /// lives on a tab that is no longer open, a chord recording and the Voice
    /// tab's recorder and playbacks.
    pub(crate) fn leave_prefs_tab(&mut self, cx: &mut Context<Self>) {
        let tab = self.prefs_tab();
        if tab != Some("keyboard") && self.prefs.keyboard.recording().is_some() {
            self.prefs.keyboard.end_recording();
            cx.notify();
        }
        if tab != Some("voice") {
            self.stop_people_audio(cx);
            self.stop_tools_audio(cx);
        }
    }

    /// Loads what the open tab shows. Config sections reload when the tab
    /// opens; the db-backed ones also on every `Changes`.
    pub(crate) fn load_prefs(&mut self, source: Source, window: &Window, cx: &mut Context<Self>) {
        let Some(tab) = self.prefs_tab() else {
            return;
        };
        match (tab, source) {
            ("hooks", Source::Open) => {
                self.load_hooks(window, cx);
                self.load_watchers(window, cx);
            }
            ("keyboard", Source::Open) => self.load_keyboard(window, cx),
            ("appearance", _) => self.load_appearance(window, cx),
            ("voice", Source::Open) => self.load_voice(window, cx),
            ("memory", _) => self.load_memory(window, cx),
            ("pricing", Source::Open) => self.load_pricing(window, cx),
            ("system", Source::Open) => self.load_system(window, cx),
            _ => {}
        }
    }
}

// --- shared widgets ---------------------------------------------------------

/// A small tagged button; `on` marks it with a border and the ` (selected)`
/// label suffix, `enabled` false dims it (the handler must refuse too).
pub(crate) fn button(
    id: String,
    label: &str,
    on: bool,
    enabled: bool,
    cx: &App,
) -> gpui::Stateful<Div> {
    let aria = if on {
        format!("{label} (selected)")
    } else {
        label.to_string()
    };
    theme::button(tagged(id, aria), on, enabled, cx)
        .flex_none()
        .child(label.to_string())
}

/// A switch: a box that is filled when on, found by `id`; its accessibility
/// label ends `: on` or `: off`. The caller adds the click.
pub(crate) fn switch(id: &str, text: &str, on: bool, cx: &App) -> gpui::Stateful<Div> {
    let theme = cx.theme();
    tagged(
        id.to_string(),
        format!("{text}: {}", if on { "on" } else { "off" }),
    )
    .role(Role::Switch)
    .flex()
    .items_center()
    .gap_2()
    .child(
        div()
            .w(px(16.))
            .h(px(16.))
            .flex_none()
            .rounded(theme.radius)
            .border_1()
            .border_color(theme.border)
            .when(on, |d| d.bg(theme.primary)),
    )
    .child(text.to_string())
}

/// A plain label an accessibility client can read.
pub(crate) fn label(id: &str, text: String) -> gpui::Stateful<Div> {
    tagged(id.to_string(), text.clone())
        .role(Role::Label)
        .child(text)
}

/// `.8rem`, the web's hint and blurb size (`.settings-hint`, `.settings-command-blurb`).
pub(crate) const TEXT_HINT: Pixels = px(12.8);
/// `.72rem`, the placeholder list (`.settings-placeholders`).
pub(crate) const TEXT_FINE: Pixels = px(11.52);

/// The text of `text` with its `` `code` `` spans' backticks removed, and the
/// byte ranges (in the stripped text) the spans cover. An unpaired backtick
/// stays as written.
pub(crate) fn split_code(text: &str) -> (String, Vec<std::ops::Range<usize>>) {
    let mut out = String::with_capacity(text.len());
    let mut spans = Vec::new();
    let mut rest = text;
    while let Some(open) = rest.find('`') {
        let Some(len) = rest[open + 1..].find('`') else {
            break;
        };
        out.push_str(&rest[..open]);
        let start = out.len();
        out.push_str(&rest[open + 1..open + 1 + len]);
        spans.push(start..out.len());
        rest = &rest[open + len + 2..];
    }
    out.push_str(rest);
    (out, spans)
}

/// `text` with its `` `code` `` spans drawn as the web's `code` chips: the mono
/// font on `--panel-raised`, in `color`. A text run carries neither the 6px
/// radius nor the `1px 5px` padding, nor the `.9em` size, so the chip is a
/// square-cornered, unpadded fill at the line's size.
pub(crate) fn code_text(text: &str, color: Hsla, cx: &App) -> StyledText {
    let (plain, spans) = split_code(text);
    if spans.is_empty() {
        return StyledText::new(plain);
    }
    let p = theme::palette(cx);
    let sans = cx.theme().font_family.clone();
    let run = |len: usize, mono: bool| TextRun {
        len,
        font: font(if mono {
            theme::tokens::FONT_MONO.into()
        } else {
            sans.clone()
        }),
        color,
        background_color: mono.then_some(p.panel_raised),
        underline: None,
        strikethrough: None,
    };
    let (mut runs, mut at) = (Vec::new(), 0);
    for span in spans {
        if span.start > at {
            runs.push(run(span.start - at, false));
        }
        runs.push(run(span.len(), true));
        at = span.end;
    }
    if at < plain.len() {
        runs.push(run(plain.len() - at, false));
    }
    StyledText::new(plain).with_runs(runs)
}

/// Muted copy at the hint size (`.8rem`); `` `code` `` spans become chips.
pub(crate) fn muted(text: impl Into<gpui::SharedString>, cx: &App) -> Div {
    let color = cx.theme().muted_foreground;
    let text: gpui::SharedString = text.into();
    div()
        .text_color(color)
        .text_size(TEXT_HINT)
        .child(code_text(&text, color, cx))
}

pub(crate) fn error_label(id: &str, text: String, cx: &App) -> gpui::Stateful<Div> {
    label(id, text).text_color(cx.theme().danger)
}

pub(crate) fn heading(text: &str) -> Div {
    theme::h2_scale(div()).child(text.to_string())
}

/// A section's `h2`: [`heading`] in `--text-h`, as the web's `h1, h2`.
pub(crate) fn heading_h(text: &str, cx: &App) -> Div {
    heading(text).text_color(theme::palette(cx).text_h)
}

/// A multi-line input, found by `id` in the accessibility tree and by the
/// headless tests.
pub(crate) fn textarea(id: &str, aria: &str, state: &Entity<TextareaState>) -> Div {
    let selector = id.to_string();
    div().debug_selector(move || selector).child(
        Textarea::new(state)
            .accessibility_id(id.to_string())
            .aria_label(aria.to_string()),
    )
}

/// [`textarea`] for a script (`.settings-command-input`): `--font-mono` at
/// .8rem on `--surface-field`; the `--ring` edge and the focus ring are the
/// theme's `input` and `ring` colours.
pub(crate) fn script_textarea(
    id: &str,
    aria: &str,
    state: &Entity<TextareaState>,
    cx: &App,
) -> Div {
    let selector = id.to_string();
    div().debug_selector(move || selector).child(
        Textarea::new(state)
            .accessibility_id(id.to_string())
            .aria_label(aria.to_string())
            .bg(theme::palette(cx).surface_field)
            .font_family(theme::tokens::FONT_MONO)
            .text_size(TEXT_HINT),
    )
}

/// A one-line input, as [`textarea`].
pub(crate) fn line_input(id: &str, aria: &str, state: &Entity<InputState>) -> Div {
    let selector = id.to_string();
    div().debug_selector(move || selector).child(
        Input::new(state)
            .accessibility_id(id.to_string())
            .aria_label(aria.to_string()),
    )
}

/// The save button of a section and its state: `<base>-save`, then
/// `<base>-state` (`saving…`, `unsaved changes` or `saved`) and, after a
/// refused save, `<base>-error`. `enabled` is "dirty and savable".
pub(crate) fn save_row(
    base: &str,
    text: &str,
    enabled: bool,
    dirty: bool,
    status: &Save,
    cx: &App,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> Div {
    let saving = *status == Save::Saving;
    let state = if saving {
        Some("saving…")
    } else if dirty {
        Some("unsaved changes")
    } else if *status == Save::Saved {
        Some("saved")
    } else {
        None
    };
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    button(format!("{base}-save"), text, false, enabled && !saving, cx)
                        .on_click(move |_, window, cx| on_click(window, cx)),
                )
                .when_some(state, |d, s| {
                    d.child(label(&format!("{base}-state"), s.to_string()).text_color(
                        if s == "saved" {
                            cx.theme().success
                        } else {
                            cx.theme().muted_foreground
                        },
                    ))
                }),
        )
        .when_some(
            match status {
                Save::Failed(e) => Some(e.clone()),
                _ => None,
            },
            |d, e| d.child(error_label(&format!("{base}-error"), e, cx)),
        )
}

/// A section that has not loaded: its load error, or the loading note.
pub(crate) fn unloaded(base: &str, error: Option<&str>, cx: &App) -> AnyElement {
    match error {
        None => muted("Loading…", cx).into_any_element(),
        Some(e) => div()
            .flex()
            .flex_col()
            .gap_1()
            .child(error_label(
                &format!("{base}-load-error"),
                e.to_string(),
                cx,
            ))
            .child(muted(
                "Fix the config file by hand: editing it from here would overwrite what is in it.",
                cx,
            ))
            .into_any_element(),
    }
}

/// The Settings screen, or `None` on any other.
pub fn render(main: &WeakEntity<Main>, state: &Main, cx: &App) -> Option<AnyElement> {
    let tab = route::settings_tab(&state.screen())?;
    let prefs = &state.prefs;
    let tabs = route::SETTINGS_TABS.iter().map(|&(t, text)| {
        let main = main.clone();
        crate::cc::tab(format!("settings-tab-{t}"), text, t == tab, cx).on_click(
            move |_, window, cx| {
                let to = route::settings_tab_route(t);
                main.update(cx, |m, cx| m.open(to, window, cx)).ok();
            },
        )
    });
    let body = match tab {
        "hooks" => hooks::render(main, prefs, cx),
        "keyboard" => keyboard::render(main, prefs, cx),
        "appearance" => appearance::render(main, prefs, cx),
        "voice" => voice::render(main, prefs, cx),
        "memory" => memory::render(main, prefs, cx),
        "pricing" => pricing::render(main, prefs, cx),
        _ => system::render(main, prefs, cx),
    };
    // `.settings-page`: 60rem wide with 1rem of padding, a form's reading width.
    let path = naru::core::config::config_file().display().to_string();
    let stored = tagged("prefs-config-path".to_string(), format!("Stored in {path}"))
        .role(Role::Label)
        .text_size(TEXT_HINT)
        .text_color(theme::palette(cx).muted)
        .child(code_text(
            &format!("Stored in `{path}`"),
            theme::palette(cx).muted,
            cx,
        ));
    Some(
        tagged("prefs".to_string(), "Settings")
            .role(Role::Group)
            .flex_1()
            .min_h(px(0.))
            .w_full()
            .max_w(px(960.))
            .p(theme::tokens::SPACE_1)
            .flex()
            .flex_col()
            .gap_2()
            .child(stored)
            .child(div().flex().flex_wrap().gap_1().children(tabs))
            .child(
                div()
                    .id("prefs-scroll")
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(body),
            )
            .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::split_code;

    #[test]
    fn code_spans_lose_their_backticks_and_keep_their_ranges() {
        let (text, spans) = split_code("run `bash -c` in `/tmp` now");
        assert_eq!(text, "run bash -c in /tmp now");
        let at: Vec<&str> = spans.iter().map(|r| &text[r.clone()]).collect();
        assert_eq!(at, ["bash -c", "/tmp"]);
    }

    #[test]
    fn an_unpaired_backtick_stays_and_plain_text_has_no_spans() {
        assert_eq!(split_code("a ` b"), ("a ` b".to_string(), vec![]));
        assert_eq!(split_code("plain"), ("plain".to_string(), vec![]));
        let (text, spans) = split_code("`a` `b");
        assert_eq!((text.as_str(), spans.len()), ("a `b", 1));
    }
}
