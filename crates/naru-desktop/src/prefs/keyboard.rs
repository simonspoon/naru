//! The Settings screen's Keyboard tab: the global shortcuts of the web UI and
//! the chords they are bound to (`KeymapSection`).
//!
//! The pure parts are a port of `frontend/src/keymap.ts` (the chord grammar,
//! canonical form, conflicts, `resolveKeymap`, `sameChords`) and
//! `keymapDraft.ts` (dirty, savable, `changedKeymap`): absent means "the chords
//! Naru ships", an action drafted back to them is saved as `null` (a default is
//! an absence, never a stored copy of itself), and the draft is the whole
//! keymap because a conflict is a fact about every binding at once.
//!
//! Core calls: `config::keymap()` reads, `config::save_keymap(&changes)` writes
//! exactly what `changedKeymap` sends (only the changed actions; `None` = drop
//! the override, a JSON list = replace it), the call `update_config_keymap`
//! makes. The server refuses what the draft refuses (a collision, an empty
//! list, a malformed chord) and its message shows under the save button.
//!
//! **The recorder** (task 2963): `change` on an action waits for the next
//! keystroke and binds the action to that one chord, replacing what it held
//! (`withChord`); Escape or `cancel` abandons it, a bare modifier keeps
//! waiting. The keystroke is taken by an app-wide `intercept_keystrokes`
//! hook, which runs before any binding (so recording ⌘K does not open the
//! switcher) and is dropped as soon as the recording ends or the tab is left.
//! [`chord_from_keystroke`] maps a GPUI `Keystroke` onto the web's
//! `KeyboardEvent.key` spelling. The text box stays beside it: a chord can
//! also be typed, one or more separated by spaces (`Mod+Shift+P Mod+K`; `Mod`
//! is ⌘ or Ctrl, the other modifiers `Alt` and `Shift`, the last part a
//! `KeyboardEvent.key` name such as `ArrowLeft`, `Enter`, `/` or `a`).
//!
//! **Not ported**: the native app has no listeners for these shortcuts; the
//! file is the web UI's.

use super::{
    Save, button, error_label, heading_h, label, line_input, muted, save_error, save_row, unloaded,
};
use crate::Main;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, IntoElement, Keystroke, ParentElement,
    StatefulInteractiveElement, Styled, Subscription, WeakEntity, Window, div, px,
};
use gpui_component::input::{InputEvent, InputState};
use naru::core::config;
use std::collections::{BTreeMap, HashMap};

/// Every action's chords as drafted, keyed by action id.
pub type Keymap = BTreeMap<String, Vec<String>>;

/// The actions in the order the page lists them: id, label, blurb. The chords
/// are `config::KEYMAP_ACTIONS`' (the web holds a twin of that table; this side
/// reads the one in core, and a test keeps the two id lists equal).
pub const SPECS: [(&str, &str, &str); 8] = [
    (
        "command-palette",
        "Command palette",
        "Jump to a project, a view, or create a task",
    ),
    (
        "focus-left",
        "Move focus left",
        "Spatial focus navigation, by what is on screen rather than tab order",
    ),
    ("focus-down", "Move focus down", "Spatial focus navigation"),
    ("focus-up", "Move focus up", "Spatial focus navigation"),
    (
        "focus-right",
        "Move focus right",
        "Spatial focus navigation",
    ),
    (
        "create-task",
        "Create task",
        "Opens the create-task form over whichever project view you are on",
    ),
    (
        "live-listen",
        "Live conversation: listen",
        "Opens and shuts the microphone during a live conversation",
    ),
    (
        "live-cancel",
        "Live conversation: discard and mute",
        "Drops what the microphone has heard but not yet sent and mutes it; again to listen",
    ),
];

/// The chords Naru ships for `action`.
pub fn defaults(action: &str) -> Vec<String> {
    config::KEYMAP_ACTIONS
        .iter()
        .find(|(a, _)| *a == action)
        .map(|(_, chords)| chords.iter().map(|c| c.to_string()).collect())
        .unwrap_or_default()
}

/// The shipped keymap — `DEFAULT_KEYMAP`.
pub fn default_keymap() -> Keymap {
    SPECS
        .iter()
        .map(|(id, _, _)| (id.to_string(), defaults(id)))
        .collect()
}

/// One action as the config reports it: the chords it overrides with (`None`
/// when the file says nothing) and the ones Naru ships.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub action: String,
    pub value: Option<Vec<String>>,
    pub default: Vec<String>,
}

/// Keys that are only ever a modifier: never the tail of a chord.
const MODIFIER_KEYS: [&str; 9] = [
    "Shift", "Control", "Meta", "Alt", "AltGraph", "CapsLock", "OS", "Mod", "Ctrl",
];

/// A parsed chord. `key` is the `KeyboardEvent.key` it ends in, lowercased
/// when it is a single character.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Parsed {
    pub modifier: bool,
    pub alt: bool,
    pub shift: bool,
    pub key: String,
}

