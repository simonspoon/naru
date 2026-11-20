//! The Settings screen's Voice tab: the live conversation's timings, speech
//! (model, voice, speed), the audio daemon's address, listening (model, engine,
//! vocabulary), then the wake words (`wake.rs`) and the people library
//! (`people.rs`). The web page is `SettingsView.tsx`'s `LivePromptSection`,
//! `SpeechSection`, `AudioSection` and `ListenSection`.
//!
//! The four config sections are [`form`] forms. Their rules are ports of
//! `livePromptDraft.ts`, `speechDraft.ts` with `speechSpeed.ts`,
//! `audioDraft.ts` and `listenDraft.ts`, unit tested below. Core calls:
//! `config::live` / `save_live`, `config::speech` / `save_speech` (the speed as
//! the number's text, as `update_config_speech` sends it), `config::audio` /
//! `save_audio`, `config::listen` / `save_listen`.
//!
//! The audio **test connection** is `config::resolve_audio_test_url` then
//! `audio::check`, the two calls `/api/config/audio/test` makes: a probe of a
//! URL, no serve state.
//!
//! **Not ported**: the voice test (sample playback), adding, exporting,
//! importing and cloning a voice, the voice design panel, the engine status
//! line, and the vocabulary note about which model uses it. A model is picked by
//! clicking one of the daemon's (or typing a name); choosing another refetches
//! that model's voices, as the web does.

use super::form::{self, FieldView, Spec, View, Which, trimmed};
use super::{Prefs, button, error_label, label};
use crate::Main;
use gpui::{
    AnyElement, App, AppContext as _, Context, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, WeakEntity, Window, div,
};
use gpui_component::ActiveTheme;
use naru::core::audio::{self, AudioState};
use naru::core::config::{self, SaveError};

// --- live conversation --------------------------------------------------------

pub const MIN_AUTO_SEND_MS: i64 = 250;
pub const MAX_AUTO_SEND_MS: i64 = 60_000;
pub const MIN_HANDOFF_TOKENS: i64 = 20_000;
pub const MAX_HANDOFF_TOKENS: i64 = 1_000_000;

/// `^-?\d+$`
fn whole(text: &str) -> Option<i64> {
    let digits = text.strip_prefix('-').unwrap_or(text);
    if digits.is_empty() || !digits.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    // Past an i64 is out of every range here.
    Some(text.parse().unwrap_or(if text.starts_with('-') {
        i64::MIN
    } else {
        i64::MAX
    }))
}

/// The complaint about the wait box, or `None`; blank is the reset.
pub fn wait_error(text: &str) -> Option<String> {
    let t = text.trim();
    if t.is_empty() {
        return None;
    }
    let Some(ms) = whole(t) else {
        return Some("not a whole number of milliseconds".to_string());
    };
    (!(MIN_AUTO_SEND_MS..=MAX_AUTO_SEND_MS).contains(&ms))
        .then(|| format!("must be between {MIN_AUTO_SEND_MS} and {MAX_AUTO_SEND_MS} milliseconds"))
}

/// The complaint about the handoff box, or `None`; blank is the reset.
pub fn handoff_error(text: &str) -> Option<String> {
    let t = text.trim();
    if t.is_empty() {
        return None;
    }
    let Some(n) = whole(t) else {
        return Some("not a whole number of tokens".to_string());
    };
    (!(MIN_HANDOFF_TOKENS..=MAX_HANDOFF_TOKENS).contains(&n))
        .then(|| format!("must be between {MIN_HANDOFF_TOKENS} and {MAX_HANDOFF_TOKENS} tokens"))
}

