//! A config section made of text boxes (the Voice tab's Live, Speech, Audio
//! and Listen sections): each box is one config key, blank means "the
//! default" and is saved as a removed key, and the whole section has one save.
//! The pass-A sections (hooks, watchers) predate this and carry their own
//! copy of the same rules.
//!
//! The rules are the web drafts' (`livePromptDraft.ts`, `speechDraft.ts`,
//! `audioDraft.ts`, `listenDraft.ts`): a box is edited as text and only
//! converted on save, a box holding something the server would refuse is
//! dirty (the page says "unsaved changes" rather than pretend a typo is the
//! stored value) and blocks the save, and only the keys that changed are
//! written, so two editors cannot clobber each other.
//!
//! Every read and write runs on the background executor: these sections ask
//! the naru-audio daemon for its voices and models and may shell out, which
//! must never hold the main thread (or the data thread). A write takes the
//! config write lock ([`super::locked`]) so it cannot interleave with another
//! section's read-modify-write of the same file.

use super::{
    Prefs, Save, error_label, heading_h, label, line_input, locked, muted, save_error, save_row,
    textarea, unloaded,
};
use crate::Main;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, Subscription, WeakEntity, Window, div, px,
};
use gpui_component::ActiveTheme;
use gpui_component::input::{InputEvent, InputState, TextareaState};
use naru::core::config::SaveError;
use std::collections::HashMap;

/// One box of a section.
#[derive(Clone)]
pub struct FieldView {
    /// The config key the box writes.
    pub key: &'static str,
    /// The short name used in accessibility ids.
    pub slug: &'static str,
    pub title: &'static str,
    /// The dotted key shown beside the title.
    pub code: &'static str,
    pub blurb: String,
    /// What the box shows when loaded (the stored value, or what the box
    /// resolves a missing one to, e.g. the default engine).
    pub stored: String,
    /// Typing this is the same as clearing the box: it is saved as `None`.
    pub default: Option<String>,
    pub placeholder: String,
    /// Offered values; a click puts one in the box.
    pub choices: Vec<String>,
    pub multiline: bool,
    pub width: f32,
    /// The complaint about a typed value, or `None`.
    pub validate: fn(&str) -> Option<String>,
    /// A typed value as it is compared and saved (trimmed, normalized).
    pub canon: fn(&str) -> String,
}

/// The trimmed text: the canonical form of most boxes.
pub fn trimmed(text: &str) -> String {
    text.trim().to_string()
}

/// No complaint: the server judges.
pub fn anything(_: &str) -> Option<String> {
    None
}

impl FieldView {
    /// A plain text box: validated by the server only.
    pub fn text(key: &'static str, slug: &'static str, title: &'static str) -> FieldView {
        FieldView {
            key,
            slug,
            title,
            code: key,
            blurb: String::new(),
            stored: String::new(),
            default: None,
            placeholder: String::new(),
            choices: Vec::new(),
            multiline: false,
            width: 260.,
            validate: anything,
            canon: trimmed,
        }
    }
}

/// What a read of a section answers: its boxes and any notes under them.
#[derive(Clone, Default)]
pub struct View {
    pub fields: Vec<FieldView>,
    pub notes: Vec<String>,
}

/// The keys a save writes: `None` removes the key.
pub type Updates = HashMap<String, Option<String>>;

/// What a section does when one of its boxes changed.
pub type AfterChange = fn(&mut Main, &str, &mut Window, &mut Context<Main>);

/// A section's definition.
pub struct Spec {
    /// The id prefix, e.g. `prefs-live`.
    pub base: &'static str,
    pub title: &'static str,
    pub intro: &'static str,
    pub save_label: &'static str,
    pub read: fn() -> Result<View, String>,
    pub write: fn(&Updates) -> Result<(), SaveError>,
    /// Called when the box `key` changed (typed in, or a choice clicked).
    pub after_change: Option<AfterChange>,
}

/// The sections, in the order the Voice tab draws them and `Prefs::forms`
/// holds them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Which {
    Live = 0,
    Speech = 1,
    Audio = 2,
    Listen = 3,
}

