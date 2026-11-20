//! The Settings screen's Hooks tab: the agent-spawn command templates and, on
//! the same tab, the Watchers section (the web's `SettingsView` Hooks form,
//! `PromptPlaceholderList`, `CommandRow` and `WatchersSection`).
//!
//! The pure parts are a port of `frontend/src/settingsDraft.ts` and
//! `watchersDraft.ts`: a blank box and a null value are the same state ("the
//! built-in default"), the scope rule on placeholders, and the subset a save
//! sends.
//!
//! Core calls: `config::settings()` reads the templates;
//! `config::save_commands(&changes, &library::prompts(store))` writes them,
//! exactly as `api.rs::update_config` does (a `{prompt:<name>}` placeholder is
//! checked against the library, so the write runs on the data thread, where
//! the store is). `config::watchers()` reads the watchers and
//! `config::save_watchers` writes them with the key `update_config_watchers`
//! builds for `queue_concurrency` (`config::TODO_CONCURRENCY`).
//!
//! Only `queue_concurrency` is a Watchers box: the retro, stall and model
//! router keys have no page on the web either (`ts(skip)` on `ConfigWatchers`).

use super::{
    Save, TEXT_FINE, button, error_label, heading_h, label, line_input, muted, save_error,
    save_row, script_textarea, unloaded,
};
use crate::Main;
use crate::panels::tagged;
use crate::theme;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, IntoElement, ParentElement, Role,
    StatefulInteractiveElement, Styled, Subscription, WeakEntity, Window, div,
};
use gpui_component::ActiveTheme;
use gpui_component::input::{InputEvent, InputState, TextareaState};
use naru::core::config;
use naru::core::{ConfigCommand, LibraryKind};
use std::collections::HashMap;

/// One textarea's text per action. Blank = "fall back to the default".
pub type Draft = HashMap<String, String>;

/// The title and blurb of the actions the web page has copy for.
pub fn copy(action: &str) -> Option<(&'static str, &'static str)> {
    match action {
        "queue-watcher" => Some((
            "Queue watcher",
            "`serve --watch-queue` runs this to pick up the next unblocked task in a project.",
        )),
        "inbox-watcher" => Some((
            "Inbox watcher",
            "`serve --watch-inbox` runs this to triage a new inbox item.",
        )),
        _ => None,
    }
}

/// What one row will actually run: the drafted template, else the default.
pub fn effective_command(command: &ConfigCommand, text: &str) -> String {
    let drafted = text.trim();
    if drafted.is_empty() {
        command.default.clone()
    } else {
        drafted.to_string()
    }
}

/// `name` is a bare placeholder name: `[A-Za-z0-9_-]+`.
fn is_name(inner: &str) -> bool {
    !inner.is_empty()
        && inner
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
}

/// `prompt:<name>`, the name `[A-Za-z0-9][A-Za-z0-9._-]*`.
fn is_prompt(inner: &str) -> bool {
    let Some(name) = inner.strip_prefix("prompt:") else {
        return false;
    };
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphanumeric())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// The `{…}` placeholders a script names, with the byte index of each `{`
/// (the scan the web's regex makes, left to right, no overlap).
fn braces(value: &str) -> Vec<(usize, &str)> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < value.len() {
        if value.as_bytes()[at] == b'{'
            && let Some(close) = value[at + 1..].find('}')
        {
            let inner = &value[at + 1..at + 1 + close];
            if is_name(inner) || is_prompt(inner) {
                let end = at + close + 2;
                out.push((at, &value[at..end]));
                at = end;
                continue;
            }
        }
        at += 1;
    }
    out
}

/// The save-time error this row would earn for naming a placeholder its
/// action does not offer, or `None` (`settingsDraft.ts`'s `placeholderError`,
/// the twin of `config::check_key`'s scope rule). A `${HOME}` is bash's, a
/// `{prompt:<name>}` is offered to every action (the library is the server's
/// to check), anything else that is not a name (`{ …; }`, jq's `{id: 1}`) is
/// bash text.
pub fn placeholder_error(command: &ConfigCommand, text: &str) -> Option<String> {
    let value = effective_command(command, text);
    for (at, found) in braces(&value) {
        if at > 0 && value.as_bytes()[at - 1] == b'$' {
            continue;
        }
        if found.starts_with("{prompt:") || command.placeholders.iter().any(|p| p == found) {
            continue;
        }
        return Some(format!("{found} is not offered to {}", command.action));
    }
    None
}