fn read_live() -> Result<View, String> {
    let live = config::live()?;
    let text = |v: Option<u32>| v.map(|n| n.to_string()).unwrap_or_default();
    let mut wait = FieldView::text(
        config::LIVE_AUTO_SEND_MS,
        "auto-send",
        "Wait before sending a dictated line",
    );
    wait.code = "live.auto-send-ms";
    wait.blurb = format!(
        "How long the person may fall silent, while Naru is listening, before the \
         transcribed recording so far is sent as one turn — dictation never presses \
         Enter, so this pause is what ends a spoken thought. Blank = {} ms (the \
         default). It does not apply to text typed into the conversation box.",
        live.auto_send_ms_default
    );
    wait.stored = text(live.auto_send_ms);
    wait.placeholder = live.auto_send_ms_default.to_string();
    wait.width = 140.;
    wait.validate = wait_error;
    let mut handoff = FieldView::text(
        config::LIVE_HANDOFF_TOKENS,
        "handoff",
        "Context size that triggers a handoff",
    );
    handoff.code = "live.handoff-tokens";
    handoff.blurb = format!(
        "When the agent driving a conversation holds this many tokens of context, it \
         hands the conversation to a fresh agent. Read when an agent is spawned, so it \
         applies to the next one. Blank = {} tokens (the default).",
        live.handoff_tokens_default
    );
    handoff.stored = text(live.handoff_tokens);
    handoff.placeholder = live.handoff_tokens_default.to_string();
    handoff.width = 140.;
    handoff.validate = handoff_error;
    Ok(View {
        fields: vec![wait, handoff],
        notes: Vec::new(),
    })
}

fn write_live(updates: &form::Updates) -> Result<(), SaveError> {
    // Numbers go to the config layer as JSON numbers, as the API's raw values.
    let updates = updates
        .iter()
        .map(|(k, v)| {
            let value = v.as_ref().map(|t| match whole(t) {
                Some(n) => serde_json::json!(n),
                None => serde_json::json!(t),
            });
            (k.clone(), value)
        })
        .collect();
    config::save_live(&updates)
}

pub static LIVE: Spec = Spec {
    base: "prefs-live",
    title: "Live conversation",
    intro: "What the agent driving a spoken conversation is told to do lives in the \
            library, under the naru-live agent.",
    save_label: "save live settings",
    read: read_live,
    write: write_live,
    after_change: None,
};

// --- speech ---------------------------------------------------------------------

pub const SPEED_MIN: f64 = 0.75;
pub const SPEED_MAX: f64 = 1.5;
pub const SPEED_STEP: f64 = 0.05;
pub const SPEED_DEFAULT: f64 = 1.0;

/// A usable speed: clamped into range and snapped to the step, or the default
/// for anything that is not a finite number (`speechSpeed.ts`).
pub fn normalize_speed(value: f64) -> f64 {
    if !value.is_finite() {
        return SPEED_DEFAULT;
    }
    let clamped = value.clamp(SPEED_MIN, SPEED_MAX);
    let snapped = (clamped / SPEED_STEP).round() * SPEED_STEP;
    (snapped * 100.0).round() / 100.0
}

/// `1.25×`, the readout.
pub fn format_speed(speed: f64) -> String {
    format!("{}×", (speed * 100.0).round() / 100.0)
}

/// The speed box's complaint, or `None`; blank is the default.
pub fn speed_error(text: &str) -> Option<String> {
    let t = text.trim();
    if t.is_empty() {
        return None;
    }
    match t.parse::<f64>() {
        Ok(n) if n.is_finite() && (SPEED_MIN..=SPEED_MAX).contains(&n) => None,
        Ok(n) if n.is_finite() => Some(format!("must be between {SPEED_MIN} and {SPEED_MAX}")),
        _ => Some("not a number".to_string()),
    }
}

/// A typed speed as saved: snapped to the step, and blank for 1 (the
/// unconfigured default; saving 1 removes the key).
pub fn speed_canon(text: &str) -> String {
    let t = text.trim();
    match t.parse::<f64>() {
        Ok(n) if n.is_finite() => {
            let s = normalize_speed(n);
            if (s - SPEED_DEFAULT).abs() < 1e-9 {
                String::new()
            } else {
                s.to_string()
            }
        }
        _ => t.to_string(),
    }
}

