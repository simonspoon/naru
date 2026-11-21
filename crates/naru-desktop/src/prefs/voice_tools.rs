//! The Speech section's voice tools (task 2963): the voice **test** (naru-audio
//! speaking a sample in the drafted voice), **adding a cloned voice**,
//! **exporting and importing** one as a `naru-voice` file, and the **voice
//! design** panel. The web page is `SettingsView.tsx`'s `SpeechSection` and
//! `VoiceDesignPanel`; the rules are ports of `voiceClone.ts`,
//! `voiceDesign.ts`, `voiceExport.ts` and `speechDraft.ts`'s `effectiveModel`,
//! `capsFor` and `sampleButton`, unit tested below.
//!
//! Every action calls what the matching `api.rs` handler calls, not serve:
//! `speech::start` (`GET /api/config/speech/preview`), `speech::add_voice`
//! (`POST /api/config/speech/voices`), `speech::export_voice`
//! (`GET /api/config/speech/voices/{name}`), `speech::design_info` and
//! `speech::design` (`/api/config/speech/design`), and `config::speech` for
//! the voice list of the drafted model. Playback is `voice_audio.rs`, to the
//! output device under the device rule (`BlackHole 2ch` in a debug build).
//!
//! The web's file pickers are a path box and a **choose…** button (the native
//! file dialog) each; **export** is the browser's download: the file lands in
//! the downloads folder (`~/Downloads`, or `NARU_DOWNLOADS_DIR`) as
//! `<voice>.naru-voice.json`, never over a file already there. The drafted
//! speed is not applied to the test or the takes (`voice_audio.rs`).
//!
//! Everything follows the **drafted** model (the Model box, not the saved
//! one): its voice list and cloned voices, the model the clone, import and
//! design actions work with ([`effective_model`]: the box, else naru-audio's
//! own default) and whether the clone form and the design panel are offered at
//! all (that model's capabilities).

use super::form::Which;
use super::voice::{model_error, voice_error, voice_for_model};
use super::voice_audio::{self, Event, Open, OutFactory};
use super::{Prefs, button, error_label, label, line_input, muted, textarea};
use crate::Main;
use base64::Engine as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, IntoElement, ParentElement,
    PathPromptOptions, StatefulInteractiveElement, Styled, Subscription, WeakEntity, Window, div,
    px,
};
use gpui_component::ActiveTheme;
use gpui_component::input::{InputEvent, InputState, TextareaState};
use naru::core::{LIVE_AUDIO_MAX, config, speech};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

// --- the drafted model's capabilities (speechDraft.ts) -----------------------------

/// One text-to-speech model's capabilities (`SpeechModelCaps`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Caps {
    pub model: String,
    pub default: bool,
    pub clone: bool,
    pub clone_requires_transcript: bool,
    pub design: bool,
}

/// The model the clone form, the design panel and export / import work with:
/// the drafted one, or naru-audio's own default when the box is blank (never
/// the daemon's whatever it happens to be).
pub fn effective_model(draft: &str, caps: &[Caps]) -> String {
    let drafted = draft.trim();
    if !drafted.is_empty() {
        return drafted.to_string();
    }
    caps.iter()
        .find(|m| m.default)
        .map(|m| m.model.clone())
        .unwrap_or_default()
}

/// `caps`' entry for `model`, `None` when it is not (yet) known.
pub fn caps_for<'a>(model: &str, caps: &'a [Caps]) -> Option<&'a Caps> {
    caps.iter().find(|m| m.model == model)
}

/// What the **test** button reads: `(label, title)` for not sampling,
/// synthesising and playing.
pub fn sample_button(sampling: bool, playing: bool) -> (&'static str, &'static str) {
    match (sampling, playing) {
        (false, _) => ("test", "hear a sentence in this voice"),
        (true, true) => ("stop", "stop the sample"),
        (true, false) => ("synthesising…", "stop synthesising this sample"),
    }
}

/// What a failed sample shows: the server's own sentence when it gave one.
pub fn sample_failure(message: Option<&str>) -> String {
    match message.map(str::trim) {
        Some(m) if !m.is_empty() => m.to_string(),
        _ => "could not play a sample in this voice".to_string(),
    }
}

// --- cloning (voiceClone.ts) -----------------------------------------------------

/// The complaint about a cloned voice's name: the voice rule
/// (`core::speech::is_voice_name`), since a looser name would be added and then
/// never offered. Blank is not shown as an error.
pub fn name_error(name: &str) -> Option<String> {
    voice_error(name)
}

/// Whether the clone form can be sent: a good name, a clip and, only when the
/// model's manifest needs one, a transcript.
pub fn clone_ready(name: &str, text: &str, has_clip: bool, requires_transcript: bool) -> bool {
    !name.trim().is_empty()
        && name_error(name).is_none()
        && (!requires_transcript || !text.trim().is_empty())
        && has_clip
}

/// The line shown once a voice is added. Cloned voices are listed only by a
/// cloning model, so `voices` (the refetched list for the drafted model)
/// decides whether it can be picked now or which model to pick first.
pub fn added_note(voice: &str, models: &[String], voices: &[String]) -> String {
    if voices.iter().any(|v| v == voice) {
        format!("Added “{voice}” — pick it in the voice list above and save.")
    } else if !models.is_empty() {
        format!(
            "Added “{voice}”. Only a cloning model lists it: {} — pick one as the model above \
             to use it.",
            models.join(", ")
        )
    } else {
        format!("Added “{voice}”, but naru-audio lists it under none of its models.")
    }
}

// --- designing (voiceDesign.ts) -----------------------------------------------------

/// The longest description the server takes (`speech::DESIGN_INSTRUCTIONS_MAX`).
pub const DESCRIPTION_MAX: usize = 500;

/// Whether the design panel is offered: only a model that can both design a
/// voice and clone one (the kept take is saved by cloning it onto the same
/// model). Unknown capabilities offer nothing rather than guess.
pub fn can_design_voice(caps: Option<&Caps>) -> bool {
    caps.is_some_and(|c| c.design && c.clone)
}

/// The request in flight in the design panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Busy {
    Sample,
    Reference,
    Save,
}

/// Where the design panel is. `auditioned` is the description the take on hand
/// was made from and `kept` the one the reference clip was read in, each `None`
/// until that step has succeeded.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DesignState {
    pub description: String,
    pub auditioned: Option<String>,
    pub kept: Option<String>,
    pub busy: Option<Busy>,
}

/// The complaint about the description (counted in code points, as the server
/// counts characters); blank is not an error, just nothing to audition yet.
pub fn description_error(description: &str) -> Option<String> {
    let length = description.trim().chars().count();
    (length > DESCRIPTION_MAX)
        .then(|| format!("longer than {DESCRIPTION_MAX} characters ({length})"))
}

fn describable(description: &str) -> bool {
    !description.trim().is_empty() && description_error(description).is_none()
}

/// Whether audition can be pressed: a usable description, idle.
pub fn can_audition(s: &DesignState) -> bool {
    s.busy.is_none() && describable(&s.description)
}

/// "regenerate" when the take on hand is of the description as it now reads
/// (another take of the same voice), "audition" otherwise.
pub fn audition_label(s: &DesignState) -> &'static str {
    match &s.auditioned {
        Some(a) if a == s.description.trim() => "regenerate",
        _ => "audition",
    }
}

/// Whether keep can be pressed: the take on hand is of the description as it
/// now reads, so what is kept is the voice that was heard.
pub fn can_keep(s: &DesignState) -> bool {
    s.busy.is_none() && s.auditioned.as_deref() == Some(s.description.trim())
}

/// Whether the reference clip can be re-rolled: one exists, idle.
pub fn can_reroll(s: &DesignState) -> bool {
    s.busy.is_none() && s.kept.is_some()
}

/// Whether the kept clip can be saved as `name`.
pub fn can_save(s: &DesignState, name: &str) -> bool {
    s.busy.is_none() && s.kept.is_some() && !name.trim().is_empty() && name_error(name).is_none()
}

// --- exporting and importing (voiceExport.ts) ----------------------------------------------