/// True when this row's text differs from what was last read.
pub fn is_row_changed(command: &ConfigCommand, text: &str) -> bool {
    text.trim() != command.value.as_deref().unwrap_or("")
}

/// The subset to save: only rows whose text changed, trimmed.
pub fn changed_commands(commands: &[ConfigCommand], draft: &Draft) -> HashMap<String, String> {
    commands
        .iter()
        .filter_map(|c| {
            let text = draft.get(&c.action).map_or("", String::as_str);
            is_row_changed(c, text).then(|| (c.action.clone(), text.trim().to_string()))
        })
        .collect()
}

/// True when anything is pending.
pub fn is_dirty(commands: &[ConfigCommand], draft: &Draft) -> bool {
    !changed_commands(commands, draft).is_empty()
}

/// The library prompts as `{prompt:<name>}` placeholders: names matched
/// case-insensitively with the first (in library order) winning, sorted by
/// name case-insensitively (`promptPlaceholders.ts`).
pub fn prompt_placeholders(names: &[String]) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    let mut rows: Vec<&String> = names
        .iter()
        .filter(|n| seen.insert(n.to_lowercase()))
        .collect();
    rows.sort_by_key(|n| n.to_lowercase());
    rows.into_iter()
        .map(|n| format!("{{prompt:{n}}}"))
        .collect()
}

/// The Hooks form's state.
#[derive(Default)]
pub struct Hooks {
    seq: u64,
    /// `None` until the first read answers.
    loaded: Option<Result<Vec<ConfigCommand>, String>>,
    inputs: Vec<(String, Entity<TextareaState>)>,
    prompts: Vec<String>,
    status: Save,
    _subs: Vec<Subscription>,
}

impl Hooks {
    pub fn loaded(&self) -> bool {
        matches!(self.loaded, Some(Ok(_)))
    }
    pub fn status(&self) -> &Save {
        &self.status
    }
    /// The `{prompt:<name>}` placeholders the last read offered.
    pub fn prompts(&self) -> &[String] {
        &self.prompts
    }

    fn texts(&self, cx: &App) -> Draft {
        self.inputs
            .iter()
            .map(|(action, input)| (action.clone(), input.read(cx).value().to_string()))
            .collect()
    }

    /// The text in `action`'s box.
    pub fn text(&self, action: &str, cx: &App) -> Option<String> {
        let (_, input) = self.inputs.iter().find(|(a, _)| a == action)?;
        Some(input.read(cx).value().to_string())
    }

    /// Whether the boxes differ from what was last read.
    pub fn dirty(&self, cx: &App) -> bool {
        match &self.loaded {
            Some(Ok(commands)) => is_dirty(commands, &self.texts(cx)),
            _ => false,
        }
    }
}

impl Main {
    /// Reads the templates (and the library's prompts, for the placeholder
    /// list), then seeds the boxes if the form is clean.
    pub(crate) fn load_hooks(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.prefs.hooks.seq += 1;
        let seq = self.prefs.hooks.seq;
        let read = self.config_call(|store| {
            let commands = config::settings()?;
            let prompts = naru::core::library::effective_items(store, None)
                .map(|items| {
                    items
                        .into_iter()
                        .filter(|i| i.kind == LibraryKind::Prompt)
                        .map(|i| i.name)
                        .collect()
                })
                .unwrap_or_default();
            Ok((commands, Some(prompts)))
        });
        cx.spawn_in(window, async move |this, cx| {
            let read = read.await;
            this.update_in(cx, |this, window, cx| {
                this.hooks_read(seq, read, None, window, cx)
            })
            .ok();
        })
        .detach();
    }