impl Which {
    pub const ALL: [Which; 4] = [Which::Live, Which::Speech, Which::Audio, Which::Listen];
}

enum Box_ {
    Line(Entity<InputState>),
    Area(Entity<TextareaState>),
}

impl Box_ {
    fn text(&self, cx: &App) -> String {
        match self {
            Box_::Line(i) => i.read(cx).value().to_string(),
            Box_::Area(i) => i.read(cx).value().to_string(),
        }
    }

    fn set(&self, text: String, window: &mut Window, cx: &mut Context<Main>) {
        match self {
            Box_::Line(i) => i.update(cx, |i, cx| i.set_value(text, window, cx)),
            Box_::Area(i) => i.update(cx, |i, cx| i.set_value(text, window, cx)),
        }
    }
}

/// A section's state.
pub struct Form {
    spec: &'static Spec,
    seq: u64,
    loaded: Option<Result<View, String>>,
    inputs: Vec<(&'static str, Box_)>,
    status: Save,
    _subs: Vec<Subscription>,
}

impl Form {
    pub fn new(spec: &'static Spec) -> Form {
        Form {
            spec,
            seq: 0,
            loaded: None,
            inputs: Vec::new(),
            status: Save::Idle,
            _subs: Vec::new(),
        }
    }

    pub fn loaded(&self) -> bool {
        matches!(self.loaded, Some(Ok(_)))
    }

    pub fn status(&self) -> &Save {
        &self.status
    }

    /// The text in the box of config key `key`.
    pub fn text(&self, key: &str, cx: &App) -> Option<String> {
        let (_, b) = self.inputs.iter().find(|(k, _)| *k == key)?;
        Some(b.text(cx))
    }

    /// The offered values of the box `key`.
    pub fn choices(&self, key: &str) -> Vec<String> {
        match &self.loaded {
            Some(Ok(v)) => v
                .fields
                .iter()
                .find(|f| f.key == key)
                .map(|f| f.choices.clone())
                .unwrap_or_default(),
            _ => Vec::new(),
        }
    }

    /// Replaces the offered values of the box `key`.
    pub fn set_choices(&mut self, key: &str, choices: Vec<String>) {
        if let Some(Ok(v)) = &mut self.loaded
            && let Some(f) = v.fields.iter_mut().find(|f| f.key == key)
        {
            f.choices = choices;
        }
    }

    fn texts(&self, cx: &App) -> HashMap<&'static str, String> {
        self.inputs.iter().map(|(k, b)| (*k, b.text(cx))).collect()
    }

    fn dirty(&self, cx: &App) -> bool {
        match &self.loaded {
            Some(Ok(v)) => is_dirty(v, &self.texts(cx)),
            _ => false,
        }
    }
}

/// True when a box differs from what was read, or holds something refused.
pub fn is_dirty(view: &View, texts: &HashMap<&'static str, String>) -> bool {
    view.fields.iter().any(|f| {
        let text = texts.get(f.key).map_or("", String::as_str);
        (f.validate)(text).is_some() || (f.canon)(text) != (f.canon)(&f.stored)
    })
}

/// True when nothing typed would be refused.
pub fn is_savable(view: &View, texts: &HashMap<&'static str, String>) -> bool {
    view.fields
        .iter()
        .all(|f| (f.validate)(texts.get(f.key).map_or("", String::as_str)).is_none())
}

/// The keys to save: only the changed ones. A blank box, or the default
/// typed out, is `None`, the config layer's "remove this key".
pub fn changes(
    view: &View,
    texts: &HashMap<&'static str, String>,
) -> HashMap<String, Option<String>> {
    if !is_savable(view, texts) {
        return HashMap::new();
    }
    view.fields
        .iter()
        .filter_map(|f| {
            let v = (f.canon)(texts.get(f.key).map_or("", String::as_str));
            if v == (f.canon)(&f.stored) {
                return None;
            }
            let none = v.is_empty() || f.default.as_deref() == Some(v.as_str());
            Some((f.key.to_string(), (!none).then_some(v)))
        })
        .collect()
}