/// A chord string parsed, or `None` when it is not one Naru can use
/// (`parseChord`, the mirror of `config::canonical_chord`).
pub fn parse_chord(chord: &str) -> Option<Parsed> {
    let trimmed = chord.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_whitespace) {
        return None;
    }
    let mut parts: Vec<&str> = trimmed.split('+').collect();
    let key = parts.pop()?;
    if key.is_empty()
        || MODIFIER_KEYS.contains(&key)
        || MODIFIER_KEYS.contains(&key.to_lowercase().as_str())
    {
        return None;
    }
    let mut parsed = Parsed {
        modifier: false,
        alt: false,
        shift: false,
        key: if key.chars().count() == 1 {
            key.to_lowercase()
        } else {
            key.to_string()
        },
    };
    for part in parts {
        let slot = match part.to_lowercase().as_str() {
            "mod" => &mut parsed.modifier,
            "alt" => &mut parsed.alt,
            "shift" => &mut parsed.shift,
            _ => return None,
        };
        if *slot {
            return None;
        }
        *slot = true;
    }
    Some(parsed)
}

/// The one spelling of a chord (`Mod+Alt+Shift+key`), or `None`. Two bindings
/// are the same iff their canonical forms are equal.
pub fn canonical_chord(chord: &str) -> Option<String> {
    let p = parse_chord(chord)?;
    let mut out: Vec<&str> = Vec::new();
    if p.modifier {
        out.push("Mod");
    }
    if p.alt {
        out.push("Alt");
    }
    if p.shift {
        out.push("Shift");
    }
    out.push(&p.key);
    Some(out.join("+"))
}

/// The `KeyboardEvent.key` a GPUI keystroke would be on the web, or `None`
/// for a bare modifier press. GPUI names a key by the unshifted key on the
/// cap (`left`, `/`), the web by what it types (`ArrowLeft`, `?` under
/// Shift); the typed character GPUI reports (`key_char`) is the web's `key`
/// whenever there is one (Option-S is `ß` in both), and a chord whose
/// character ⌘ swallowed falls back to a US-layout Shift.
pub fn web_key(k: &Keystroke) -> Option<String> {
    let named = match k.key.as_str() {
        "shift" | "control" | "alt" | "platform" | "function" | "capslock" => return None,
        "enter" => "Enter",
        "escape" => "Escape",
        "tab" => "Tab",
        "backspace" => "Backspace",
        "delete" => "Delete",
        "space" => " ",
        "left" => "ArrowLeft",
        "right" => "ArrowRight",
        "up" => "ArrowUp",
        "down" => "ArrowDown",
        "home" => "Home",
        "end" => "End",
        "pageup" => "PageUp",
        "pagedown" => "PageDown",
        "insert" => "Insert",
        _ => "",
    };
    if !named.is_empty() {
        return Some(named.to_string());
    }
    if let Some(n) = k.key.strip_prefix('f').and_then(|n| n.parse::<u8>().ok())
        && (1..=24).contains(&n)
    {
        return Some(format!("F{n}"));
    }
    if let Some(c) = k.key_char.as_deref()
        && c.chars().count() == 1
        && !c.chars().any(char::is_control)
    {
        return Some(c.to_string());
    }
    if k.key.chars().count() != 1 {
        return None;
    }
    Some(if k.modifiers.shift {
        shifted(&k.key)
    } else {
        k.key.clone()
    })
}

/// What Shift makes of a key on a US layout (a letter just upper-cases, which
/// a chord lowercases again).
fn shifted(key: &str) -> String {
    const PAIRS: [(&str, &str); 21] = [
        ("1", "!"),
        ("2", "@"),
        ("3", "#"),
        ("4", "$"),
        ("5", "%"),
        ("6", "^"),
        ("7", "&"),
        ("8", "*"),
        ("9", "("),
        ("0", ")"),
        ("-", "_"),
        ("=", "+"),
        ("[", "{"),
        ("]", "}"),
        ("\\", "|"),
        (";", ":"),
        ("'", "\""),
        (",", "<"),
        (".", ">"),
        ("/", "?"),
        ("`", "~"),
    ];
    PAIRS
        .iter()
        .find(|(k, _)| *k == key)
        .map_or_else(|| key.to_uppercase(), |(_, s)| s.to_string())
}

/// The keystroke as a canonical chord (`chordFromEvent`): `Mod` is ⌘ or Ctrl,
/// folded as the web does. `None` for a bare modifier.
pub fn chord_from_keystroke(k: &Keystroke) -> Option<String> {
    let key = web_key(k)?;
    let m = &k.modifiers;
    let mut out: Vec<String> = Vec::new();
    if m.platform || m.control {
        out.push("Mod".into());
    }
    if m.alt {
        out.push("Alt".into());
    }
    if m.shift {
        out.push("Shift".into());
    }
    out.push(if key.chars().count() == 1 {
        key.to_lowercase()
    } else {
        key
    });
    Some(out.join("+"))
}