/// The text-to-speech model box's complaint (`core::listen::is_model_name`).
pub fn model_error(text: &str) -> Option<String> {
    let t = text.trim();
    if t.is_empty() {
        return None;
    }
    let mut chars = t.chars();
    let ok = chars.next().is_some_and(|c| c.is_ascii_alphanumeric())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'));
    if !ok {
        return Some("letters, digits, underscores, dashes and dots only".to_string());
    }
    (t.chars().count() > 64).then(|| "longer than 64 characters".to_string())
}

/// The voice box's complaint (`core::speech::is_voice_name`). Membership in the
/// offered list is the server's.
pub fn voice_error(text: &str) -> Option<String> {
    let t = text.trim();
    if t.is_empty() {
        return None;
    }
    let mut chars = t.chars();
    let ok = chars.next().is_some_and(|c| c.is_ascii_alphanumeric())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'));
    if !ok {
        return Some("letters, digits, underscores and dashes only".to_string());
    }
    (t.chars().count() > 64).then(|| "longer than 64 characters".to_string())
}

/// The voice to keep once `voices`, the new model's list, has arrived: the
/// drafted one when that model has it, blank otherwise (a voice left over from
/// the previous model must not ride along).
pub fn voice_for_model(voice: &str, voices: &[String]) -> String {
    let drafted = voice.trim();
    if drafted.is_empty() || voices.iter().any(|v| v == drafted) {
        voice.to_string()
    } else {
        String::new()
    }
}

fn read_speech() -> Result<View, String> {
    let s = config::speech(None)?;
    let mut model = FieldView::text(config::MODEL, "model", "Model");
    model.code = "model";
    model.blurb = "The text-to-speech model naru-audio speaks with. Blank = the daemon's default."
        .to_string();
    model.stored = s.model.clone().unwrap_or_default();
    model.choices = s.models.clone();
    model.validate = model_error;
    let mut voice = FieldView::text(config::VOICE, "voice", "Voice");
    voice.code = "voice";
    voice.blurb =
        "The voice the Inbox's play button and the live conversation read in. Blank = the \
        synthesiser's own default, not silence."
            .to_string();
    voice.stored = s.voice.clone().unwrap_or_default();
    voice.choices = s.voices.clone();
    voice.validate = voice_error;
    let mut speed = FieldView::text(config::SPEED, "speed", "Speed");
    speed.code = "speed";
    speed.blurb = format!(
        "Playback speed, {SPEED_MIN} to {SPEED_MAX}; blank = 1. Applied by the player, never the \
         engine, so the pitch does not move."
    );
    speed.stored = speed_canon(&s.speed.to_string());
    speed.placeholder = "1".to_string();
    speed.width = 100.;
    speed.validate = speed_error;
    speed.canon = speed_canon;
    Ok(View {
        fields: vec![model, voice, speed],
        notes: Vec::new(),
    })
}

fn write_speech(updates: &form::Updates) -> Result<(), SaveError> {
    config::save_speech(updates)
}

/// A different model has different voices: ask for that model's list and keep
/// the drafted voice only if the new list has it.
fn speech_changed(main: &mut Main, key: &str, window: &mut Window, cx: &mut Context<Main>) {
    if key != config::MODEL {
        return;
    }
    let form = &main.prefs.forms[Which::Speech as usize];
    let Some(asked) = form.text(config::MODEL, cx).map(|t| t.trim().to_string()) else {
        return;
    };
    if model_error(&asked).is_some() {
        return;
    }
    main.prefs.voices_seq += 1;
    let seq = main.prefs.voices_seq;
    let task = {
        let asked = asked.clone();
        cx.background_spawn(async move {
            crate::guard::check_config()?;
            config::speech(Some(&asked)).map(|s| s.voices)
        })
    };
    cx.spawn_in(window, async move |this, cx| {
        let voices = task.await;
        this.update_in(cx, |this, window, cx| {
            if this.prefs.voices_seq != seq {
                return;
            }
            // No list is "Naru could not ask": the box stays as typed.
            let voices = voices.unwrap_or_default();
            let form = &mut this.prefs.forms[Which::Speech as usize];
            form.set_choices(config::VOICE, voices.clone());
            if !voices.is_empty()
                && let Some(typed) = form.text(config::VOICE, cx)
            {
                let kept = voice_for_model(&typed, &voices);
                if kept != typed {
                    this.form_choose(Which::Speech, config::VOICE, kept, window, cx);
                }
            }
            cx.notify();
        })
        .ok();
    })
    .detach();
}