/// The `format` tag every voice file carries (`speech::VOICE_EXPORT_FORMAT`).
pub const VOICE_FORMAT: &str = "naru-voice";
/// The one file version this build reads and writes.
pub const VOICE_VERSION: u32 = 1;

/// A cloned voice as one file (`VoiceExport`); the key order is the web's.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VoiceFile {
    pub format: String,
    pub version: u32,
    pub name: String,
    pub text: String,
    pub wav_base64: String,
    pub model: Option<String>,
}

/// The downloaded file's name: `<voice>.naru-voice.json`.
pub fn export_filename(name: &str) -> String {
    let safe: String = name
        .chars()
        .map(|c| {
            if "/\\:*?\"<>|".contains(c) || (c as u32) < 0x20 {
                '-'
            } else {
                c
            }
        })
        .collect();
    format!("{safe}.{VOICE_FORMAT}.json")
}

/// The file's text as downloaded: pretty-printed, one final newline.
pub fn export_text(file: &VoiceFile) -> String {
    format!(
        "{}\n",
        serde_json::to_string_pretty(file).unwrap_or_default()
    )
}

/// Standard base64, padded (what the daemon writes for `ref.wav`).
fn is_base64(s: &str) -> bool {
    let b = s.as_bytes();
    if b.is_empty() || !b.len().is_multiple_of(4) {
        return false;
    }
    let pad = b.iter().rev().take_while(|&&c| c == b'=').count();
    pad <= 2
        && b[..b.len() - pad]
            .iter()
            .all(|&c| c.is_ascii_alphanumeric() || c == b'+' || c == b'/')
}

/// Parses and checks a voice file's text. The name comes back trimmed, since
/// import sends it trimmed; unknown extra keys are ignored. Only catches what a
/// client usefully can before the round trip.
pub fn parse_voice_file(text: &str) -> Result<VoiceFile, String> {
    let data: serde_json::Value =
        serde_json::from_str(text).map_err(|_| "That file is not valid JSON.".to_string())?;
    let Some(d) = data.as_object() else {
        return Err("That file is not a Naru voice file.".to_string());
    };
    if d.get("format").and_then(|v| v.as_str()) != Some(VOICE_FORMAT) {
        return Err("That file is not a Naru voice file (no \"format\": \"naru-voice\").".into());
    }
    // `version` is a whole number.
    let version = match d.get("version") {
        Some(v) if v.is_i64() || v.is_u64() => v.as_i64().unwrap_or(i64::MAX),
        Some(v) if v.as_f64().is_some_and(|f| f.fract() == 0.0) => v.as_f64().unwrap_or(0.0) as i64,
        _ => return Err("That voice file has no version.".to_string()),
    };
    if version != i64::from(VOICE_VERSION) {
        return Err(if version > i64::from(VOICE_VERSION) {
            format!(
                "That voice file is version {version}, from a newer Naru; this one reads \
                 version {VOICE_VERSION}."
            )
        } else {
            format!(
                "That voice file is version {version}; this Naru reads version {VOICE_VERSION}."
            )
        });
    }
    let Some(name) = d.get("name").and_then(|v| v.as_str()) else {
        return Err("That voice file has no \"name\".".to_string());
    };
    // A blank transcript is not structural: whether one is required depends on
    // the model it is imported to.
    let Some(text) = d.get("text").and_then(|v| v.as_str()) else {
        return Err("That voice file has no transcript (\"text\").".to_string());
    };
    let wav = d.get("wav_base64").and_then(|v| v.as_str()).unwrap_or("");
    if !is_base64(wav) {
        return Err("That voice file has no clip (\"wav_base64\" is not base64).".to_string());
    }
    let model = d
        .get("model")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .map(String::from);
    Ok(VoiceFile {
        format: VOICE_FORMAT.to_string(),
        version: VOICE_VERSION,
        name: name.trim().to_string(),
        text: text.to_string(),
        wav_base64: wav.to_string(),
        model,
    })
}

/// The complaint about importing `voice` onto `current`, `None` when there is
/// none. A file with no recorded model is always compatible; one recorded for
/// another model is refused naming both; an unresolved current model cannot be
/// checked against, so nothing is refused.
pub fn import_model_error(voice: &VoiceFile, current: &str) -> Option<String> {
    let file_model = voice.model.as_deref()?;
    let current = current.trim();
    if current.is_empty() || file_model == current {
        return None;
    }
    Some(format!(
        "This voice was cloned for \"{file_model}\", not the drafted model \"{current}\". \
         Pick \"{file_model}\" as the model above, or export it again from there."
    ))
}

/// Whether a read file can be imported as `name`.
pub fn import_ready(
    voice: Option<&VoiceFile>,
    name: &str,
    current_model: &str,
    requires_transcript: bool,
) -> bool {
    voice.is_some_and(|v| {
        !name.trim().is_empty()
            && name_error(name).is_none()
            && import_model_error(v, current_model).is_none()
            && (!requires_transcript || !v.text.trim().is_empty())
    })
}

/// The folder an export lands in: `NARU_DOWNLOADS_DIR`, else `~/Downloads`.
pub fn export_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("NARU_DOWNLOADS_DIR").filter(|d| !d.is_empty()) {
        return PathBuf::from(d);
    }
    std::env::var_os("HOME")
        .map(|h| Path::new(&h).join("Downloads"))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Writes `text` to `dir/<file>`, or `dir/<stem> (n).<ext>` for the first free