/// A chord as the caps to draw, one string per key (`formatChord`): `Mod` is
/// `⌘/Ctrl`, the arrows are arrows.
pub fn format_chord(chord: &str) -> Vec<String> {
    let Some(p) = parse_chord(chord) else {
        return vec![chord.to_string()];
    };
    let mut caps = Vec::new();
    if p.modifier {
        caps.push("⌘/Ctrl".to_string());
    }
    if p.alt {
        caps.push("Alt".to_string());
    }
    if p.shift {
        caps.push("Shift".to_string());
    }
    caps.push(match p.key.as_str() {
        "ArrowLeft" => "←".to_string(),
        "ArrowRight" => "→".to_string(),
        "ArrowUp" => "↑".to_string(),
        "ArrowDown" => "↓".to_string(),
        " " => "Space".to_string(),
        "Escape" => "Esc".to_string(),
        k if k.chars().count() == 1 => k.to_uppercase(),
        k => k.to_string(),
    });
    caps
}

/// A chord as one readable string (`chordLabel`).
pub fn chord_label(chord: &str) -> String {
    format_chord(chord).join("+")
}

/// True when two chord lists are the same set of bindings, whatever their
/// spelling or order.
pub fn same_chords(a: &[String], b: &[String]) -> bool {
    let canon = |list: &[String]| {
        let mut c: Vec<String> = list
            .iter()
            .map(|c| canonical_chord(c).unwrap_or_else(|| "null".to_string()))
            .collect();
        c.sort();
        c.join(" ")
    };
    a.len() == b.len() && canon(a) == canon(b)
}

/// The keymap in force given what the config said (`resolveKeymap`): the
/// shipped one under every override Naru can use. One unusable entry (empty,
/// or with a chord that is none) costs that action its override and nothing
/// else.
pub fn resolve_keymap(rows: &[Row]) -> Keymap {
    let mut out = default_keymap();
    for row in rows {
        if !SPECS.iter().any(|(id, _, _)| *id == row.action) {
            continue;
        }
        let chords = row.value.clone().unwrap_or_default();
        if chords.is_empty() || chords.iter().any(|c| canonical_chord(c).is_none()) {
            continue;
        }
        out.insert(row.action.clone(), chords);
    }
    out
}

/// Every chord two or more actions would both answer to, in the order first
/// met (the actions' order): `(canonical chord, actions)`.
pub fn conflicts(keymap: &Keymap) -> Vec<(String, Vec<String>)> {
    let mut by_chord: Vec<(String, Vec<String>)> = Vec::new();
    for (id, _, _) in SPECS {
        for chord in keymap.get(id).map_or(&[][..], Vec::as_slice) {
            let Some(key) = canonical_chord(chord) else {
                continue;
            };
            match by_chord.iter_mut().find(|(k, _)| *k == key) {
                Some((_, actions)) => actions.push(id.to_string()),
                None => by_chord.push((key, vec![id.to_string()])),
            }
        }
    }
    by_chord.retain(|(_, actions)| actions.len() > 1);
    by_chord
}

/// The draft from the typed text of every action's box (a missing box is no
/// chords).
pub fn draft_from_texts(texts: &HashMap<String, String>) -> Keymap {
    SPECS
        .iter()
        .map(|(id, _, _)| {
            let chords = texts
                .get(*id)
                .map(|t| t.split_whitespace().map(String::from).collect())
                .unwrap_or_default();
            (id.to_string(), chords)
        })
        .collect()
}

fn chords_of<'a>(keymap: &'a Keymap, action: &str) -> &'a [String] {
    keymap.get(action).map_or(&[], Vec::as_slice)
}

/// True when `action` is drafted to something other than what Naru ships.
pub fn is_overridden(draft: &Keymap, action: &str) -> bool {
    !same_chords(chords_of(draft, action), &defaults(action))
}

/// True when anything drafted differs from what was last read.
pub fn is_dirty(rows: &[Row], draft: &Keymap) -> bool {
    let stored = resolve_keymap(rows);
    SPECS
        .iter()
        .any(|(id, _, _)| !same_chords(chords_of(draft, id), chords_of(&stored, id)))
}

/// True when nothing drafted would be refused: every action has at least one
/// chord, every chord is one, and none is bound twice.
pub fn is_savable(draft: &Keymap) -> bool {
    SPECS.iter().all(|(id, _, _)| {
        let chords = chords_of(draft, id);
        !chords.is_empty() && chords.iter().all(|c| canonical_chord(c).is_some())
    }) && conflicts(draft).is_empty()
}