pub static SPEECH: Spec = Spec {
    base: "prefs-speech",
    title: "Speech",
    intro: "",
    save_label: "save speech",
    read: read_speech,
    write: write_speech,
    after_change: Some(speech_changed),
};

// --- audio ----------------------------------------------------------------------

/// A typed URL as saved: trimmed, `http://` when it names no scheme.
pub fn normalize_url(text: &str) -> String {
    let t = text.trim();
    if t.is_empty() || t.contains("://") {
        t.to_string()
    } else {
        format!("http://{t}")
    }
}

/// The note under the box when an environment variable overrides it.
pub fn env_note(url_env: Option<&str>) -> Option<String> {
    url_env.map(|u| {
        format!(
            "NARU_AUDIO_URL={u} overrides this setting on this server. The saved value applies \
             when the variable is removed."
        )
    })
}

/// The sentence a connection test reads as.
pub fn test_result_line(url: &str, state: AudioState) -> String {
    match state {
        AudioState::Ready => format!("Reachable and ready at {url}"),
        AudioState::DaemonDown => format!("Not reachable at {url}"),
        AudioState::ModelMissing => {
            format!("Reachable at {url}, but its speech-to-text model is missing")
        }
        AudioState::Incompatible => {
            format!("Reachable at {url}, but it speaks an incompatible API version")
        }
        AudioState::Error => format!("Error from {url}"),
    }
}

fn read_audio() -> Result<View, String> {
    let a = config::audio()?;
    let mut url = FieldView::text(config::URL, "url", "naru-audio address");
    url.code = "audio.url";
    url.blurb = "Where the naru-audio daemon listens; speech and transcription run through it. \
        Blank = the built-in address."
        .to_string();
    url.stored = a.url.clone().unwrap_or_default().trim().to_string();
    url.placeholder = a.url_default.clone();
    url.width = 360.;
    url.canon = normalize_url;
    Ok(View {
        fields: vec![url],
        notes: env_note(a.url_env.as_deref()).into_iter().collect(),
    })
}

fn write_audio(updates: &form::Updates) -> Result<(), SaveError> {
    config::save_audio(updates)
}

pub static AUDIO: Spec = Spec {
    base: "prefs-audio",
    title: "Audio",
    intro: "",
    save_label: "save audio",
    read: read_audio,
    write: write_audio,
    after_change: None,
};

/// The sentence, the daemon's message and its version warning.
type TestReport = (String, Option<String>, Option<String>);

/// The connection test's state.
#[derive(Default)]
pub struct AudioTest {
    running: bool,
    /// The sentence, the daemon's message and its version warning.
    result: Option<Result<TestReport, String>>,
}

impl AudioTest {
    pub fn running(&self) -> bool {
        self.running
    }
    pub fn line(&self) -> Option<&str> {
        match &self.result {
            Some(Ok((l, _, _))) => Some(l),
            Some(Err(e)) => Some(e),
            None => None,
        }
    }
}