    /// Applies a read. After a save, `snapshot` is what the boxes held when it
    /// started: a box is re-seeded from what landed only if it still holds that
    /// (text typed while the save was in flight survives it). Otherwise only a
    /// clean form is re-seeded.
    fn hooks_read(
        &mut self,
        seq: u64,
        read: Result<(Vec<ConfigCommand>, Option<Vec<String>>), String>,
        snapshot: Option<Draft>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.prefs.hooks.seq != seq {
            return;
        }
        match read {
            // A failed read keeps what is loaded.
            Err(e) => match self.prefs.hooks.loaded {
                Some(Ok(_)) => eprintln!("naru-desktop: hooks reload failed: {e}"),
                _ => self.prefs.hooks.loaded = Some(Err(e)),
            },
            Ok((commands, prompts)) => {
                let clean = !self.prefs.hooks.dirty(cx);
                if self.prefs.hooks.inputs.is_empty() {
                    let mut subs = Vec::new();
                    let mut inputs = Vec::new();
                    for c in &commands {
                        let input = cx.new(|cx| {
                            TextareaState::new(window, cx)
                                .auto_grow(2, 12)
                                .placeholder(c.default.clone())
                                .default_value(c.value.clone().unwrap_or_default())
                        });
                        subs.push(cx.subscribe(&input, |this, _, e: &InputEvent, cx| {
                            if matches!(e, InputEvent::Change)
                                && this.prefs.hooks.status == Save::Saved
                            {
                                this.prefs.hooks.status = Save::Idle;
                            }
                            cx.notify();
                        }));
                        inputs.push((c.action.clone(), input));
                    }
                    self.prefs.hooks.inputs = inputs;
                    self.prefs.hooks._subs = subs;
                } else {
                    for (action, input) in &self.prefs.hooks.inputs {
                        let reseed = match &snapshot {
                            Some(s) => s.get(action) == Some(&input.read(cx).value().to_string()),
                            None => clean,
                        };
                        if !reseed {
                            continue;
                        }
                        let value = commands
                            .iter()
                            .find(|c| &c.action == action)
                            .and_then(|c| c.value.clone())
                            .unwrap_or_default();
                        input.update(cx, |i, cx| i.set_value(value, window, cx));
                    }
                }
                if let Some(names) = prompts {
                    self.prefs.hooks.prompts = prompt_placeholders(&names);
                }
                self.prefs.hooks.loaded = Some(Ok(commands));
            }
        }
        cx.notify();
    }