/// The other actions `action` collides with, for the inline complaint.
pub fn conflicting_actions(draft: &Keymap, action: &str) -> Vec<String> {
    conflicts(draft)
        .into_iter()
        .filter(|(_, actions)| actions.iter().any(|a| a == action))
        .flat_map(|(_, actions)| actions.into_iter().filter(|a| a != action))
        .collect()
}

/// The chords typed for `action` that are not chords, for the inline
/// complaint (the web records a chord, so it cannot hold one).
pub fn invalid_chords(draft: &Keymap, action: &str) -> Vec<String> {
    chords_of(draft, action)
        .iter()
        .filter(|c| canonical_chord(c).is_none())
        .cloned()
        .collect()
}

/// The subset to save (`changedKeymap`): an action only when it changed, and
/// one drafted back to the shipped chords as `None`, the server's "remove this
/// key". Empty when nothing changed or the draft is not savable.
pub fn changed_keymap(rows: &[Row], draft: &Keymap) -> HashMap<String, Option<serde_json::Value>> {
    if !is_dirty(rows, draft) || !is_savable(draft) {
        return HashMap::new();
    }
    let stored = resolve_keymap(rows);
    let mut out = HashMap::new();
    for (id, _, _) in SPECS {
        let chords = chords_of(draft, id);
        if same_chords(chords, chords_of(&stored, id)) {
            continue;
        }
        out.insert(
            id.to_string(),
            if same_chords(chords, &defaults(id)) {
                None
            } else {
                // The canonical spelling, as a recorded chord is.
                Some(serde_json::json!(
                    chords
                        .iter()
                        .map(|c| canonical_chord(c).unwrap_or_else(|| c.clone()))
                        .collect::<Vec<_>>()
                ))
            },
        );
    }
    out
}

/// The Keyboard tab's state.
#[derive(Default)]
pub struct Keyboard {
    seq: u64,
    loaded: Option<Result<Vec<Row>, String>>,
    inputs: Vec<(String, Entity<InputState>)>,
    status: Save,
    /// The action being recorded and the hook that is reading the keys; the
    /// hook goes when this does.
    recording: Option<(String, Subscription)>,
    _subs: Vec<Subscription>,
}

impl Keyboard {
    pub fn loaded(&self) -> bool {
        matches!(self.loaded, Some(Ok(_)))
    }
    pub fn status(&self) -> &Save {
        &self.status
    }
    /// What the box of `action` holds.
    pub fn text(&self, action: &str, cx: &App) -> Option<String> {
        let (_, input) = self.inputs.iter().find(|(a, _)| a == action)?;
        Some(input.read(cx).value().to_string())
    }
    /// Ends a recording, dropping the hook that reads the keys.
    pub(crate) fn end_recording(&mut self) {
        self.recording = None;
    }
    /// The action waiting for a keystroke.
    pub fn recording(&self) -> Option<&str> {
        self.recording.as_ref().map(|(a, _)| a.as_str())
    }

    fn texts(&self, cx: &App) -> HashMap<String, String> {
        self.inputs
            .iter()
            .map(|(a, i)| (a.clone(), i.read(cx).value().to_string()))
            .collect()
    }

    fn draft(&self, cx: &App) -> Keymap {
        draft_from_texts(&self.texts(cx))
    }

    fn dirty(&self, cx: &App) -> bool {
        match &self.loaded {
            Some(Ok(rows)) => is_dirty(rows, &self.draft(cx)),
            _ => false,
        }
    }
}

fn read_rows() -> Result<Vec<Row>, String> {
    Ok(config::keymap()?
        .actions
        .into_iter()
        .map(|a| Row {
            action: a.action,
            value: a.value,
            default: a.default,
        })
        .collect())
}

impl Main {
    pub(crate) fn load_keyboard(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.prefs.keyboard.seq += 1;
        let seq = self.prefs.keyboard.seq;
        let read = self.config_call(|_| read_rows());
        cx.spawn_in(window, async move |this, cx| {
            let read = read.await;
            this.update_in(cx, |this, window, cx| {
                this.keyboard_read(seq, read, None, window, cx)
            })
            .ok();
        })
        .detach();
    }