impl Main {
    /// Probes the typed address (else the one in force): `resolve_audio_test_url`
    /// then `audio::check`, off the main thread. Nothing is saved.
    fn test_audio(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.prefs.audio_test.running {
            return;
        }
        let typed = self.prefs.forms[Which::Audio as usize]
            .text(config::URL, cx)
            .map(|t| normalize_url(&t))
            .filter(|t| !t.is_empty());
        self.prefs.audio_test.running = true;
        self.prefs.audio_test.result = None;
        let task = cx.background_spawn(async move {
            crate::guard::check_config()?;
            let url =
                config::resolve_audio_test_url(typed.as_deref()).map_err(super::save_error)?;
            crate::guard::check_audio(&url)?;
            let probe = audio::check(&url);
            Ok::<_, String>((
                test_result_line(&probe.url, probe.state),
                probe.message,
                probe.version_warning,
            ))
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                this.prefs.audio_test.running = false;
                this.prefs.audio_test.result = Some(result);
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }
}

fn audio_extra(main: &WeakEntity<Main>, t: &AudioTest, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let test = main.clone();
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div().flex().items_center().gap_2().child(
                button(
                    "prefs-audio-test".to_string(),
                    if t.running {
                        "checking…"
                    } else {
                        "Test connection"
                    },
                    false,
                    !t.running,
                    cx,
                )
                .on_click(move |_, window, cx| {
                    test.update(cx, |m, cx| m.test_audio(window, cx)).ok();
                }),
            ),
        )
        .children(match &t.result {
            Some(Ok((line, detail, warning))) => {
                let mut rows: Vec<AnyElement> =
                    vec![label("prefs-audio-test-result", line.clone()).into_any_element()];
                if let Some(d) = detail {
                    rows.push(
                        label("prefs-audio-test-detail", d.clone())
                            .text_color(theme.muted_foreground)
                            .into_any_element(),
                    );
                }
                if let Some(w) = warning {
                    rows.push(
                        label("prefs-audio-test-warning", w.clone())
                            .text_color(theme.warning)
                            .into_any_element(),
                    );
                }
                rows
            }
            Some(Err(e)) => {
                vec![error_label("prefs-audio-test-result", e.clone(), cx).into_any_element()]
            }
            None => Vec::new(),
        })
        .into_any_element()
}

// --- listening ------------------------------------------------------------------

pub const VOCABULARY_MAX_TERMS: usize = 128;
const VOCABULARY_MAX_TERM_BYTES: usize = 64;
const VOCABULARY_MAX_BOOST: f32 = 8.0;

/// The complaint about the speech vocabulary, or `None` (`listenDraft.ts`'s
/// `vocabularyError`): one term per line, `#` starts a comment, an optional
/// ` :BOOST` after a space.
pub fn vocabulary_error(text: &str) -> Option<String> {
    let mut terms = 0;
    for (i, line) in text.lines().enumerate() {
        let fail = |why: String| Some(format!("line {}: {why}", i + 1));
        let code = line.split('#').next().unwrap_or("");
        let mut tokens: Vec<&str> = code.split_whitespace().collect();
        if tokens.is_empty() {
            continue;
        }
        let mut boost = None;
        if tokens.len() > 1 && tokens[tokens.len() - 1].starts_with(':') {
            boost = tokens.pop().map(|b| &b[1..]);
        }
        for token in &tokens {
            if token.starts_with(':') {
                return fail("a stray \":\" where the term should be".to_string());
            }
            if token.contains(':') {
                return fail(format!(
                    "\"{token}\" has a \":\" inside a word; write the boost as \" :BOOST\" after a space"
                ));
            }
        }
        if let Some(b) = boost {
            // f32, like the daemon.
            let value = b.parse::<f32>().unwrap_or(f32::NAN);
            if value.is_nan() {
                return fail(format!("the boost \"{b}\" is not a number"));
            }
            if value <= 0.0 || value > VOCABULARY_MAX_BOOST {
                return fail(format!(
                    "the boost \"{b}\" must be above 0 and at most {VOCABULARY_MAX_BOOST}"
                ));
            }
        }
        let term = tokens.join(" ");
        if term.contains('/') {
            return fail("a term cannot contain \"/\"".to_string());
        }
        if term.chars().any(char::is_control) {
            return fail("a term cannot contain a control character".to_string());
        }
        if term.len() > VOCABULARY_MAX_TERM_BYTES {
            return fail(format!(
                "the term is {} bytes; at most {VOCABULARY_MAX_TERM_BYTES}",
                term.len()
            ));
        }
        terms += 1;
    }
    (terms > VOCABULARY_MAX_TERMS).then(|| format!("{terms} terms; at most {VOCABULARY_MAX_TERMS}"))
}

/// The engines a listen setting may name, with the configured one when it is
/// not among them (`engineChoices`).
pub fn engine_choices(configured: Option<&str>) -> Vec<String> {
    let mut known: Vec<String> = ["server", "browser"].map(String::from).to_vec();
    if let Some(c) = configured.map(str::trim)
        && !c.is_empty()
        && !known.iter().any(|k| k == c)
    {
        known.push(c.to_string());
    }
    known
}

/// The models to offer: the daemon's, with the configured one when it is not
/// listed.
pub fn model_choices(configured: Option<&str>, models: &[String]) -> Vec<String> {
    let mut out = models.to_vec();
    if let Some(c) = configured.map(str::trim)
        && !c.is_empty()
        && !out.iter().any(|m| m == c)
    {
        out.push(c.to_string());
    }
    out
}

fn read_listen() -> Result<View, String> {
    let l = config::listen()?;
    let mut model = FieldView::text(config::MODEL, "model", "Speech-to-text model");
    model.code = "listen.model";
    model.blurb = "The model `live transcribe` runs the naru-audio daemon with. Blank = the \
        recognizer's own default."
        .to_string();
    model.stored = l.model.clone().unwrap_or_default();
    model.choices = model_choices(l.model.as_deref(), &l.models);
    model.validate = |t| {
        let t = t.trim();
        if t.is_empty() {
            return None;
        }
        model_error(t).map(|_| "letters, digits, underscores, dots and dashes only".to_string())
    };
    if let Some(d) = &l.default_model {
        model.placeholder = d.clone();
    }
    let mut engine = FieldView::text(config::ENGINE, "engine", "Engine");
    engine.code = "listen.engine";
    engine.blurb =
        "Who turns speech into text: the server, or the browser's own recognizer.".to_string();
    let configured = l.engine.as_deref().map(str::trim).filter(|e| !e.is_empty());
    engine.stored = configured.map_or(l.engine_default.clone(), String::from);
    engine.default = Some(l.engine_default.clone());
    engine.choices = engine_choices(l.engine.as_deref());
    engine.width = 160.;
    let mut vocab = FieldView::text(config::VOCABULARY, "vocabulary", "Vocabulary");
    vocab.code = "listen.vocabulary";
    vocab.blurb =
        "Words the recognizer should favour, one term per line; `#` starts a comment and \
        ` :BOOST` after a space weights a term."
            .to_string();
    vocab.stored = l.vocabulary.clone().unwrap_or_default();
    vocab.multiline = true;
    vocab.width = 480.;
    vocab.validate = vocabulary_error;
    vocab.canon = trimmed;
    Ok(View {
        fields: vec![model, engine, vocab],
        notes: Vec::new(),
    })
}

fn write_listen(updates: &form::Updates) -> Result<(), SaveError> {
    config::save_listen(updates)
}

pub static LISTEN: Spec = Spec {
    base: "prefs-listen",
    title: "Listening",
    intro: "",
    save_label: "save listening",
    read: read_listen,
    write: write_listen,
    after_change: None,
};

// --- the tab ---------------------------------------------------------------------

impl Main {
    pub(crate) fn load_voice(&mut self, window: &Window, cx: &mut Context<Self>) {
        for which in Which::ALL {
            self.load_form(which, window, cx);
        }
        self.load_wake(window, cx);
        self.load_people(window, cx);
    }
}

pub fn render(main: &WeakEntity<Main>, prefs: &Prefs, cx: &App) -> AnyElement {
    let audio_extra = audio_extra(main, &prefs.audio_test, cx);
    div()
        .flex()
        .flex_col()
        .gap_4()
        .child(form::render(main, Which::Live, prefs, None, cx))
        .child(form::render(main, Which::Speech, prefs, None, cx))
        .child(form::render(
            main,
            Which::Audio,
            prefs,
            Some(audio_extra),
            cx,
        ))
        .child(form::render(main, Which::Listen, prefs, None, cx))
        .child(super::wake::render(main, prefs, cx))
        .child(super::people::render(main, prefs, cx))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_wait_is_a_whole_number_of_milliseconds_in_range() {
        assert_eq!(wait_error(""), None);
        assert_eq!(wait_error(" 2000 "), None);
        assert_eq!(wait_error("250"), None);
        assert_eq!(wait_error("60000"), None);
        assert!(
            wait_error("249")
                .unwrap()
                .starts_with("must be between 250 and 60000")
        );
        assert!(wait_error("60001").is_some());
        assert_eq!(
            wait_error("2.5").as_deref(),
            Some("not a whole number of milliseconds")
        );
        assert_eq!(
            wait_error("1e3").as_deref(),
            Some("not a whole number of milliseconds")
        );
        assert_eq!(
            wait_error("-").as_deref(),
            Some("not a whole number of milliseconds")
        );
        assert!(wait_error("-5").is_some());
        assert!(wait_error("99999999999999999999999").is_some());
    }

    #[test]
    fn the_handoff_is_a_whole_number_of_tokens_in_range() {
        assert_eq!(handoff_error(""), None);
        assert_eq!(handoff_error("20000"), None);
        assert_eq!(handoff_error("1000000"), None);
        assert!(
            handoff_error("19999")
                .unwrap()
                .contains("20000 and 1000000 tokens")
        );
        assert_eq!(
            handoff_error("x").as_deref(),
            Some("not a whole number of tokens")
        );
    }

    #[test]
    fn a_speed_is_clamped_and_snapped_to_the_step() {
        assert_eq!(normalize_speed(1.0), 1.0);
        assert_eq!(normalize_speed(0.1), 0.75);
        assert_eq!(normalize_speed(9.0), 1.5);
        assert_eq!(normalize_speed(1.23), 1.25);
        assert_eq!(normalize_speed(1.22), 1.2);
        assert_eq!(normalize_speed(f64::NAN), 1.0);
        assert_eq!(normalize_speed(f64::INFINITY), 1.0);
        assert_eq!(format_speed(1.25), "1.25×");
        assert_eq!(format_speed(1.0), "1×");
    }

    #[test]
    fn the_speed_box_takes_a_number_in_range_and_one_is_the_reset() {
        assert_eq!(speed_error(""), None);
        assert_eq!(speed_error("0.75"), None);
        assert_eq!(speed_error("1.5"), None);
        assert_eq!(
            speed_error("0.7").as_deref(),
            Some("must be between 0.75 and 1.5")
        );
        assert_eq!(speed_error("abc").as_deref(), Some("not a number"));
        assert_eq!(speed_canon(""), "");
        assert_eq!(speed_canon("1"), "");
        assert_eq!(speed_canon("1.0"), "");
        assert_eq!(speed_canon("1.02"), "");
        assert_eq!(speed_canon("1.25"), "1.25");
        assert_eq!(speed_canon("1.24"), "1.25");
    }

    #[test]
    fn model_and_voice_names_are_shaped_as_the_server_wants() {
        assert_eq!(model_error(""), None);
        assert_eq!(model_error("kokoro-v1.0"), None);
        assert!(model_error("-x").is_some());
        assert!(model_error("a b").is_some());
        assert!(model_error(&"x".repeat(65)).is_some());
        assert_eq!(voice_error("bm_george"), None);
        assert!(voice_error("a.b").is_some());
        assert!(voice_error("_a").is_some());
        assert_eq!(
            voice_error(&"x".repeat(65)).as_deref(),
            Some("longer than 64 characters")
        );
    }

    #[test]
    fn a_model_switch_drops_a_voice_the_new_model_lacks() {
        let voices: Vec<String> = ["a", "b"].map(String::from).to_vec();
        assert_eq!(voice_for_model("a", &voices), "a");
        assert_eq!(voice_for_model("zed", &voices), "");
        assert_eq!(voice_for_model("  ", &voices), "  ");
        assert_eq!(voice_for_model("a", &[]), "");
    }

    #[test]
    fn an_address_without_a_scheme_gets_http() {
        assert_eq!(normalize_url(""), "");
        assert_eq!(normalize_url("  "), "");
        assert_eq!(normalize_url("127.0.0.1:7870"), "http://127.0.0.1:7870");
        assert_eq!(normalize_url(" https://x:1 "), "https://x:1");
        assert!(env_note(None).is_none());
        assert!(
            env_note(Some("http://e"))
                .unwrap()
                .starts_with("NARU_AUDIO_URL=http://e overrides")
        );
    }

    #[test]
    fn a_connection_test_reads_as_a_sentence() {
        assert_eq!(
            test_result_line("u", AudioState::Ready),
            "Reachable and ready at u"
        );
        assert_eq!(
            test_result_line("u", AudioState::DaemonDown),
            "Not reachable at u"
        );
        assert!(test_result_line("u", AudioState::ModelMissing).contains("model is missing"));
        assert!(test_result_line("u", AudioState::Incompatible).contains("incompatible"));
        assert_eq!(test_result_line("u", AudioState::Error), "Error from u");
    }

    #[test]
    fn the_vocabulary_is_judged_line_by_line() {
        assert_eq!(vocabulary_error(""), None);
        assert_eq!(
            vocabulary_error("Naru\nkubectl :2.5 # a comment\n# only a comment\n\nfoo bar"),
            None
        );
        assert_eq!(
            vocabulary_error("ok\n:3").as_deref(),
            Some("line 2: a stray \":\" where the term should be")
        );
        assert!(
            vocabulary_error("a:b")
                .unwrap()
                .starts_with("line 1: \"a:b\" has a \":\"")
        );
        assert_eq!(
            vocabulary_error("x :abc").as_deref(),
            Some("line 1: the boost \"abc\" is not a number")
        );
        assert!(
            vocabulary_error("x :0")
                .unwrap()
                .contains("above 0 and at most 8")
        );
        assert!(
            vocabulary_error("x :9")
                .unwrap()
                .contains("above 0 and at most 8")
        );
        assert_eq!(
            vocabulary_error("a/b").as_deref(),
            Some("line 1: a term cannot contain \"/\"")
        );
        assert!(
            vocabulary_error(&"x".repeat(65))
                .unwrap()
                .contains("65 bytes; at most 64")
        );
        assert!(
            vocabulary_error(&"w\n".repeat(129))
                .unwrap()
                .contains("129 terms; at most 128")
        );
        // A single token is a term even if it looks like a boost's colon-free word.
        assert_eq!(vocabulary_error("a\t b"), None);
    }

    #[test]
    fn the_configured_engine_and_model_stay_on_offer() {
        assert_eq!(engine_choices(None), ["server", "browser"]);
        assert_eq!(engine_choices(Some("browser")), ["server", "browser"]);
        assert_eq!(
            engine_choices(Some(" naru-audio ")),
            ["server", "browser", "naru-audio"]
        );
        let models: Vec<String> = ["a", "b"].map(String::from).to_vec();
        assert_eq!(model_choices(None, &models), ["a", "b"]);
        assert_eq!(model_choices(Some("b"), &models), ["a", "b"]);
        assert_eq!(model_choices(Some("c"), &models), ["a", "b", "c"]);
    }
}