impl Main {
    fn form(&self, which: Which) -> &Form {
        &self.prefs.forms[which as usize]
    }

    fn form_mut(&mut self, which: Which) -> &mut Form {
        &mut self.prefs.forms[which as usize]
    }

    /// Reads a section (a daemon query for some), then seeds the boxes if
    /// the section is clean.
    pub(crate) fn load_form(&mut self, which: Which, window: &Window, cx: &mut Context<Self>) {
        // A save in flight re-reads when it lands; a read issued meanwhile could
        // see the file before the write and then win on its newer sequence.
        if self.form(which).status == Save::Saving {
            return;
        }
        let form = self.form_mut(which);
        form.seq += 1;
        let (seq, read) = (form.seq, form.spec.read);
        let task = cx.background_spawn(async move {
            crate::guard::check_config()?;
            crate::guard::check_audio_config()?;
            read()
        });
        cx.spawn_in(window, async move |this, cx| {
            let read = task.await;
            this.update_in(cx, |this, window, cx| {
                this.form_read(which, seq, read, None, window, cx)
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn form_read(
        &mut self,
        which: Which,
        seq: u64,
        read: Result<View, String>,
        // The boxes as they were when a save started: each is re-seeded from
        // what landed only if it still holds that.
        snapshot: Option<HashMap<&'static str, String>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.form(which).seq != seq {
            return;
        }
        match read {
            Err(e) => match self.form(which).loaded {
                Some(Ok(_)) => eprintln!(
                    "naru-desktop: {} reload failed: {e}",
                    self.form(which).spec.base
                ),
                _ => self.form_mut(which).loaded = Some(Err(e)),
            },
            Ok(view) => {
                let clean = !self.form(which).dirty(cx);
                if self.form(which).inputs.is_empty() {
                    let mut inputs = Vec::new();
                    let mut subs = Vec::new();
                    for f in &view.fields {
                        let key = f.key;
                        let b = if f.multiline {
                            let e = cx.new(|cx| {
                                TextareaState::new(window, cx)
                                    .auto_grow(2, 8)
                                    .placeholder(f.placeholder.clone())
                                    .default_value(f.stored.clone())
                            });
                            subs.push(cx.subscribe_in(
                                &e,
                                window,
                                move |this, _, ev: &InputEvent, window, cx| {
                                    this.form_edited(which, key, ev, window, cx)
                                },
                            ));
                            Box_::Area(e)
                        } else {
                            let e = cx.new(|cx| {
                                InputState::new(window, cx)
                                    .placeholder(f.placeholder.clone())
                                    .default_value(f.stored.clone())
                            });
                            subs.push(cx.subscribe_in(
                                &e,
                                window,
                                move |this, _, ev: &InputEvent, window, cx| {
                                    this.form_edited(which, key, ev, window, cx)
                                },
                            ));
                            Box_::Line(e)
                        };
                        inputs.push((key, b));
                    }
                    let form = self.form_mut(which);
                    form.inputs = inputs;
                    form._subs = subs;
                } else {
                    for f in &view.fields {
                        let reseed = match &snapshot {
                            Some(s) => self.form(which).text(f.key, cx).as_ref() == s.get(f.key),
                            None => clean,
                        };
                        if !reseed {
                            continue;
                        }
                        if let Some((_, b)) =
                            self.form(which).inputs.iter().find(|(k, _)| *k == f.key)
                        {
                            b.set(f.stored.clone(), window, cx);
                        }
                    }
                }
                // A clean reload keeps the choices a daemon refetch filled in
                // for a drafted model; a dirty one keeps its drafts.
                self.form_mut(which).loaded = Some(Ok(view));
            }
        }
        cx.notify();
    }

    /// A box was edited: a saved section becomes unsaved again, and the
    /// section's own hook hears of it.
    fn form_edited(
        &mut self,
        which: Which,
        key: &'static str,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(event, InputEvent::Change) {
            if self.form(which).status == Save::Saved {
                self.form_mut(which).status = Save::Idle;
            }
            if let Some(after) = self.form(which).spec.after_change {
                after(self, key, window, cx);
            }
        }
        cx.notify();
    }

    /// Puts `text` in the box `key` as a click on a choice does.
    pub(crate) fn form_choose(
        &mut self,
        which: Which,
        key: &'static str,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((_, b)) = self.form(which).inputs.iter().find(|(k, _)| *k == key) {
            b.set(text, window, cx);
        }
        if let Some(after) = self.form(which).spec.after_change {
            after(self, key, window, cx);
        }
        if self.form(which).status == Save::Saved {
            self.form_mut(which).status = Save::Idle;
        }
        cx.notify();
    }

    /// Writes what changed (`Spec::write`), then re-reads and re-seeds from
    /// what landed.
    pub(crate) fn save_form(&mut self, which: Which, window: &Window, cx: &mut Context<Self>) {
        let form = self.form(which);
        let Some(Ok(view)) = &form.loaded else {
            return;
        };
        let snapshot = form.texts(cx);
        let changed = changes(view, &snapshot);
        if changed.is_empty() || form.status == Save::Saving {
            return;
        }
        let (write, read) = (form.spec.write, form.spec.read);
        let form = self.form_mut(which);
        form.status = Save::Saving;
        form.seq += 1;
        let seq = form.seq;
        let task = cx.background_spawn(async move {
            crate::guard::check_config()?;
            crate::guard::check_audio_config()?;
            // The write lock is held across the write although `save_speech` and
            // `save_listen` may ask the daemon for its voice or model list: the
            // lock is what keeps this read-modify-write of the config file from
            // interleaving with another section's. The ask is cold only on the
            // first call of the process (later ones are cached), and the data
            // thread, which takes the same lock for its own config calls, waits
            // that once at worst.
            locked(|| write(&changed)).map_err(save_error)?;
            read()
        });
        cx.spawn_in(window, async move |this, cx| {
            let written = task.await;
            this.update_in(cx, |this, window, cx| match written {
                Ok(fresh) => {
                    this.form_mut(which).status = Save::Saved;
                    this.form_read(which, seq, Ok(fresh), Some(snapshot), window, cx);
                }
                Err(e) => {
                    this.form_mut(which).status = Save::Failed(e);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }
}

/// One section: its title, intro, boxes (with choices and complaints), notes
/// and save row. `after` is drawn between the boxes and the save row.
pub fn render(
    main: &WeakEntity<Main>,
    which: Which,
    prefs: &Prefs,
    after: Option<AnyElement>,
    cx: &App,
) -> AnyElement {
    let form = &prefs.forms[which as usize];
    let spec = form.spec;
    let title = heading_h(spec.title, cx);
    let view = match &form.loaded {
        Some(Ok(v)) if !form.inputs.is_empty() => v,
        other => {
            let error = match other {
                Some(Err(e)) => Some(e.as_str()),
                _ => None,
            };
            return div()
                .flex()
                .flex_col()
                .gap_2()
                .child(title)
                .child(unloaded(spec.base, error, cx))
                .into_any_element();
        }
    };
    let texts = form.texts(cx);
    let dirty = is_dirty(view, &texts);
    let savable = is_savable(view, &texts);
    let rows = view.fields.iter().filter_map(|f| {
        let (_, b) = form.inputs.iter().find(|(k, _)| *k == f.key)?;
        let text = texts.get(f.key).map_or("", String::as_str);
        let id = format!("{}-{}", spec.base, f.slug);
        let key = f.key;
        let choices = f.choices.iter().map(|c| {
            let main = main.clone();
            let value = c.clone();
            let on = text.trim() == c;
            super::button(format!("{id}-choice-{c}"), c, on, true, cx).on_click(
                move |_, window, cx| {
                    let value = value.clone();
                    main.update(cx, |m, cx| m.form_choose(which, key, value, window, cx))
                        .ok();
                },
            )
        });
        let input = match b {
            Box_::Line(i) => line_input(&id, f.title, i),
            Box_::Area(i) => textarea(&id, f.title, i),
        };
        Some(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .pb_2()
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .items_baseline()
                        .child(f.title)
                        .child(muted(f.code, cx)),
                )
                .when(!f.blurb.is_empty(), |d| d.child(muted(f.blurb.clone(), cx)))
                .when(!f.choices.is_empty(), |d| {
                    d.child(div().flex().flex_wrap().gap_1().children(choices))
                })
                .child(div().w(px(f.width)).child(input))
                .when_some((f.validate)(text), |d, e| {
                    d.child(error_label(&format!("{id}-error"), e, cx))
                }),
        )
    });
    let save = main.clone();
    div()
        .flex()
        .flex_col()
        .gap_2()
        .child(title)
        .when(!spec.intro.is_empty(), |d| d.child(muted(spec.intro, cx)))
        .children(rows)
        .children(view.notes.iter().enumerate().map(|(i, n)| {
            label(&format!("{}-note-{i}", spec.base), n.clone())
                .text_color(cx.theme().muted_foreground)
                .into_any_element()
        }))
        .children(after)
        .child(save_row(
            spec.base,
            spec.save_label,
            dirty && savable,
            dirty,
            &form.status,
            cx,
            move |window, cx| {
                save.update(cx, |m, cx| m.save_form(which, window, cx)).ok();
            },
        ))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(key: &'static str, stored: &str, default: Option<&str>) -> FieldView {
        FieldView {
            stored: stored.to_string(),
            default: default.map(String::from),
            ..FieldView::text(key, key, key)
        }
    }

    fn texts(rows: &[(&'static str, &str)]) -> HashMap<&'static str, String> {
        rows.iter().map(|(k, v)| (*k, v.to_string())).collect()
    }

    fn view(fields: Vec<FieldView>) -> View {
        View {
            fields,
            notes: Vec::new(),
        }
    }

    #[test]
    fn a_blank_box_and_a_missing_value_are_the_same_state() {
        let v = view(vec![field("a", "", None), field("b", "x", None)]);
        assert!(!is_dirty(&v, &texts(&[("a", "  "), ("b", " x ")])));
        assert!(is_dirty(&v, &texts(&[("a", "y"), ("b", "x")])));
        // Clearing a stored value is a change, sent as None.
        assert_eq!(
            changes(&v, &texts(&[("a", ""), ("b", "")])),
            HashMap::from([("b".to_string(), None)])
        );
    }

    #[test]
    fn only_changed_keys_are_sent_and_the_default_typed_out_is_a_removal() {
        let v = view(vec![
            field("model", "", None),
            field("engine", "browser", Some("server")),
        ]);
        assert_eq!(
            changes(&v, &texts(&[("model", "  base "), ("engine", "browser")])),
            HashMap::from([("model".to_string(), Some("base".to_string()))])
        );
        assert_eq!(
            changes(&v, &texts(&[("model", ""), ("engine", "server")])),
            HashMap::from([("engine".to_string(), None)])
        );
        assert!(changes(&v, &texts(&[("model", ""), ("engine", "browser")])).is_empty());
    }

    #[test]
    fn a_refused_box_is_dirty_and_blocks_the_save() {
        fn no_x(t: &str) -> Option<String> {
            t.contains('x').then(|| "no x".to_string())
        }
        let mut f = field("a", "", None);
        f.validate = no_x;
        let v = view(vec![f]);
        let bad = texts(&[("a", "x")]);
        assert!(is_dirty(&v, &bad));
        assert!(!is_savable(&v, &bad));
        assert!(changes(&v, &bad).is_empty());
        assert!(is_savable(&v, &texts(&[("a", "y")])));
    }

    #[test]
    fn a_canonical_form_decides_what_changed() {
        fn lower(t: &str) -> String {
            t.trim().to_lowercase()
        }
        let mut f = field("a", "ABC", None);
        f.canon = lower;
        let v = view(vec![f]);
        assert!(!is_dirty(&v, &texts(&[("a", " abc ")])));
        assert_eq!(
            changes(&v, &texts(&[("a", "Q")])),
            HashMap::from([("a".to_string(), Some("q".to_string()))])
        );
    }
}