    fn keyboard_read(
        &mut self,
        seq: u64,
        read: Result<Vec<Row>, String>,
        // What the boxes held when a save started: only a box still holding
        // that is re-seeded from what landed.
        snapshot: Option<HashMap<String, String>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.prefs.keyboard.seq != seq {
            return;
        }
        match read {
            Err(e) => match self.prefs.keyboard.loaded {
                Some(Ok(_)) => eprintln!("naru-desktop: keymap reload failed: {e}"),
                _ => self.prefs.keyboard.loaded = Some(Err(e)),
            },
            Ok(rows) => {
                let clean = !self.prefs.keyboard.dirty(cx);
                let stored = resolve_keymap(&rows);
                if self.prefs.keyboard.inputs.is_empty() {
                    let mut subs = Vec::new();
                    let mut inputs = Vec::new();
                    for (id, _, _) in SPECS {
                        let input = cx.new(|cx| {
                            InputState::new(window, cx).default_value(stored[id].join(" "))
                        });
                        subs.push(cx.subscribe(&input, |this, _, e: &InputEvent, cx| {
                            if matches!(e, InputEvent::Change)
                                && this.prefs.keyboard.status == Save::Saved
                            {
                                this.prefs.keyboard.status = Save::Idle;
                            }
                            cx.notify();
                        }));
                        inputs.push((id.to_string(), input));
                    }
                    self.prefs.keyboard.inputs = inputs;
                    self.prefs.keyboard._subs = subs;
                } else {
                    for (id, input) in &self.prefs.keyboard.inputs {
                        let reseed = match &snapshot {
                            Some(s) => s.get(id) == Some(&input.read(cx).value().to_string()),
                            None => clean,
                        };
                        if !reseed {
                            continue;
                        }
                        let text = stored[id].join(" ");
                        input.update(cx, |i, cx| i.set_value(text, window, cx));
                    }
                }
                self.prefs.keyboard.loaded = Some(Ok(rows));
            }
        }
        cx.notify();
    }