    /// Saves the changed templates (`config::save_commands` with the library's
    /// prompts), then re-seeds the boxes from what the file now says.
    pub(crate) fn save_hooks(&mut self, window: &Window, cx: &mut Context<Self>) {
        let h = &self.prefs.hooks;
        let Some(Ok(commands)) = &h.loaded else {
            return;
        };
        let snapshot = h.texts(cx);
        let changed = changed_commands(commands, &snapshot);
        if changed.is_empty() || h.status == Save::Saving {
            return;
        }
        self.prefs.hooks.status = Save::Saving;
        self.prefs.hooks.seq += 1;
        let seq = self.prefs.hooks.seq;
        let write = self.config_call(move |store| {
            // A template may name a library prompt: an unknown one is refused
            // here, in the editor, rather than at the next dispatch.
            let prompts = naru::core::library::prompts(store)
                .map_err(|e| crate::board::describe(&crate::data::Error::Store(e)))?;
            config::save_commands(&changed, &prompts).map_err(save_error)?;
            config::settings()
        });
        cx.spawn_in(window, async move |this, cx| {
            let written = write.await;
            this.update_in(cx, |this, window, cx| match written {
                Ok(fresh) => {
                    this.prefs.hooks.status = Save::Saved;
                    this.hooks_read(seq, Ok((fresh, None)), Some(snapshot), window, cx);
                }
                Err(e) => {
                    this.prefs.hooks.status = Save::Failed(e);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }
}

/// The Hooks tab: the templates, then Watchers.
pub fn render(main: &WeakEntity<Main>, prefs: &super::Prefs, cx: &App) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap_3()
        .child(render_hooks(main, &prefs.hooks, cx))
        .child(render_watchers(main, &prefs.watchers, cx))
        .into_any_element()
}

fn render_hooks(main: &WeakEntity<Main>, h: &Hooks, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let title = heading_h("Hooks", cx);
    let commands = match &h.loaded {
        Some(Ok(c)) => c,
        Some(Err(e)) => {
            return div()
                .flex()
                .flex_col()
                .gap_2()
                .child(title)
                .child(unloaded("prefs-hooks", Some(e), cx))
                .into_any_element();
        }
        None => {
            return div()
                .flex()
                .flex_col()
                .gap_2()
                .child(title)
                .child(unloaded("prefs-hooks", None, cx))
                .into_any_element();
        }
    };
    let texts = h.texts(cx);
    let dirty = is_dirty(commands, &texts);
    let rows =
        commands.iter().filter_map(|c| {
            let input = &h.inputs.iter().find(|(a, _)| *a == c.action)?.1;
            let text = texts.get(&c.action).map_or("", String::as_str);
            let using_default = text.trim().is_empty();
            let scope_error = placeholder_error(c, text);
            let action = c.action.clone();
            let reset_target = input.clone();
            let reset = (!using_default).then(|| {
                button(
                    format!("prefs-hook-{action}-reset"),
                    "reset to default",
                    false,
                    true,
                    cx,
                )
                .on_click(move |_, window, cx| {
                    reset_target.update(cx, |i, cx| i.set_value("", window, cx));
                })
            });
            let copy = copy(&c.action);
            let default_id = format!("prefs-hook-{action}-default");
            let effective = effective_command(c, text);
            let shown = format!(
                "{} {effective}",
                if using_default {
                    "default in use:"
                } else {
                    "will run:"
                }
            );
            Some(
                // `.settings-command`: a borderless `--surface` card, `--r-md`, .75rem
                // padding, 1rem above it.
                crate::cc::filled(div(), theme::palette(cx).surface)
                    .mt(theme::tokens::SPACE_1)
                    .p(theme::tokens::SPACE_0_75)
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .items_baseline()
                            .child(div().font_weight(theme::tokens::WEIGHT_HEADING).child(
                                copy.map_or_else(|| c.action.clone(), |(t, _)| t.to_string()),
                            ))
                            .child(muted(c.action.clone(), cx).text_size(theme::tokens::TEXT_XS)),
                    )
                    .when_some(copy, |d, (_, blurb)| d.child(muted(blurb, cx)))
                    .child(script_textarea(
                        &format!("prefs-hook-{action}"),
                        &c.action,
                        input,
                        cx,
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .items_center()
                            .child(muted(c.placeholders.join(" "), cx).text_size(TEXT_FINE))
                            .children(reset),
                    )
                    .child(
                        label(&default_id, shown)
                            .text_size(theme::tokens::TEXT_XS)
                            .text_color(theme.muted_foreground)
                            .when(is_row_changed(c, text), |d| d.child(" (unsaved)")),
                    )
                    .when_some(scope_error, |d, e| {
                        d.child(error_label(&format!("prefs-hook-{action}-error"), e, cx))
                    }),
            )
        });
    let save = main.clone();
    div()
        .flex()
        .flex_col()
        .gap_2()
        .child(title)
        .child(muted(
            "The hook Naru runs to start a coding agent. Leave a box empty to use the \
             built-in default. Every hook is a bash script, one line or many, run as \
             `bash -c` in the project folder. Each {} placeholder is replaced by its \
             value, quoted for where you put it, so the value is never re-parsed as \
             shell; a value with nothing to say on this run is the empty string. A \
             placeholder inside '…', $'…', backticks or arithmetic is refused when you \
             save. Stored in the config file and re-read on every spawn: a change takes \
             effect on the next dispatch, with no restart.",
            cx,
        ))
        .when(!h.prompts.is_empty(), |d| {
            d.child(
                div()
                    .flex()
                    .flex_col()
                    .child(muted(
                        "This library's prompts, usable as placeholders in any hook — the \
                         body is quoted in as one value, so its text is never parsed as \
                         shell:",
                        cx,
                    ))
                    // `.settings-prompt-list`: muted `code` chips.
                    .child(
                        tagged("prefs-hook-prompts".to_string(), h.prompts.join("  "))
                            .role(Role::Label)
                            .text_size(super::TEXT_HINT)
                            .text_color(theme.muted_foreground)
                            .child(super::code_text(
                                &h.prompts
                                    .iter()
                                    .map(|p| format!("`{p}`"))
                                    .collect::<Vec<_>>()
                                    .join("  "),
                                theme.muted_foreground,
                                cx,
                            )),
                    ),
            )
        })
        .children(rows)
        .child(save_row(
            "prefs-hooks",
            "save",
            dirty,
            dirty,
            &h.status,
            cx,
            move |window, cx| {
                save.update(cx, |m, cx| m.save_hooks(window, cx)).ok();
            },
        ))
        .into_any_element()
}

// --- watchers ---------------------------------------------------------------

/// The accepted range of `queue_concurrency` (the server's, and the web's).
pub const MIN_CONCURRENCY: i64 = 1;
pub const MAX_CONCURRENCY: i64 = 20;

/// The Watchers section as last read: the configured limit (`None` when the
/// file says nothing) and the built-in default behind it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WatchersView {
    pub queue_concurrency: Option<u32>,
    pub queue_concurrency_default: u32,
}

/// The complaint about the concurrency box, or `None`. Blank is not an error:
/// it is the legitimate "use the default". Stricter than a float parse: the
/// server takes a whole number and nothing else.
pub fn value_error(text: &str) -> Option<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    let digits = trimmed.strip_prefix('-').unwrap_or(trimmed);
    if digits.is_empty() || !digits.bytes().all(|c| c.is_ascii_digit()) {
        return Some("not a whole number".to_string());
    }
    match trimmed.parse::<i64>() {
        Ok(n) if (MIN_CONCURRENCY..=MAX_CONCURRENCY).contains(&n) => None,
        _ => Some(format!(
            "must be between {MIN_CONCURRENCY} and {MAX_CONCURRENCY}"
        )),
    }
}

/// What the box means: a number, or `None` for "the built-in default".
fn value_of(text: &str) -> Option<i64> {
    text.trim().parse().ok()
}

/// True when the box differs from what was last read.
pub fn watchers_dirty(view: &WatchersView, text: &str) -> bool {
    if value_error(text).is_some() {
        return true;
    }
    value_of(text) != view.queue_concurrency.map(i64::from)
}

/// The subset to save: the key only when it changed; blank is `None`, the
/// server's "remove this key".
pub fn changed_watchers(
    view: &WatchersView,
    text: &str,
) -> HashMap<String, Option<serde_json::Value>> {
    if !watchers_dirty(view, text) || value_error(text).is_some() {
        return HashMap::new();
    }
    HashMap::from([(
        config::TODO_CONCURRENCY.to_string(),
        value_of(text).map(|n| serde_json::json!(n)),
    )])
}

/// The Watchers section's state.
#[derive(Default)]
pub struct Watchers {
    seq: u64,
    loaded: Option<Result<WatchersView, String>>,
    input: Option<Entity<InputState>>,
    status: Save,
    _subs: Vec<Subscription>,
}

impl Watchers {
    pub fn loaded(&self) -> bool {
        matches!(self.loaded, Some(Ok(_)))
    }
    pub fn status(&self) -> &Save {
        &self.status
    }

    fn text(&self, cx: &App) -> String {
        self.input
            .as_ref()
            .map(|i| i.read(cx).value().to_string())
            .unwrap_or_default()
    }

    fn dirty(&self, cx: &App) -> bool {
        match &self.loaded {
            Some(Ok(view)) => watchers_dirty(view, &self.text(cx)),
            _ => false,
        }
    }
}

fn seed_text(view: &WatchersView) -> String {
    view.queue_concurrency
        .map(|n| n.to_string())
        .unwrap_or_default()
}

impl Main {
    pub(crate) fn load_watchers(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.prefs.watchers.seq += 1;
        let seq = self.prefs.watchers.seq;
        let read = self.config_call(|_| watchers_view());
        cx.spawn_in(window, async move |this, cx| {
            let read = read.await;
            this.update_in(cx, |this, window, cx| {
                this.watchers_read(seq, read, None, window, cx)
            })
            .ok();
        })
        .detach();
    }

    fn watchers_read(
        &mut self,
        seq: u64,
        read: Result<WatchersView, String>,
        snapshot: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.prefs.watchers.seq != seq {
            return;
        }
        match read {
            Err(e) => match self.prefs.watchers.loaded {
                Some(Ok(_)) => eprintln!("naru-desktop: watchers reload failed: {e}"),
                _ => self.prefs.watchers.loaded = Some(Err(e)),
            },
            Ok(view) => {
                let clean = !self.prefs.watchers.dirty(cx);
                let reseed = match &snapshot {
                    Some(s) => *s == self.prefs.watchers.text(cx),
                    None => clean,
                };
                match &self.prefs.watchers.input {
                    None => {
                        let input = cx.new(|cx| {
                            InputState::new(window, cx)
                                .placeholder(view.queue_concurrency_default.to_string())
                                .default_value(seed_text(&view))
                        });
                        self.prefs.watchers._subs =
                            vec![cx.subscribe(&input, |this, _, e: &InputEvent, cx| {
                                if matches!(e, InputEvent::Change)
                                    && this.prefs.watchers.status == Save::Saved
                                {
                                    this.prefs.watchers.status = Save::Idle;
                                }
                                cx.notify();
                            })];
                        self.prefs.watchers.input = Some(input);
                    }
                    Some(input) if reseed => {
                        input.update(cx, |i, cx| i.set_value(seed_text(&view), window, cx));
                    }
                    Some(_) => {}
                }
                self.prefs.watchers.loaded = Some(Ok(view));
            }
        }
        cx.notify();
    }

    pub(crate) fn save_watchers(&mut self, window: &Window, cx: &mut Context<Self>) {
        let w = &self.prefs.watchers;
        let Some(Ok(view)) = &w.loaded else {
            return;
        };
        let snapshot = w.text(cx);
        let changed = changed_watchers(view, &snapshot);
        if changed.is_empty() || w.status == Save::Saving {
            return;
        }
        self.prefs.watchers.status = Save::Saving;
        self.prefs.watchers.seq += 1;
        let seq = self.prefs.watchers.seq;
        let write = self.config_call(move |_| {
            config::save_watchers(&changed).map_err(save_error)?;
            watchers_view()
        });
        cx.spawn_in(window, async move |this, cx| {
            let written = write.await;
            this.update_in(cx, |this, window, cx| match written {
                Ok(fresh) => {
                    this.prefs.watchers.status = Save::Saved;
                    this.watchers_read(seq, Ok(fresh), Some(snapshot), window, cx);
                }
                Err(e) => {
                    this.prefs.watchers.status = Save::Failed(e);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }
}

fn watchers_view() -> Result<WatchersView, String> {
    let w = config::watchers()?;
    Ok(WatchersView {
        queue_concurrency: w.queue_concurrency,
        queue_concurrency_default: w.queue_concurrency_default,
    })
}

fn render_watchers(main: &WeakEntity<Main>, w: &Watchers, cx: &App) -> AnyElement {
    let title = heading_h("Watchers", cx);
    let (Some(Ok(view)), Some(input)) = (&w.loaded, &w.input) else {
        let error = match &w.loaded {
            Some(Err(e)) => Some(e.as_str()),
            _ => None,
        };
        return div()
            .flex()
            .flex_col()
            .gap_2()
            .child(title)
            .child(unloaded("prefs-watchers", error, cx))
            .into_any_element();
    };
    let text = w.text(cx);
    let dirty = watchers_dirty(view, &text);
    let field_error = value_error(&text);
    let savable = field_error.is_none();
    let save = main.clone();
    div()
        .flex()
        .flex_col()
        .gap_2()
        .child(title)
        .child(
            div()
                .flex()
                .gap_2()
                .items_baseline()
                .child("Queue watcher: max concurrent agents per project")
                .child(muted("queue_concurrency", cx)),
        )
        .child(muted(
            format!(
                "blank = {} (the default); lowering it never stops work already in flight",
                view.queue_concurrency_default
            ),
            cx,
        ))
        .child(div().w(gpui::px(120.)).child(line_input(
            "prefs-watchers-queue",
            "Queue watcher: max concurrent agents per project",
            input,
        )))
        .when_some(field_error, |d, e| {
            d.child(error_label("prefs-watchers-queue-error", e, cx))
        })
        .child(save_row(
            "prefs-watchers",
            "save watchers",
            dirty && savable,
            dirty && savable,
            &w.status,
            cx,
            move |window, cx| {
                save.update(cx, |m, cx| m.save_watchers(window, cx)).ok();
            },
        ))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn command(action: &str, value: Option<&str>, placeholders: &[&str]) -> ConfigCommand {
        ConfigCommand {
            action: action.to_string(),
            value: value.map(String::from),
            default: "claude -p {prompt}".to_string(),
            placeholders: placeholders.iter().map(|p| p.to_string()).collect(),
        }
    }

    fn draft(rows: &[(&str, &str)]) -> Draft {
        rows.iter()
            .map(|(a, t)| (a.to_string(), t.to_string()))
            .collect()
    }

    #[test]
    fn a_blank_box_and_a_null_value_are_the_same_state() {
        let cs = [command("a", None, &[]), command("b", Some("x"), &[])];
        assert!(!is_dirty(&cs, &draft(&[("a", ""), ("b", "x")])));
        assert!(!is_dirty(&cs, &draft(&[("a", "  \n"), ("b", " x ")])));
        // A box not drafted at all reads blank: it clears a configured row.
        assert_eq!(
            changed_commands(&cs, &draft(&[("a", "")])),
            HashMap::from([("b".to_string(), String::new())])
        );
    }

    #[test]
    fn only_changed_rows_are_sent_trimmed() {
        let cs = [command("a", None, &[]), command("b", Some("x"), &[])];
        let changed = changed_commands(&cs, &draft(&[("a", "  new  "), ("b", "x")]));
        assert_eq!(
            changed,
            HashMap::from([("a".to_string(), "new".to_string())])
        );
        let cleared = changed_commands(&cs, &draft(&[("a", ""), ("b", "")]));
        assert_eq!(cleared, HashMap::from([("b".to_string(), String::new())]));
    }

    #[test]
    fn the_effective_command_is_the_draft_else_the_default() {
        let c = command("a", None, &[]);
        assert_eq!(effective_command(&c, "  "), "claude -p {prompt}");
        assert_eq!(effective_command(&c, " run it "), "run it");
    }

    #[test]
    fn a_placeholder_the_action_does_not_offer_is_named() {
        let c = command("a", None, &["{id}", "{prompt}"]);
        assert_eq!(placeholder_error(&c, "run {id} {prompt}"), None);
        assert_eq!(
            placeholder_error(&c, "run {tsak}").as_deref(),
            Some("{tsak} is not offered to a")
        );
        // A library prompt is offered to every action.
        assert_eq!(placeholder_error(&c, "run {prompt:Notes.v2}"), None);
        // bash's own braces and expansions are not placeholders.
        assert_eq!(placeholder_error(&c, "cd ${HOME} && cp a{,.bak} b"), None);
        assert_eq!(placeholder_error(&c, "jq '{id: 1}' ; { echo hi; }"), None);
        // The blank box falls back to the default, which is checked too.
        let bad_default = ConfigCommand {
            default: "x {nope}".to_string(),
            ..c.clone()
        };
        assert_eq!(
            placeholder_error(&bad_default, "").as_deref(),
            Some("{nope} is not offered to a")
        );
        // Two in a row: the first wrong one is reported.
        assert_eq!(
            placeholder_error(&c, "{id}{a}{b}").as_deref(),
            Some("{a} is not offered to a")
        );
    }

    #[test]
    fn library_prompts_are_listed_once_per_name_sorted() {
        let names: Vec<String> = ["zeta", "Alpha", "alpha", "beta.v2"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(
            prompt_placeholders(&names),
            ["{prompt:Alpha}", "{prompt:beta.v2}", "{prompt:zeta}"]
        );
        assert!(prompt_placeholders(&[]).is_empty());
    }

    #[test]
    fn the_concurrency_box_takes_a_whole_number_in_range_or_nothing() {
        assert_eq!(value_error(""), None);
        assert_eq!(value_error("  "), None);
        assert_eq!(value_error("1"), None);
        assert_eq!(value_error("20"), None);
        assert_eq!(
            value_error("0").as_deref(),
            Some("must be between 1 and 20")
        );
        assert_eq!(
            value_error("21").as_deref(),
            Some("must be between 1 and 20")
        );
        assert_eq!(
            value_error("-1").as_deref(),
            Some("must be between 1 and 20")
        );
        assert_eq!(value_error("2.5").as_deref(), Some("not a whole number"));
        assert_eq!(value_error("1e3").as_deref(), Some("not a whole number"));
        assert_eq!(value_error("0x2").as_deref(), Some("not a whole number"));
        assert_eq!(value_error("-").as_deref(), Some("not a whole number"));
        assert_eq!(
            value_error("99999999999999999999").as_deref(),
            Some("must be between 1 and 20")
        );
    }

    #[test]
    fn a_watchers_save_sends_the_key_only_when_it_changed() {
        let view = |v| WatchersView {
            queue_concurrency: v,
            queue_concurrency_default: 1,
        };
        let key = config::TODO_CONCURRENCY.to_string();
        assert!(changed_watchers(&view(None), "").is_empty());
        assert!(changed_watchers(&view(Some(3)), " 3 ").is_empty());
        assert_eq!(
            changed_watchers(&view(None), "4"),
            HashMap::from([(key.clone(), Some(serde_json::json!(4)))])
        );
        // Blank restores the default: null, not a stored 1.
        assert_eq!(
            changed_watchers(&view(Some(3)), ""),
            HashMap::from([(key, None)])
        );
        // An invalid box is dirty (the page says so) but sends nothing.
        assert!(watchers_dirty(&view(None), "0"));
        assert!(changed_watchers(&view(None), "0").is_empty());
    }
}