/// `n`: an export never overwrites, as a browser's download does not. The file
/// is created exclusively, so a name taken in the meantime moves on to the next.
pub fn write_unique(dir: &Path, name: &str, text: &str) -> std::io::Result<PathBuf> {
    use std::io::Write as _;
    let (stem, ext) = match name.split_once('.') {
        Some((s, e)) => (s, format!(".{e}")),
        None => (name, String::new()),
    };
    for n in 0u32.. {
        let path = if n == 0 {
            dir.join(name)
        } else {
            dir.join(format!("{stem} ({n}){ext}"))
        };
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(mut f) => {
                f.write_all(text.as_bytes())?;
                return Ok(path);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    unreachable!()
}

// --- the daemon's answers as sentences -----------------------------------------------

fn add_error(e: speech::AddVoiceError) -> String {
    match e {
        speech::AddVoiceError::Conflict(m) => format!("conflict: {m}"),
        speech::AddVoiceError::Validation(m) => format!("validation: {m}"),
        speech::AddVoiceError::Unavailable(m) => format!("unavailable: {m}"),
    }
}

fn export_error(e: speech::ExportVoiceError) -> String {
    match e {
        speech::ExportVoiceError::Conflict(m) => format!("conflict: {m}"),
        speech::ExportVoiceError::Validation(m) => format!("validation: {m}"),
        speech::ExportVoiceError::NotFound(m) => format!("not_found: {m}"),
        speech::ExportVoiceError::Unavailable(m) => format!("unavailable: {m}"),
    }
}

/// What a read of the drafted model's voices, capabilities and design offer
/// found.
struct Listing {
    /// The model asked about (blank = naru-audio's default).
    asked: String,
    voices: Vec<String>,
    cloned: Vec<String>,
    caps: Vec<Caps>,
    /// `(model, available, reference script)` when the drafted model can both
    /// design and clone.
    design: Option<(String, bool, String)>,
}

/// Asks the daemon (blocking): `asked` is the drafted model, `None` the saved
/// one.
fn read_listing(asked: Option<&str>) -> Result<Listing, String> {
    crate::guard::check_config()?;
    crate::guard::check_audio_config()?;
    let s = config::speech(asked)?;
    let asked = match asked {
        Some(a) => a.trim().to_string(),
        None => s.model.clone().unwrap_or_default(),
    };
    let caps: Vec<Caps> = s
        .capabilities
        .iter()
        .map(|c| Caps {
            model: c.model.clone(),
            default: c.default,
            clone: c.clone,
            clone_requires_transcript: c.clone_requires_transcript,
            design: c.design,
        })
        .collect();
    let model = effective_model(&asked, &caps);
    let design = can_design_voice(caps_for(&model, &caps)).then(|| {
        let d = speech::design_info(&model);
        (model, d.available, d.reference)
    });
    Ok(Listing {
        asked,
        voices: s.voices,
        cloned: s.cloned,
        caps,
        design,
    })
}

// --- state --------------------------------------------------------------------------

/// What is sounding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    /// The voice test.
    Test,
    /// The design audition.
    Sample,
    /// The design reference clip.
    Reference,
}

struct Playing {
    slot: Slot,
    id: u64,
    stop: Arc<AtomicBool>,
    /// The first samples are queued.
    sounding: bool,
}

impl Drop for Playing {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

#[derive(Default)]
struct Op {
    busy: bool,
    error: Option<String>,
    note: Option<String>,
}

#[derive(Default)]
struct Design {
    /// `(model, available, reference script)` for the drafted model.
    info: Option<(String, bool, String)>,
    auditioned: Option<String>,
    kept: Option<String>,
    busy: Option<Busy>,
    sample: Option<Vec<u8>>,
    reference: Option<Vec<u8>>,
    op: Op,
}

struct Inputs {
    clone_name: Entity<InputState>,
    clone_path: Entity<InputState>,
    clone_text: Entity<TextareaState>,
    import_path: Entity<InputState>,
    import_name: Entity<InputState>,
    design_description: Entity<TextareaState>,
    design_name: Entity<InputState>,
    _subs: Vec<Subscription>,
}

/// The Speech section's voice tools' state.
pub struct Tools {
    caps: Vec<Caps>,
    /// The model the cloned voices below were listed for, and those voices.
    listed: Option<(String, Vec<String>)>,
    inputs: Option<Inputs>,
    output: OutFactory,
    playing: Option<Playing>,
    play_seq: u64,
    play_error: Option<(Slot, String)>,
    clone: Op,
    export: Op,
    exporting: Option<String>,
    import: Op,
    imported: Option<VoiceFile>,
    /// Bumped by each read of a voice file, so an older read is dropped.
    read_seq: u64,
    design: Design,
}

impl Default for Tools {
    fn default() -> Tools {
        Tools {
            caps: Vec::new(),
            listed: None,
            inputs: None,
            output: Arc::new(voice_audio::open_output),
            playing: None,
            play_seq: 0,
            play_error: None,
            clone: Op::default(),
            export: Op::default(),
            exporting: None,
            import: Op::default(),
            imported: None,
            read_seq: 0,
            design: Design::default(),
        }
    }
}

impl Tools {
    pub fn caps(&self) -> &[Caps] {
        &self.caps
    }
    /// The cloned voices of the model they were listed for.
    pub fn cloned(&self) -> &[String] {
        self.listed.as_ref().map_or(&[], |(_, c)| c)
    }
    /// The model the voice list is for, `None` before it arrived.
    pub fn listed_model(&self) -> Option<&str> {
        self.listed.as_ref().map(|(m, _)| m.as_str())
    }
    /// What is sounding, and whether the first samples are queued.
    pub fn playing(&self) -> Option<(Slot, bool)> {
        self.playing.as_ref().map(|p| (p.slot, p.sounding))
    }
    pub fn play_error(&self) -> Option<&str> {
        self.play_error.as_ref().map(|(_, e)| e.as_str())
    }
    pub fn clone_note(&self) -> Option<&str> {
        self.clone.note.as_deref()
    }
    pub fn clone_error(&self) -> Option<&str> {
        self.clone.error.as_deref()
    }
    pub fn export_note(&self) -> Option<&str> {
        self.export.note.as_deref()
    }
    pub fn export_error(&self) -> Option<&str> {
        self.export.error.as_deref()
    }
    pub fn imported(&self) -> Option<&VoiceFile> {
        self.imported.as_ref()
    }
    pub fn import_note(&self) -> Option<&str> {
        self.import.note.as_deref()
    }
    pub fn import_error(&self) -> Option<&str> {
        self.import.error.as_deref()
    }
    pub fn design_note(&self) -> Option<&str> {
        self.design.op.note.as_deref()
    }
    pub fn design_error(&self) -> Option<&str> {
        self.design.op.error.as_deref()
    }
    /// The model the design panel was offered for, `None` while it is not.
    pub fn design_model(&self) -> Option<&str> {
        self.design.info.as_ref().map(|(m, _, _)| m.as_str())
    }
    /// The inputs exist (the first read of the tools has landed).
    pub fn ready(&self) -> bool {
        self.inputs.is_some()
    }

    /// The design panel's steps, with the description as it reads now.
    fn design_state(&self, cx: &App) -> DesignState {
        DesignState {
            description: self.area(|i| &i.design_description, cx),
            auditioned: self.design.auditioned.clone(),
            kept: self.design.kept.clone(),
            busy: self.design.busy,
        }
    }

    fn busy(&self, kind: AddKind) -> bool {
        match kind {
            AddKind::Clone => self.clone.busy,
            AddKind::Import => self.import.busy,
            AddKind::Design => self.design.busy.is_some(),
        }
    }

    fn op(&mut self, kind: AddKind) -> &mut Op {
        match kind {
            AddKind::Clone => &mut self.clone,
            AddKind::Import => &mut self.import,
            AddKind::Design => &mut self.design.op,
        }
    }

    fn text(&self, f: impl Fn(&Inputs) -> &Entity<InputState>, cx: &App) -> String {
        self.inputs
            .as_ref()
            .map(|i| f(i).read(cx).value().to_string())
            .unwrap_or_default()
    }

    fn area(&self, f: impl Fn(&Inputs) -> &Entity<TextareaState>, cx: &App) -> String {
        self.inputs
            .as_ref()
            .map(|i| f(i).read(cx).value().to_string())
            .unwrap_or_default()
    }
}

impl Prefs {
    pub fn tools(&self) -> &Tools {
        &self.tools
    }
}

/// The drafted model and voice, trimmed.
fn drafted(prefs: &Prefs, cx: &App) -> (String, String) {
    let form = &prefs.forms[Which::Speech as usize];
    let get = |key| form.text(key, cx).map(|t| t.trim().to_string());
    (
        get(config::MODEL).unwrap_or_default(),
        get(config::VOICE).unwrap_or_default(),
    )
}

/// The model the tools work with and its capabilities.
fn current(prefs: &Prefs, cx: &App) -> (String, Option<Caps>) {
    let model = effective_model(&drafted(prefs, cx).0, &prefs.tools.caps);
    let caps = caps_for(&model, &prefs.tools.caps).cloned();
    (model, caps)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Pick {
    Clip,
    VoiceFile,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AddKind {
    Clone,
    Import,
    Design,
}

/// Where a clip to add comes from.
enum Clip {
    /// A file, read on the background executor.
    Path(String),
    /// A voice file's `wav_base64`.
    Base64(String),
    /// A take in hand.
    Bytes(Vec<u8>),
}

struct Add {
    kind: AddKind,
    name: String,
    text: String,
    clip: Clip,
}

impl Main {
    /// Replaces the output the tools play to (the device by default).
    pub fn set_speech_output(&mut self, output: OutFactory) {
        self.prefs.tools.output = output;
    }

    /// Opens the tools: the saved model's capabilities and voices.
    pub(crate) fn load_tools(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.speech_refresh(None, false, window, cx);
    }

    /// Asks the daemon for the voices, cloned voices, capabilities and design
    /// offer of `asked` (the drafted model; `None` is the saved one) and applies
    /// them. With `keep_voice`, the drafted voice stays only if the new list has
    /// it. No list is "Naru could not ask": the voice box stays as typed.
    pub(crate) fn speech_refresh(
        &mut self,
        asked: Option<String>,
        keep_voice: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.prefs.voices_seq += 1;
        let seq = self.prefs.voices_seq;
        let task = {
            let asked = asked.clone();
            cx.background_spawn(async move { read_listing(asked.as_deref()) })
        };
        cx.spawn_in(window, async move |this, cx| {
            let listing = task.await;
            this.update_in(cx, |this, window, cx| {
                if this.prefs.voices_seq != seq {
                    return;
                }
                this.ensure_tool_inputs(window, cx);
                this.apply_listing(asked, keep_voice, listing, window, cx);
            })
            .ok();
        })
        .detach();
    }

    fn apply_listing(
        &mut self,
        asked: Option<String>,
        keep_voice: bool,
        listing: Result<Listing, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match listing {
            Ok(l) => {
                if asked.is_some() {
                    let form = &mut self.prefs.forms[Which::Speech as usize];
                    form.set_choices(config::VOICE, l.voices.clone());
                    if keep_voice
                        && !l.voices.is_empty()
                        && let Some(typed) = form.text(config::VOICE, cx)
                    {
                        let kept = voice_for_model(&typed, &l.voices);
                        if kept != typed {
                            self.form_choose(Which::Speech, config::VOICE, kept, window, cx);
                        }
                    }
                }
                let t = &mut self.prefs.tools;
                t.listed = Some((l.asked, l.cloned));
                if !l.caps.is_empty() {
                    t.caps = l.caps;
                }
                t.design.info = l.design;
            }
            Err(e) => match asked {
                Some(asked) => {
                    self.prefs.forms[Which::Speech as usize].set_choices(config::VOICE, Vec::new());
                    self.prefs.tools.listed = Some((asked.trim().to_string(), Vec::new()));
                    self.prefs.tools.design.info = None;
                }
                None => eprintln!("naru-desktop: speech tools reload failed: {e}"),
            },
        }
        cx.notify();
    }

    fn ensure_tool_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.prefs.tools.inputs.is_some() {
            return;
        }
        let line = |placeholder: &'static str, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| InputState::new(window, cx).placeholder(placeholder))
        };
        let area = |placeholder: &'static str, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(2, 8)
                    .placeholder(placeholder)
            })
        };
        let clone_name = line("name, e.g. amy", window, cx);
        let clone_path = line("path to the clip (.wav or .mp3)", window, cx);
        let clone_text = area("Exactly what the clip says", window, cx);
        let import_path = line("path to a .naru-voice.json file", window, cx);
        let import_name = line("name to add it as", window, cx);
        let design_description = area(
            "e.g. A calm, warm female voice with a slight British accent, speaking slowly",
            window,
            cx,
        );
        let design_name = line("name, e.g. calm_narrator", window, cx);
        let mut subs = Vec::new();
        for e in [
            &clone_name,
            &clone_path,
            &import_path,
            &import_name,
            &design_name,
        ] {
            subs.push(cx.subscribe_in(e, window, |_, _, ev: &InputEvent, _, cx| {
                if matches!(ev, InputEvent::Change) {
                    cx.notify();
                }
            }));
        }
        for e in [&clone_text, &design_description] {
            subs.push(cx.subscribe_in(e, window, |_, _, ev: &InputEvent, _, cx| {
                if matches!(ev, InputEvent::Change) {
                    cx.notify();
                }
            }));
        }
        self.prefs.tools.inputs = Some(Inputs {
            clone_name,
            clone_path,
            clone_text,
            import_path,
            import_name,
            design_description,
            design_name,
            _subs: subs,
        });
    }

    // --- playback --------------------------------------------------------------------

    /// Leaving the Voice tab: silences the voice test and any design take
    /// (dropping the `Playing` sets its stop flag).
    pub(crate) fn stop_tools_audio(&mut self, cx: &mut Context<Self>) {
        let t = &mut self.prefs.tools;
        t.play_seq += 1;
        if t.playing.take().is_some() {
            cx.notify();
        }
    }

    /// Starts `open` sounding as `slot`, stopping what was.
    fn start_playback(&mut self, slot: Slot, open: Open, window: &Window, cx: &mut Context<Self>) {
        use futures::StreamExt as _;
        let t = &mut self.prefs.tools;
        t.play_seq += 1;
        let id = t.play_seq;
        let stop = Arc::new(AtomicBool::new(false));
        t.playing = Some(Playing {
            slot,
            id,
            stop: stop.clone(),
            sounding: false,
        });
        t.play_error = None;
        let (tx, mut rx) = futures::channel::mpsc::unbounded();
        voice_audio::spawn(t.output.clone(), open, stop, move |e| {
            let _ = tx.unbounded_send(e);
        });
        cx.spawn_in(window, async move |this, cx| {
            while let Some(event) = rx.next().await {
                let last = event != Event::Playing;
                if this
                    .update(cx, |this, cx| this.playback_event(id, slot, event, cx))
                    .is_err()
                    || last
                {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    fn playback_event(&mut self, id: u64, slot: Slot, event: Event, cx: &mut Context<Self>) {
        let t = &mut self.prefs.tools;
        if t.playing.as_ref().map(|p| p.id) != Some(id) {
            return;
        }
        match event {
            Event::Playing => {
                if let Some(p) = &mut t.playing {
                    p.sounding = true;
                }
            }
            Event::Ended => t.playing = None,
            Event::Failed(why) => {
                t.playing = None;
                t.play_error = Some((slot, sample_failure(Some(&why))));
            }
        }
        cx.notify();
    }

    /// Stops the sample if one is sounding, starts one for the drafted voice
    /// otherwise: the drafted one, not the saved one.
    fn toggle_test(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.prefs.tools.play_error = None;
        if matches!(self.prefs.tools.playing(), Some((Slot::Test, _))) {
            self.prefs.tools.playing = None;
            cx.notify();
            return;
        }
        let (model, voice) = drafted(&self.prefs, cx);
        let ready = self.prefs.tools.listed_model() == Some(model.as_str());
        if !ready || voice_error(&voice).is_some() || model_error(&model).is_some() {
            return;
        }
        let open: Open = Box::new(move || {
            crate::guard::check_config()?;
            crate::guard::check_audio_config()?;
            let (voice, model) = (
                (!voice.is_empty()).then_some(voice),
                (!model.is_empty()).then_some(model),
            );
            let s = speech::start(speech::SAMPLE, voice.as_deref(), model.as_deref())?;
            Ok(voice_audio::streamed(s.chunks))
        });
        self.start_playback(Slot::Test, open, window, cx);
    }

    /// Plays or stops a design take.
    fn toggle_take(&mut self, slot: Slot, window: &Window, cx: &mut Context<Self>) {
        if matches!(self.prefs.tools.playing(), Some((s, _)) if s == slot) {
            self.prefs.tools.playing = None;
            cx.notify();
            return;
        }
        let d = &self.prefs.tools.design;
        let bytes = match slot {
            Slot::Sample => d.sample.clone(),
            Slot::Reference => d.reference.clone(),
            Slot::Test => None,
        };
        if let Some(bytes) = bytes {
            let open: Open = Box::new(move || Ok(voice_audio::whole(bytes)));
            self.start_playback(slot, open, window, cx);
        }
    }

    // --- picking, cloning and importing -------------------------------------------------------

    /// Puts the picked file's path in the box (and reads a voice file).
    fn pick_into(&mut self, which: Pick, window: &Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(
                match which {
                    Pick::Clip => "Choose the voice clip",
                    Pick::VoiceFile => "Choose the voice file",
                }
                .into(),
            ),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            this.update_in(cx, |this, window, cx| {
                let text = path.display().to_string();
                if let Some(i) = &this.prefs.tools.inputs {
                    let target = match which {
                        Pick::Clip => &i.clone_path,
                        Pick::VoiceFile => &i.import_path,
                    };
                    target.update(cx, |i, cx| i.set_value(text, window, cx));
                }
                if which == Pick::VoiceFile {
                    this.load_voice_file(window, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// Reads the voice file named in the import path box; the name box takes
    /// the file's own name, which the person may change before importing.
    fn load_voice_file(&mut self, window: &Window, cx: &mut Context<Self>) {
        let path = self
            .prefs
            .tools
            .text(|i| &i.import_path, cx)
            .trim()
            .to_string();
        let t = &mut self.prefs.tools;
        t.imported = None;
        t.import.error = None;
        t.import.note = None;
        t.read_seq += 1;
        let seq = t.read_seq;
        if path.is_empty() {
            t.import.error = Some("Choose a voice file first.".to_string());
            cx.notify();
            return;
        }
        let task = cx.background_spawn(async move {
            let text = std::fs::read_to_string(&path).map_err(|e| format!("{path}: {e}"))?;
            parse_voice_file(&text)
        });
        cx.spawn_in(window, async move |this, cx| {
            let read = task.await;
            this.update_in(cx, |this, window, cx| {
                let t = &mut this.prefs.tools;
                if t.read_seq != seq {
                    return;
                }
                match read {
                    Ok(v) => {
                        if let Some(i) = &t.inputs {
                            let name = v.name.clone();
                            i.import_name
                                .update(cx, |i, cx| i.set_value(name, window, cx));
                        }
                        t.imported = Some(v);
                    }
                    Err(e) => t.import.error = Some(e),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn add_clone(&mut self, window: &Window, cx: &mut Context<Self>) {
        let (_, Some(caps)) = current(&self.prefs, cx) else {
            return;
        };
        let t = &self.prefs.tools;
        let (name, path) = (t.text(|i| &i.clone_name, cx), t.text(|i| &i.clone_path, cx));
        let text = t.area(|i| &i.clone_text, cx);
        if !clone_ready(
            &name,
            &text,
            !path.trim().is_empty(),
            caps.clone_requires_transcript,
        ) {
            return;
        }
        self.add_voice_op(
            Add {
                kind: AddKind::Clone,
                name: name.trim().to_string(),
                text: text.trim().to_string(),
                clip: Clip::Path(path.trim().to_string()),
            },
            window,
            cx,
        );
    }

    fn add_import(&mut self, window: &Window, cx: &mut Context<Self>) {
        let (model, caps) = current(&self.prefs, cx);
        let t = &self.prefs.tools;
        let Some(voice) = t.imported.clone() else {
            return;
        };
        let name = t.text(|i| &i.import_name, cx);
        if !import_ready(
            Some(&voice),
            &name,
            &model,
            caps.is_none_or(|c| c.clone_requires_transcript),
        ) {
            return;
        }
        self.add_voice_op(
            Add {
                kind: AddKind::Import,
                name: name.trim().to_string(),
                text: voice.text.trim().to_string(),
                clip: Clip::Base64(voice.wav_base64),
            },
            window,
            cx,
        );
    }

    fn add_design(&mut self, window: &Window, cx: &mut Context<Self>) {
        let t = &self.prefs.tools;
        let name = t.text(|i| &i.design_name, cx);
        let (Some((_, _, reference)), Some(clip)) = (&t.design.info, &t.design.reference) else {
            return;
        };
        if !can_save(&t.design_state(cx), &name) {
            return;
        }
        let add = Add {
            kind: AddKind::Design,
            name: name.trim().to_string(),
            text: reference.clone(),
            clip: Clip::Bytes(clip.clone()),
        };
        self.add_voice_op(add, window, cx);
    }

    /// Adds a cloned voice for the model in force, then refetches the drafted
    /// model's voices so it shows; the draft and the saved voice and model are
    /// left alone.
    fn add_voice_op(&mut self, add: Add, window: &Window, cx: &mut Context<Self>) {
        let (model, _) = current(&self.prefs, cx);
        let asked = drafted(&self.prefs, cx).0;
        let kind = add.kind;
        let t = &mut self.prefs.tools;
        if t.busy(kind) {
            return;
        }
        let op = t.op(kind);
        op.busy = true;
        op.error = None;
        op.note = None;
        if kind == AddKind::Design {
            t.design.busy = Some(Busy::Save);
        }
        let task = {
            let asked = asked.clone();
            cx.background_spawn(async move {
                crate::guard::check_config()?;
                crate::guard::check_audio_config()?;
                let clip = match add.clip {
                    Clip::Path(path) => std::fs::read(&path).map_err(|e| format!("{path}: {e}"))?,
                    Clip::Base64(b64) => base64::engine::general_purpose::STANDARD
                        .decode(b64.as_bytes())
                        .map_err(|e| format!("validation: invalid base64 clip: {e}"))?,
                    Clip::Bytes(b) => b,
                };
                if clip.is_empty() {
                    return Err("validation: the clip must not be empty".to_string());
                }
                if clip.len() > LIVE_AUDIO_MAX {
                    return Err(format!(
                        "validation: the clip must be at most {LIVE_AUDIO_MAX} bytes, got {}",
                        clip.len()
                    ));
                }
                // A blank model is naru-audio's own default: the daemon picks it.
                let model = (!model.is_empty()).then_some(model);
                let added = speech::add_voice(&add.name, &add.text, &clip, model.as_deref())
                    .map_err(add_error)?;
                let listing = read_listing(Some(&asked));
                Ok::<_, String>((added.voice, added.models, listing))
            })
        };
        cx.spawn_in(window, async move |this, cx| {
            let done = task.await;
            this.update_in(cx, |this, window, cx| {
                let result = match done {
                    Ok((voice, models, listing)) => {
                        let voices = listing
                            .as_ref()
                            .map(|l| l.voices.clone())
                            .unwrap_or_default();
                        // The list is for the model drafted when the add started: it
                        // is shown only while that is still the drafted one (a newer
                        // model's own refresh is on its way, or landed, otherwise).
                        if drafted(&this.prefs, cx).0 == asked {
                            this.prefs.voices_seq += 1;
                            this.apply_listing(Some(asked), false, listing, window, cx);
                        }
                        Ok(added_note(&voice, &models, &voices))
                    }
                    Err(e) => Err(e),
                };
                this.add_finished(kind, result, window, cx);
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// The add landed: its note, or its error; the boxes it used are cleared.
    fn add_finished(
        &mut self,
        kind: AddKind,
        result: Result<String, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let t = &mut self.prefs.tools;
        if kind == AddKind::Design {
            t.design.busy = None;
        }
        let op = t.op(kind);
        op.busy = false;
        match result {
            Err(e) => op.error = Some(e),
            Ok(note) => {
                op.note = Some(note);
                let clear = |e: &Entity<InputState>, window: &mut Window, cx: &mut App| {
                    e.update(cx, |i, cx| i.set_value("", window, cx));
                };
                if let Some(i) = &t.inputs {
                    match kind {
                        AddKind::Clone => {
                            clear(&i.clone_name, window, cx);
                            clear(&i.clone_path, window, cx);
                            i.clone_text.update(cx, |i, cx| i.set_value("", window, cx));
                        }
                        AddKind::Import => {
                            clear(&i.import_name, window, cx);
                            clear(&i.import_path, window, cx);
                        }
                        AddKind::Design => clear(&i.design_name, window, cx),
                    }
                }
                if kind == AddKind::Import {
                    t.imported = None;
                }
            }
        }
        cx.notify();
    }

    // --- exporting ----------------------------------------------------------------------------

    /// Downloads the cloned voice `name` as one `naru-voice` file.
    fn export_voice(&mut self, name: String, window: &Window, cx: &mut Context<Self>) {
        let t = &mut self.prefs.tools;
        if t.exporting.is_some() {
            return;
        }
        t.exporting = Some(name.clone());
        t.export.error = None;
        t.export.note = None;
        let task = cx.background_spawn(async move {
            crate::guard::check_config()?;
            crate::guard::check_audio_config()?;
            let e = speech::export_voice(&name).map_err(export_error)?;
            let file = VoiceFile {
                format: e.format,
                version: e.version,
                name: e.name,
                text: e.text,
                wav_base64: e.wav_base64,
                model: e.model,
            };
            let dir = export_dir();
            std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
            write_unique(&dir, &export_filename(&name), &export_text(&file))
                .map_err(|e| format!("{}: {e}", dir.display()))
        });
        cx.spawn_in(window, async move |this, cx| {
            let done = task.await;
            this.update(cx, |this, cx| {
                let t = &mut this.prefs.tools;
                t.exporting = None;
                match done {
                    Ok(path) => t.export.note = Some(format!("Saved {}", path.display())),
                    Err(e) => t.export.error = Some(e),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    // --- designing -------------------------------------------------------------------------------

    /// One take: `Sample` is the short audition line, `Reference` the longer
    /// script the kept voice is saved with. The audition sounds as it lands.
    fn design_take(
        &mut self,
        which: Busy,
        description: String,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let (model, _) = current(&self.prefs, cx);
        let d = &mut self.prefs.tools.design;
        // The model must be pulled: the buttons are off otherwise, and so is this.
        if d.busy.is_some() || !d.info.as_ref().is_some_and(|(_, available, _)| *available) {
            return;
        }
        d.busy = Some(which);
        d.op.error = None;
        d.op.note = None;
        let script = if which == Busy::Sample {
            "sample"
        } else {
            "reference"
        };
        let task = {
            let description = description.clone();
            cx.background_spawn(async move {
                crate::guard::check_config()?;
                crate::guard::check_audio_config()?;
                speech::design(&description, script, &model).map_err(add_error)
            })
        };
        cx.spawn_in(window, async move |this, cx| {
            let done = task.await;
            this.update_in(cx, |this, window, cx| {
                let d = &mut this.prefs.tools.design;
                d.busy = None;
                match done {
                    Ok(wav) => {
                        if which == Busy::Sample {
                            d.auditioned = Some(description);
                            d.sample = Some(wav.clone());
                            let open: Open = Box::new(move || Ok(voice_audio::whole(wav)));
                            this.start_playback(Slot::Sample, open, window, cx);
                        } else {
                            d.kept = Some(description);
                            d.reference = Some(wav);
                        }
                    }
                    Err(e) => d.op.error = Some(e),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn audition(&mut self, window: &Window, cx: &mut Context<Self>) {
        let state = self.prefs.tools.design_state(cx);
        if can_audition(&state) {
            self.design_take(
                Busy::Sample,
                state.description.trim().to_string(),
                window,
                cx,
            );
        }
    }

    fn keep(&mut self, window: &Window, cx: &mut Context<Self>) {
        let state = self.prefs.tools.design_state(cx);
        if can_keep(&state) {
            self.design_take(
                Busy::Reference,
                state.description.trim().to_string(),
                window,
                cx,
            );
        }
    }

    fn reroll(&mut self, window: &Window, cx: &mut Context<Self>) {
        let state = self.prefs.tools.design_state(cx);
        if can_reroll(&state)
            && let Some(kept) = state.kept
        {
            self.design_take(Busy::Reference, kept, window, cx);
        }
    }
}

// --- drawing ---------------------------------------------------------------------------

/// A click handler that runs `f` on the screen.
fn on(
    main: &WeakEntity<Main>,
    f: impl Fn(&mut Main, &mut Window, &mut Context<Main>) + 'static,
) -> impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static {
    let main = main.clone();
    move |_, window, cx| {
        main.update(cx, |m, cx| f(m, window, cx)).ok();
    }
}

fn section(title: &str) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .pb_2()
        .child(div().child(title.to_string()))
}

fn boxed(width: f32, child: gpui::Div) -> gpui::Div {
    div().w(px(width)).child(child)
}

/// The voice test button and the tools under it, drawn between the Speech
/// section's boxes and its save row.
pub fn render(main: &WeakEntity<Main>, prefs: &Prefs, cx: &App) -> AnyElement {
    let t = &prefs.tools;
    let theme = cx.theme();
    let (model, voice) = drafted(prefs, cx);

    // The voice test, beside the voice box in the web.
    let ready = t.listed_model() == Some(model.as_str());
    let sounding = t.playing().filter(|(s, _)| *s == Slot::Test);
    let (text, _) = sample_button(sounding.is_some(), sounding.is_some_and(|(_, on)| on));
    let usable = ready && voice_error(&voice).is_none() && model_error(&model).is_none();
    let test = div()
        .flex()
        .flex_col()
        .gap_1()
        .pb_2()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    button(
                        "prefs-speech-test".to_string(),
                        text,
                        false,
                        sounding.is_some() || usable,
                        cx,
                    )
                    .on_click(on(main, |m, window, cx| m.toggle_test(window, cx))),
                )
                .child(muted("hear a sentence in the drafted voice", cx)),
        )
        .children(
            t.play_error
                .as_ref()
                .filter(|(s, _)| *s == Slot::Test)
                .map(|(_, e)| error_label("prefs-speech-test-error", e.clone(), cx)),
        );

    let mut out = div().flex().flex_col().gap_2().child(test);
    let Some(i) = &t.inputs else {
        return out.into_any_element();
    };
    let (current_model, caps) = current(prefs, cx);

    // Add a cloned voice.
    if let Some(caps) = caps.as_ref().filter(|c| c.clone) {
        let (name, path) = (
            i.clone_name.read(cx).value().to_string(),
            i.clone_path.read(cx).value().to_string(),
        );
        let text = i.clone_text.read(cx).value().to_string();
        let ok = clone_ready(
            &name,
            &text,
            !path.trim().is_empty(),
            caps.clone_requires_transcript,
        ) && !t.clone.busy;
        let transcript = caps.clone_requires_transcript;
        out = out.child(
            section("Add a cloned voice")
                .child(muted(
                    format!(
                        "A short clip of one person speaking — WAV or MP3, about 5–15 seconds{}. \
                         `naru-audio` copies the voice for `{current_model}`; only clone a voice \
                         you have permission to use.",
                        if transcript {
                            " — and exactly what they say in it"
                        } else {
                            ""
                        }
                    ),
                    cx,
                ))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(boxed(
                            180.,
                            line_input("prefs-clone-name", "clone voice name", &i.clone_name),
                        ))
                        .child(boxed(
                            320.,
                            line_input("prefs-clone-path", "voice clip file", &i.clone_path),
                        ))
                        .child(
                            button("prefs-clone-choose".to_string(), "choose…", false, true, cx)
                                .on_click(on(main, |m, window, cx| {
                                    m.pick_into(Pick::Clip, window, cx)
                                })),
                        ),
                )
                .when(transcript, |d| {
                    d.child(boxed(
                        480.,
                        textarea("prefs-clone-text", "what the clip says", &i.clone_text),
                    ))
                })
                .children(
                    (!name.trim().is_empty())
                        .then(|| name_error(&name))
                        .flatten()
                        .map(|e| error_label("prefs-clone-name-error", e, cx)),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            button(
                                "prefs-clone-add".to_string(),
                                if t.clone.busy {
                                    "adding…"
                                } else {
                                    "add voice"
                                },
                                false,
                                ok,
                                cx,
                            )
                            .on_click(on(main, |m, window, cx| m.add_clone(window, cx))),
                        )
                        .children(t.clone.note.as_ref().map(|n| {
                            label("prefs-clone-note", n.clone()).text_color(theme.success)
                        })),
                )
                .children(
                    t.clone
                        .error
                        .as_ref()
                        .map(|e| error_label("prefs-clone-error", e.clone(), cx)),
                ),
        );
    }

    // Export or import a cloned voice.
    let cloned: &[String] = if ready { t.cloned() } else { &[] };
    let import_name = i.import_name.read(cx).value().to_string();
    let requires = caps.as_ref().is_none_or(|c| c.clone_requires_transcript);
    let import_ok =
        import_ready(t.imported.as_ref(), &import_name, &current_model, requires) && !t.import.busy;
    out =
        out.child(
            section("Export or import a cloned voice")
                .child(muted(
                    "Export saves a cloned voice — its clip and transcript — as one \
                 `.naru-voice.json` file in the downloads folder; import adds a voice from such \
                 a file, on this machine or another. A name already taken is refused, never \
                 overwritten.",
                    cx,
                ))
                .child(if cloned.is_empty() {
                    label(
                        "prefs-export-none",
                        "The model above lists no cloned voices to export — only a cloning model \
                         lists them."
                            .to_string(),
                    )
                    .text_size(super::TEXT_HINT)
                    .text_color(theme.muted_foreground)
                    .into_any_element()
                } else {
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_1()
                        .children(cloned.iter().map(|name| {
                            let voice = name.clone();
                            let busy = t.exporting.is_some();
                            button(
                                format!("prefs-export-{name}"),
                                &if t.exporting.as_deref() == Some(name.as_str()) {
                                    "exporting…".to_string()
                                } else {
                                    format!("export {name}")
                                },
                                false,
                                !busy,
                                cx,
                            )
                            .on_click(on(main, move |m, window, cx| {
                                m.export_voice(voice.clone(), window, cx)
                            }))
                        }))
                        .into_any_element()
                })
                .children(
                    t.export
                        .note
                        .as_ref()
                        .map(|n| label("prefs-export-note", n.clone()).text_color(theme.success)),
                )
                .children(
                    t.export
                        .error
                        .as_ref()
                        .map(|e| error_label("prefs-export-error", e.clone(), cx)),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(boxed(
                            320.,
                            line_input("prefs-import-path", "voice file", &i.import_path),
                        ))
                        .child(
                            button(
                                "prefs-import-choose".to_string(),
                                "choose…",
                                false,
                                true,
                                cx,
                            )
                            .on_click(on(main, |m, window, cx| {
                                m.pick_into(Pick::VoiceFile, window, cx)
                            })),
                        )
                        .child(
                            button("prefs-import-load".to_string(), "read", false, true, cx)
                                .on_click(on(main, |m, window, cx| m.load_voice_file(window, cx))),
                        )
                        .child(boxed(
                            200.,
                            line_input("prefs-import-name", "imported voice name", &i.import_name),
                        )),
                )
                .children(
                    t.imported
                        .as_ref()
                        .map(|v| label("prefs-import-text", format!("“{}”", v.text))),
                )
                .children(
                    (!import_name.trim().is_empty())
                        .then(|| name_error(&import_name))
                        .flatten()
                        .map(|e| error_label("prefs-import-name-error", e, cx)),
                )
                .children(
                    t.imported
                        .as_ref()
                        .and_then(|v| import_model_error(v, &current_model))
                        .map(|e| error_label("prefs-import-model-error", e, cx)),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            button(
                                "prefs-import-go".to_string(),
                                if t.import.busy {
                                    "importing…"
                                } else {
                                    "import voice"
                                },
                                false,
                                import_ok,
                                cx,
                            )
                            .on_click(on(main, |m, window, cx| m.add_import(window, cx))),
                        )
                        .children(t.import.note.as_ref().map(|n| {
                            label("prefs-import-note", n.clone()).text_color(theme.success)
                        })),
                )
                .children(
                    t.import
                        .error
                        .as_ref()
                        .map(|e| error_label("prefs-import-error", e.clone(), cx)),
                ),
        );

    // Design a voice.
    if can_design_voice(caps.as_ref())
        && let Some((model, available, reference)) = &t.design.info
        && *model == current_model
    {
        let state = t.design_state(cx);
        let described = description_error(&state.description);
        let name = i.design_name.read(cx).value().to_string();
        let d = &t.design;
        let play = |slot: Slot, id: &str| {
            let on_now = matches!(t.playing(), Some((s, _)) if s == slot);
            button(
                id.to_string(),
                if on_now { "stop" } else { "play" },
                false,
                true,
                cx,
            )
            .on_click(on(main, move |m, window, cx| {
                m.toggle_take(slot, window, cx)
            }))
        };
        out = out.child(
            section("Design a voice")
                .child(muted(
                    "Describe a voice and `naru-audio`'s voice-design model makes it up. \
                     Audition it on a short line until it sounds right, keep it to record a \
                     longer reference clip in that voice, then save it under a name — it \
                     becomes a cloned voice a cloning model speaks in.",
                    cx,
                ))
                .when(!*available, |s| {
                    s.child(
                        label(
                            "prefs-design-unavailable",
                            format!(
                                "naru-audio doesn't have the voice-design model — pull it \
                                 with `naru-audio pull {model}`, or check the daemon is running."
                            ),
                        )
                        .text_size(super::TEXT_HINT)
                        .text_color(theme.muted_foreground),
                    )
                })
                .child(boxed(
                    480.,
                    textarea(
                        "prefs-design-description",
                        "voice description",
                        &i.design_description,
                    ),
                ))
                .children(described.map(|e| error_label("prefs-design-description-error", e, cx)))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            button(
                                "prefs-design-audition".to_string(),
                                if d.busy == Some(Busy::Sample) {
                                    "synthesising…"
                                } else {
                                    audition_label(&state)
                                },
                                false,
                                *available && can_audition(&state),
                                cx,
                            )
                            .on_click(on(main, |m, window, cx| m.audition(window, cx))),
                        )
                        .child(
                            button(
                                "prefs-design-keep".to_string(),
                                if d.busy == Some(Busy::Reference) {
                                    "recording…"
                                } else {
                                    "keep"
                                },
                                false,
                                *available && can_keep(&state),
                                cx,
                            )
                            .on_click(on(main, |m, window, cx| m.keep(window, cx))),
                        )
                        .when(d.sample.is_some(), |r| {
                            r.child(play(Slot::Sample, "prefs-design-play-sample"))
                        }),
                )
                .when_some(
                    state.kept.as_ref().filter(|_| d.reference.is_some()),
                    |s, kept| {
                        s.child(label(
                            "prefs-design-reference",
                            format!("Reference clip — “{kept}” — reading: “{reference}”"),
                        ))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(play(Slot::Reference, "prefs-design-play-reference"))
                                .child(
                                    button(
                                        "prefs-design-reroll".to_string(),
                                        "re-roll",
                                        false,
                                        can_reroll(&state),
                                        cx,
                                    )
                                    .on_click(on(main, |m, window, cx| m.reroll(window, cx))),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(boxed(
                                    240.,
                                    line_input(
                                        "prefs-design-name",
                                        "designed voice name",
                                        &i.design_name,
                                    ),
                                ))
                                .child(
                                    button(
                                        "prefs-design-save".to_string(),
                                        if d.busy == Some(Busy::Save) {
                                            "saving…"
                                        } else {
                                            "save voice"
                                        },
                                        false,
                                        can_save(&state, &name),
                                        cx,
                                    )
                                    .on_click(on(main, |m, window, cx| m.add_design(window, cx))),
                                ),
                        )
                    },
                )
                .children(
                    d.op.note
                        .as_ref()
                        .map(|n| label("prefs-design-note", n.clone()).text_color(theme.success)),
                )
                .children(
                    d.op.error
                        .as_ref()
                        .map(|e| error_label("prefs-design-error", e.clone(), cx)),
                )
                .children(
                    t.play_error
                        .as_ref()
                        .filter(|(s, _)| *s != Slot::Test)
                        .map(|(_, e)| error_label("prefs-design-play-error", e.clone(), cx)),
                ),
        );
    }
    out.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn caps(model: &str, default: bool, clone: bool, transcript: bool, design: bool) -> Caps {
        Caps {
            model: model.to_string(),
            default,
            clone,
            clone_requires_transcript: transcript,
            design,
        }
    }

    #[test]
    fn a_blank_model_box_is_the_daemons_default_model() {
        let c = [
            caps("kokoro", false, false, false, false),
            caps("qwen", true, true, true, true),
        ];
        assert_eq!(effective_model("", &c), "qwen");
        assert_eq!(effective_model("  kokoro ", &c), "kokoro");
        assert_eq!(effective_model("", &[]), "");
        assert_eq!(caps_for("qwen", &c).map(|c| c.design), Some(true));
        assert_eq!(caps_for("nope", &c), None);
    }

    #[test]
    fn the_test_button_reads_as_the_three_states() {
        assert_eq!(sample_button(false, false).0, "test");
        assert_eq!(sample_button(false, true).0, "test");
        assert_eq!(sample_button(true, false).0, "synthesising…");
        assert_eq!(sample_button(true, true).0, "stop");
        assert_eq!(
            sample_failure(None),
            "could not play a sample in this voice"
        );
        assert_eq!(sample_failure(Some("  ")), sample_failure(None));
        assert_eq!(sample_failure(Some(" no model ")), "no model");
    }

    #[test]
    fn a_clone_needs_a_name_a_clip_and_a_transcript_only_when_the_model_does() {
        assert!(clone_ready("amy", "hello", true, true));
        assert!(clone_ready("amy", "", true, false));
        assert!(!clone_ready("amy", "", true, true));
        assert!(!clone_ready("amy", "hello", false, true));
        assert!(!clone_ready("", "hello", true, true));
        assert!(!clone_ready("a b", "hello", true, true));
        assert!(!clone_ready("-x", "hello", true, true));
        assert_eq!(name_error("amy"), None);
        assert_eq!(name_error(""), None);
        assert!(name_error("a.b").is_some());
    }

    #[test]
    fn the_added_note_says_where_the_voice_can_be_picked() {
        let voices = vec!["amy".to_string()];
        let models = vec!["qwen".to_string(), "other".to_string()];
        assert_eq!(
            added_note("amy", &models, &voices),
            "Added “amy” — pick it in the voice list above and save."
        );
        assert_eq!(
            added_note("amy", &models, &[]),
            "Added “amy”. Only a cloning model lists it: qwen, other — pick one as the model \
             above to use it."
        );
        assert_eq!(
            added_note("amy", &[], &[]),
            "Added “amy”, but naru-audio lists it under none of its models."
        );
    }

    #[test]
    fn the_design_panel_is_offered_only_for_a_model_that_designs_and_clones() {
        assert!(can_design_voice(Some(&caps("m", true, true, true, true))));
        assert!(!can_design_voice(Some(&caps("m", true, true, true, false))));
        assert!(!can_design_voice(Some(&caps("m", true, false, true, true))));
        assert!(!can_design_voice(None));
    }

    #[test]
    fn the_design_steps_follow_the_description_as_it_reads() {
        let mut s = DesignState {
            description: "  calm  ".to_string(),
            ..DesignState::default()
        };
        assert!(can_audition(&s));
        assert_eq!(audition_label(&s), "audition");
        assert!(!can_keep(&s));
        assert!(!can_reroll(&s));
        s.auditioned = Some("calm".to_string());
        assert_eq!(audition_label(&s), "regenerate");
        assert!(can_keep(&s));
        // An edit since the take: audition again before keeping.
        s.description = "calm and slow".to_string();
        assert_eq!(audition_label(&s), "audition");
        assert!(!can_keep(&s));
        s.kept = Some("calm".to_string());
        assert!(can_reroll(&s));
        assert!(can_save(&s, "calm_narrator"));
        assert!(!can_save(&s, ""));
        assert!(!can_save(&s, "no way"));
        s.busy = Some(Busy::Sample);
        assert!(!can_audition(&s) && !can_reroll(&s) && !can_save(&s, "x"));
        // Blank and over-long descriptions cannot be auditioned.
        let blank = DesignState {
            description: "   ".to_string(),
            ..DesignState::default()
        };
        assert!(!can_audition(&blank));
        assert_eq!(description_error(&blank.description), None);
        let long = "é".repeat(DESCRIPTION_MAX + 1);
        assert_eq!(
            description_error(&long).as_deref(),
            Some("longer than 500 characters (501)")
        );
        assert_eq!(description_error(&"é".repeat(DESCRIPTION_MAX)), None);
    }

    fn file(model: Option<&str>) -> VoiceFile {
        VoiceFile {
            format: VOICE_FORMAT.to_string(),
            version: VOICE_VERSION,
            name: "amy".to_string(),
            text: "hello there".to_string(),
            wav_base64: "UklGRg==".to_string(),
            model: model.map(String::from),
        }
    }

    #[test]
    fn a_voice_file_is_written_as_the_web_writes_it_and_read_back() {
        let f = file(Some("qwen"));
        let text = export_text(&f);
        assert!(text.ends_with("}\n"));
        assert!(
            text.starts_with("{\n  \"format\": \"naru-voice\",\n  \"version\": 1,\n  \"name\"")
        );
        assert_eq!(parse_voice_file(&text), Ok(f));
        assert_eq!(export_filename("amy"), "amy.naru-voice.json");
        // No model is `null`, and reads back as none.
        assert!(export_text(&file(None)).contains("\"model\": null"));
        assert_eq!(
            parse_voice_file(&export_text(&file(None))).unwrap().model,
            None
        );
    }

    #[test]
    fn a_voice_file_is_judged_before_the_round_trip() {
        let with = |k: &str, v: &str| {
            let mut j: serde_json::Value = serde_json::to_value(file(None)).unwrap();
            j[k] = serde_json::from_str(v).unwrap();
            j.to_string()
        };
        let err = |t: String| parse_voice_file(&t).unwrap_err();
        assert_eq!(err("nope".into()), "That file is not valid JSON.");
        assert_eq!(err("[1]".into()), "That file is not a Naru voice file.");
        assert!(err(with("format", "\"x\"")).contains("no \"format\""));
        assert_eq!(
            err(with("version", "\"1\"")),
            "That voice file has no version."
        );
        assert_eq!(
            err(with("version", "2")),
            "That voice file is version 2, from a newer Naru; this one reads version 1."
        );
        assert_eq!(
            err(with("version", "0")),
            "That voice file is version 0; this Naru reads version 1."
        );
        assert_eq!(err(with("name", "3")), "That voice file has no \"name\".");
        assert_eq!(
            err(with("text", "null")),
            "That voice file has no transcript (\"text\")."
        );
        assert!(err(with("wav_base64", "\"\"")).contains("not base64"));
        assert!(err(with("wav_base64", "\"abc\"")).contains("not base64"));
        assert!(err(with("wav_base64", "\"ab=c\"")).contains("not base64"));
        // The name is trimmed, a blank transcript and an extra key are fine,
        // and a blank model is none.
        let ok = with("name", "\"  amy \"");
        assert_eq!(parse_voice_file(&ok).unwrap().name, "amy");
        let mut j: serde_json::Value = serde_json::to_value(file(Some(" "))).unwrap();
        j["text"] = "".into();
        j["extra"] = 1.into();
        let parsed = parse_voice_file(&j.to_string()).unwrap();
        assert_eq!((parsed.text.as_str(), parsed.model), ("", None));
    }

    #[test]
    fn a_voice_cloned_for_another_model_is_refused_but_an_unknown_one_is_not() {
        let f = file(Some("qwen"));
        assert_eq!(import_model_error(&f, "qwen"), None);
        assert_eq!(import_model_error(&f, ""), None);
        assert_eq!(import_model_error(&file(None), "kokoro"), None);
        assert_eq!(
            import_model_error(&f, " kokoro ").as_deref(),
            Some(
                "This voice was cloned for \"qwen\", not the drafted model \"kokoro\". Pick \
                 \"qwen\" as the model above, or export it again from there."
            )
        );
    }

    #[test]
    fn an_import_needs_a_file_a_name_and_a_transcript_only_when_the_model_does() {
        let f = file(None);
        assert!(import_ready(Some(&f), "amy", "qwen", true));
        assert!(!import_ready(None, "amy", "qwen", true));
        assert!(!import_ready(Some(&f), "", "qwen", true));
        assert!(!import_ready(Some(&f), "a b", "qwen", true));
        let blank = VoiceFile {
            text: "  ".to_string(),
            ..f.clone()
        };
        assert!(!import_ready(Some(&blank), "amy", "qwen", true));
        assert!(import_ready(Some(&blank), "amy", "qwen", false));
        assert!(!import_ready(Some(&file(Some("a"))), "amy", "b", false));
    }

    #[test]
    fn an_export_never_lands_over_a_file_already_there() {
        let dir = tempfile::tempdir().unwrap();
        let name = export_filename("amy");
        let first = write_unique(dir.path(), &name, "one").unwrap();
        assert_eq!(first, dir.path().join("amy.naru-voice.json"));
        let second = write_unique(dir.path(), &name, "two").unwrap();
        assert_eq!(second, dir.path().join("amy (1).naru-voice.json"));
        assert_eq!(
            write_unique(dir.path(), &name, "three").unwrap(),
            dir.path().join("amy (2).naru-voice.json")
        );
        // Nothing was truncated.
        assert_eq!(std::fs::read_to_string(&first).unwrap(), "one");
    }

    #[test]
    fn a_voice_name_cannot_steer_an_export_out_of_its_folder() {
        assert_eq!(export_filename("../a/b\\c:d"), "..-a-b-c-d.naru-voice.json");
        let dir = tempfile::tempdir().unwrap();
        let path = write_unique(dir.path(), &export_filename("../x"), "t").unwrap();
        assert_eq!(path.parent(), Some(dir.path()));
    }

    #[test]
    fn the_daemons_refusals_read_as_code_and_message() {
        assert_eq!(
            add_error(speech::AddVoiceError::Conflict("taken".into())),
            "conflict: taken"
        );
        assert_eq!(
            add_error(speech::AddVoiceError::Validation("bad".into())),
            "validation: bad"
        );
        assert_eq!(
            export_error(speech::ExportVoiceError::NotFound("gone".into())),
            "not_found: gone"
        );
        assert_eq!(
            export_error(speech::ExportVoiceError::Unavailable("down".into())),
            "unavailable: down"
        );
    }
}