    /// Saves what `changedKeymap` would send, then re-seeds from what landed.
    pub(crate) fn save_keyboard(&mut self, window: &Window, cx: &mut Context<Self>) {
        let k = &self.prefs.keyboard;
        let Some(Ok(rows)) = &k.loaded else {
            return;
        };
        let snapshot = k.texts(cx);
        let changed = changed_keymap(rows, &k.draft(cx));
        if changed.is_empty() || k.status == Save::Saving {
            return;
        }
        self.prefs.keyboard.status = Save::Saving;
        self.prefs.keyboard.seq += 1;
        let seq = self.prefs.keyboard.seq;
        let write = self.config_call(move |_| {
            config::save_keymap(&changed).map_err(save_error)?;
            read_rows()
        });
        cx.spawn_in(window, async move |this, cx| {
            let written = write.await;
            this.update_in(cx, |this, window, cx| match written {
                Ok(fresh) => {
                    this.prefs.keyboard.status = Save::Saved;
                    this.keyboard_read(seq, Ok(fresh), Some(snapshot), window, cx);
                }
                Err(e) => {
                    this.prefs.keyboard.status = Save::Failed(e);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// `change` / `cancel` on `action`: starts recording it (ending any other
    /// recording), or stops when it is the one being recorded.
    pub(crate) fn toggle_recording(&mut self, action: &str, cx: &mut Context<Self>) {
        let k = &mut self.prefs.keyboard;
        if k.recording() == Some(action) {
            k.recording = None;
        } else {
            let main = cx.entity().downgrade();
            let hook = cx.intercept_keystrokes(move |e, window, cx| {
                let taken = main
                    .update(cx, |m, cx| m.record_keystroke(&e.keystroke, window, cx))
                    .unwrap_or(false);
                if taken {
                    cx.stop_propagation();
                }
            });
            k.recording = Some((action.to_string(), hook));
            if k.status == Save::Saved {
                k.status = Save::Idle;
            }
        }
        cx.notify();
    }

    /// One keystroke while recording; true when it was taken (so no binding
    /// or field sees it). Escape cancels, a bare modifier keeps waiting, any
    /// other key becomes the action's one chord. Off the Keyboard tab the
    /// recording just ends.
    pub(crate) fn record_keystroke(
        &mut self,
        keystroke: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(action) = self.prefs.keyboard.recording().map(str::to_string) else {
            return false;
        };
        if self.prefs_tab() != Some("keyboard") {
            self.prefs.keyboard.recording = None;
            cx.notify();
            return false;
        }
        if keystroke.key == "escape" {
            self.prefs.keyboard.recording = None;
        } else if let Some(chord) = chord_from_keystroke(keystroke) {
            self.prefs.keyboard.recording = None;
            if let Some((_, input)) = self
                .prefs
                .keyboard
                .inputs
                .iter()
                .find(|(a, _)| *a == action)
            {
                input.update(cx, |i, cx| i.set_value(chord, window, cx));
            }
        } else {
            return true;
        }
        cx.notify();
        true
    }

    /// Puts the box of `action` (or of every action) back to the shipped
    /// chords; nothing is saved until Save.
    fn reset_keyboard(
        &mut self,
        action: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if action.is_none() {
            self.prefs.keyboard.recording = None;
        }
        for (id, input) in &self.prefs.keyboard.inputs {
            if action.is_none_or(|a| a == id) {
                let text = defaults(id).join(" ");
                input.update(cx, |i, cx| i.set_value(text, window, cx));
            }
        }
    }
}

pub fn render(main: &WeakEntity<Main>, prefs: &super::Prefs, cx: &App) -> AnyElement {
    let k = &prefs.keyboard;
    let title = heading_h("Keyboard shortcuts", cx);
    let rows = match &k.loaded {
        Some(Ok(rows)) if !k.inputs.is_empty() => rows,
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
                .child(unloaded("prefs-keys", error, cx))
                .into_any_element();
        }
    };
    let draft = k.draft(cx);
    let dirty = is_dirty(rows, &draft);
    let savable = is_savable(&draft);
    let name_of = |id: &str| {
        SPECS
            .iter()
            .find(|(a, _, _)| *a == id)
            .map_or(id.to_string(), |(_, l, _)| l.to_string())
    };
    let list = SPECS.iter().filter_map(|&(id, text, blurb)| {
        let input = &k.inputs.iter().find(|(a, _)| a == id)?.1;
        let chords = chords_of(&draft, id);
        let clash = conflicting_actions(&draft, id);
        let bad = invalid_chords(&draft, id);
        let shown = chords
            .iter()
            .map(|c| chord_label(c))
            .collect::<Vec<_>>()
            .join(" or ");
        let overridden = is_overridden(&draft, id);
        let recording = k.recording() == Some(id);
        let reset = main.clone();
        let record = main.clone();
        let error = if !bad.is_empty() {
            Some(format!("not a chord: {}", bad.join(", ")))
        } else if chords.is_empty() {
            Some("needs at least one chord".to_string())
        } else if !clash.is_empty() {
            Some(format!(
                "also bound to {} — one chord belongs to one action",
                clash
                    .iter()
                    .map(|a| name_of(a))
                    .collect::<Vec<_>>()
                    .join(", ")
            ))
        } else {
            None
        };
        Some(
            // The hooks' `.settings-command` card: borderless `--surface`.
            crate::cc::filled(div(), crate::theme::palette(cx).surface)
                .mt(crate::theme::tokens::SPACE_1)
                .p(crate::theme::tokens::SPACE_0_75)
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .items_baseline()
                        .child(
                            div()
                                .font_weight(crate::theme::tokens::WEIGHT_HEADING)
                                .child(text),
                        )
                        .child(muted(id, cx)),
                )
                .child(muted(blurb, cx))
                .child(if recording {
                    label(
                        &format!("prefs-key-{id}-chords"),
                        "press a chord — Escape cancels".to_string(),
                    )
                    .text_color(crate::theme::palette(cx).amber)
                } else {
                    label(&format!("prefs-key-{id}-chords"), shown)
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(div().w(px(280.)).child(line_input(
                            &format!("prefs-key-{id}"),
                            text,
                            input,
                        )))
                        .child(
                            button(
                                format!("prefs-key-{id}-record"),
                                if recording { "cancel" } else { "change" },
                                false,
                                true,
                                cx,
                            )
                            .on_click(move |_, _, cx| {
                                record.update(cx, |m, cx| m.toggle_recording(id, cx)).ok();
                            }),
                        )
                        .child(
                            button(
                                format!("prefs-key-{id}-reset"),
                                "reset",
                                false,
                                overridden,
                                cx,
                            )
                            .on_click(move |_, window, cx| {
                                reset
                                    .update(cx, |m, cx| m.reset_keyboard(Some(id), window, cx))
                                    .ok();
                            }),
                        ),
                )
                .when_some(error, |d, e| {
                    d.child(error_label(&format!("prefs-key-{id}-error"), e, cx))
                }),
        )
    });
    let (save, all) = (main.clone(), main.clone());
    div()
        .flex()
        .flex_col()
        .gap_2()
        .child(title)
        .child(muted(
            "The shortcuts that work anywhere in the web UI. Press change and then the \
             keys to record a chord (Escape cancels), or type each chord as text, \
             several separated by spaces: Mod+Shift+P Mod+K. Mod is ⌘ or Ctrl, one \
             modifier, so a keymap means the same thing on either platform; the other \
             modifiers are Alt and Shift; the last part is a key name such as ArrowLeft, \
             Enter, / or a. Shortcuts without a modifier stand down while you are typing \
             in a field.",
            cx,
        ))
        .children(list)
        .child(
            div()
                .flex()
                .items_start()
                .gap_2()
                .child(save_row(
                    "prefs-keys",
                    "save shortcuts",
                    dirty && savable,
                    dirty && savable,
                    &k.status,
                    cx,
                    move |window, cx| {
                        save.update(cx, |m, cx| m.save_keyboard(window, cx)).ok();
                    },
                ))
                .child(
                    button(
                        "prefs-keys-reset-all".to_string(),
                        "reset all",
                        false,
                        true,
                        cx,
                    )
                    .on_click(move |_, window, cx| {
                        all.update(cx, |m, cx| m.reset_keyboard(None, window, cx))
                            .ok();
                    }),
                ),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keymap(rows: &[(&str, &[&str])]) -> Keymap {
        let mut k = default_keymap();
        for (a, chords) in rows {
            k.insert(
                a.to_string(),
                chords.iter().map(|c| c.to_string()).collect(),
            );
        }
        k
    }

    fn row(action: &str, value: Option<&[&str]>) -> Row {
        Row {
            action: action.to_string(),
            value: value.map(|v| v.iter().map(|c| c.to_string()).collect()),
            default: defaults(action),
        }
    }

    #[test]
    fn the_action_table_is_core_s() {
        let core: Vec<&str> = config::KEYMAP_ACTIONS.iter().map(|(a, _)| *a).collect();
        let ours: Vec<&str> = SPECS.iter().map(|(a, _, _)| *a).collect();
        assert_eq!(core, ours);
        assert_eq!(defaults("command-palette"), ["Mod+Shift+P", "Mod+K"]);
        assert_eq!(defaults("focus-left"), ["h", "ArrowLeft"]);
    }

    #[test]
    fn a_chord_has_one_canonical_spelling() {
        let c = |s| canonical_chord(s);
        assert_eq!(c("Mod+Shift+P").as_deref(), Some("Mod+Shift+p"));
        assert_eq!(c("shift+mod+p").as_deref(), Some("Mod+Shift+p"));
        assert_eq!(c("alt+MOD+ArrowLeft").as_deref(), Some("Mod+Alt+ArrowLeft"));
        assert_eq!(c("a").as_deref(), Some("a"));
        assert_eq!(c("A").as_deref(), Some("a"));
        assert_eq!(c("Escape").as_deref(), Some("Escape"));
        assert_eq!(c("Mod+/").as_deref(), Some("Mod+/"));
        assert_eq!(c("Mod+,").as_deref(), Some("Mod+,"));
        // Not chords.
        for bad in [
            "",
            " ",
            "Mod+",
            "Mod",
            "Shift",
            "Ctrl+a",
            "Mod+Mod+a",
            "Mod+Shift+Shift+a",
            "Hyper+a",
            "a b",
            "Mod+P ",
        ] {
            let expect = if bad == "Mod+P " { Some("Mod+p") } else { None };
            assert_eq!(c(bad).as_deref(), expect, "{bad:?}");
        }
    }

    #[test]
    fn chords_are_drawn_as_caps() {
        assert_eq!(format_chord("Mod+Shift+P"), ["⌘/Ctrl", "Shift", "P"]);
        assert_eq!(chord_label("h"), "H");
        assert_eq!(chord_label("ArrowLeft"), "←");
        assert_eq!(chord_label("Escape"), "Esc");
        assert_eq!(chord_label("Mod+Enter"), "⌘/Ctrl+Enter");
        assert_eq!(format_chord("bogus chord"), ["bogus chord"]);
    }

    #[test]
    fn two_lists_are_the_same_set_whatever_the_spelling_or_order() {
        let v = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(same_chords(
            &v(&["Mod+K", "Mod+Shift+P"]),
            &v(&["shift+mod+p", "mod+k"])
        ));
        assert!(!same_chords(&v(&["a"]), &v(&["a", "b"])));
        assert!(!same_chords(&v(&["a"]), &v(&["b"])));
    }

    #[test]
    fn the_resolved_keymap_is_the_shipped_one_under_the_usable_overrides() {
        assert_eq!(resolve_keymap(&[]), default_keymap());
        let rows = [
            row("create-task", Some(&["Mod+Shift+N"])),
            // Unusable: dropped alone.
            row("focus-left", Some(&["Mod+"])),
            row("focus-up", Some(&[])),
            row("focus-down", None),
            row("not-an-action", Some(&["x"])),
        ];
        let k = resolve_keymap(&rows);
        assert_eq!(k["create-task"], ["Mod+Shift+N"]);
        assert_eq!(k["focus-left"], ["h", "ArrowLeft"]);
        assert_eq!(k["focus-up"], ["k", "ArrowUp"]);
        assert!(!k.contains_key("not-an-action"));
    }

    #[test]
    fn a_collision_names_every_action_on_the_chord() {
        assert!(conflicts(&default_keymap()).is_empty());
        let k = keymap(&[("create-task", &["h"]), ("live-cancel", &["MOD+k"])]);
        assert_eq!(
            conflicts(&k),
            [
                (
                    "Mod+k".to_string(),
                    vec!["command-palette".to_string(), "live-cancel".to_string()]
                ),
                (
                    "h".to_string(),
                    vec!["focus-left".to_string(), "create-task".to_string()]
                ),
            ]
        );
        assert_eq!(conflicting_actions(&k, "create-task"), ["focus-left"]);
        assert_eq!(conflicting_actions(&k, "focus-left"), ["create-task"]);
        assert!(conflicting_actions(&k, "focus-up").is_empty());
        assert!(!is_savable(&k));
    }

    #[test]
    fn a_draft_is_savable_when_every_action_has_chords_and_none_clash() {
        assert!(is_savable(&default_keymap()));
        assert!(!is_savable(&keymap(&[("create-task", &[])])));
        assert!(!is_savable(&keymap(&[("create-task", &["Mod+"])])));
        assert!(is_savable(&keymap(&[("create-task", &["Mod+Shift+N"])])));
        assert_eq!(
            invalid_chords(&keymap(&[("create-task", &["Mod+", "x"])]), "create-task"),
            ["Mod+"]
        );
    }

    #[test]
    fn the_typed_text_is_the_draft() {
        let texts = HashMap::from([
            (
                "command-palette".to_string(),
                "  Mod+K   Mod+, ".to_string(),
            ),
            ("create-task".to_string(), "".to_string()),
        ]);
        let k = draft_from_texts(&texts);
        assert_eq!(k["command-palette"], ["Mod+K", "Mod+,"]);
        assert!(k["create-task"].is_empty());
        // A box that is missing is no chords.
        assert!(k["focus-up"].is_empty());
    }

    #[test]
    fn only_changed_actions_are_sent_and_a_default_is_null() {
        let rows = [row("create-task", Some(&["Mod+Shift+N"]))];
        // Nothing changed against what is stored.
        assert!(changed_keymap(&rows, &resolve_keymap(&rows)).is_empty());
        // One rebound, one put back to the shipped chords (null), the rest left alone.
        let mut draft = resolve_keymap(&rows);
        draft.insert("live-listen".to_string(), vec!["alt+mod+l".to_string()]);
        draft.insert("create-task".to_string(), vec!["a".to_string()]);
        assert_eq!(
            changed_keymap(&rows, &draft),
            HashMap::from([
                (
                    "live-listen".to_string(),
                    Some(serde_json::json!(["Mod+Alt+l"]))
                ),
                ("create-task".to_string(), None),
            ])
        );
        // A re-spelling of what is stored is no change.
        let mut respelled = resolve_keymap(&rows);
        respelled.insert("create-task".to_string(), vec!["shift+mod+n".to_string()]);
        assert!(!is_dirty(&rows, &respelled));
        // Nothing is sent from a draft the server would refuse.
        let clash = keymap(&[("create-task", &["h"])]);
        assert!(is_dirty(&[], &clash));
        assert!(changed_keymap(&[], &clash).is_empty());
    }

    #[test]
    fn overridden_means_not_the_shipped_chords() {
        assert!(!is_overridden(&default_keymap(), "focus-left"));
        assert!(!is_overridden(
            &keymap(&[("focus-left", &["ArrowLeft", "H"])]),
            "focus-left"
        ));
        assert!(is_overridden(
            &keymap(&[("focus-left", &["h"])]),
            "focus-left"
        ));
    }

    fn ks(s: &'static str) -> Keystroke {
        Keystroke::parse(s).unwrap()
    }

    #[test]
    fn a_keystroke_is_the_web_chord() {
        let c = |s: &'static str| chord_from_keystroke(&ks(s));
        assert_eq!(c("cmd-shift-p").as_deref(), Some("Mod+Shift+p"));
        assert_eq!(c("ctrl-k").as_deref(), Some("Mod+k"));
        assert_eq!(c("cmd-alt-left").as_deref(), Some("Mod+Alt+ArrowLeft"));
        assert_eq!(c("h").as_deref(), Some("h"));
        assert_eq!(c("enter").as_deref(), Some("Enter"));
        assert_eq!(c("pagedown").as_deref(), Some("PageDown"));
        assert_eq!(c("f5").as_deref(), Some("F5"));
        assert_eq!(c("cmd-/").as_deref(), Some("Mod+/"));
        assert_eq!(c("cmd-shift-/").as_deref(), Some("Mod+Shift+?"));
        assert_eq!(c("cmd-,").as_deref(), Some("Mod+,"));
        // A bare modifier is how a chord starts, not a chord.
        for bare in ["shift", "control", "alt", "platform", "function"] {
            let k = Keystroke {
                key: bare.into(),
                ..Default::default()
            };
            assert_eq!(chord_from_keystroke(&k), None, "{bare}");
        }
        // The typed character is the key, as on the web: Option-S types ß.
        let k = Keystroke {
            key: "s".into(),
            key_char: Some("ß".into()),
            modifiers: gpui::Modifiers {
                alt: true,
                ..Default::default()
            },
        };
        assert_eq!(chord_from_keystroke(&k).as_deref(), Some("Alt+ß"));
        // Every recorded chord is one the grammar accepts and keeps as is.
        for s in [
            "cmd-shift-p",
            "alt-up",
            "cmd-enter",
            "escape",
            "cmd-shift-1",
        ] {
            let chord = c(s).unwrap();
            assert_eq!(
                canonical_chord(&chord).as_deref(),
                Some(chord.as_str()),
                "{s}"
            );
        }
    }
}
