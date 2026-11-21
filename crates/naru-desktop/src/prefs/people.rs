//! The Voice tab's People section and live voice guard
//! (`VoicePeopleSection.tsx`, `voicePeople.ts`, `docs/voice-enrollment.md`):
//! who naru-audio knows by voice, how many clips each has, and the switch that
//! makes a live conversation drop speech that is not "me".
//!
//! The library lives in naru-audio; serve's `/api/voice/*` routes only relay
//! it, and every one of them makes the same core call: `config::audio_url()`
//! then `audio::speaker_request(url, method, path, body)`. This calls that
//! directly, off the main thread: `GET /v1/audio/speaker/people` (this
//! instance's people and the ones from before instances, as `voice_people`
//! keeps them), `POST` the same path `{name, owner?, instance?}` (the instance
//! being `config::instance_id()`, as `voice_person_add` sends), `DELETE
//! .../people/<id>` and `DELETE .../people/<id>/clips/<clip>`. The guard is
//! `config::voice_guard()` and `config::save_live` with `LIVE_VOICE_GUARD`.
//! A daemon refusal shows as `<code>: naru-audio: <its message>` (the codes
//! `voice_refusal` maps), a daemon that does not answer as `unavailable`.
//!
//! A clip is recorded here (`voiceEnroll.ts`): "add clip" opens a recorder
//! under the person, which captures from the microphone through the app's
//! [`Io`](crate::audio::Io) (a debug build opens only "BlackHole 2ch",
//! `devices.rs`) as 16 kHz mono, shows the level and clock, stops by itself at
//! 12 s (Stop enables at 9 s), and after a take of at least 8 s that is not
//! near silent (peak under -40 dBFS) "save clip" POSTs it as a 16-bit WAV in
//! the multipart `file` part (`audio::speaker_clip_form`, what `voice_clip_add`
//! sends) to `.../people/<id>/clips`. A kept clip plays through the same `Io`
//! (`GET .../clips/<clip>/audio`, decoded here and resampled by the `Io`);
//! `stop` cuts it. Both run on their own thread, because a cpal stream is not
//! `Send`. A recorder left open on a tab switch keeps its take (the web drops
//! it on unmount); a recording running then still ends at 12 s.
//!
//! **Not ported**: the Mac app's own recorder (the native bridge), renaming a
//! person or moving "me", and copying a person from before instances.

use super::voice_audio::OutFactory;
use super::{Save, button, error_label, heading_h, label, line_input, locked, muted, save_error};
use crate::Main;
use crate::panels::tagged;
use crate::resample::{Resampler, to_f32};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, IntoElement, ParentElement, Role,
    StatefulInteractiveElement, Styled, Subscription, WeakEntity, Window, div, px,
};
use gpui_component::ActiveTheme;
use gpui_component::input::{InputEvent, InputState};
use naru::core::audio;
use naru::core::config;
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// One recording of a person.
#[derive(Clone, Debug, PartialEq)]
pub struct Clip {
    pub id: u64,
    /// Unix seconds, 0 for a migrated clip.
    pub created_at: i64,
    pub seconds: f64,
    /// False for a migrated clip: its embedding is kept, its audio is not.
    pub has_audio: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Person {
    pub id: u64,
    pub name: String,
    pub owner: bool,
    /// From before each Naru had its own voices (`instance: null`).
    pub older: bool,
    pub clips: Vec<Clip>,
}

/// The daemon's library as read.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Library {
    pub model: String,
    pub people: Vec<Person>,
}

/// The daemon's library minus the people of other Naru instances: a person is
/// kept when their `instance` is `instance` or is absent or null
/// (`api.rs::instance_people`).
pub fn instance_people(mut library: Value, instance: Option<&str>) -> Value {
    if let Some(people) = library["people"].as_array_mut() {
        people.retain(|p| match p.get("instance") {
            None | Some(Value::Null) => true,
            Some(other) => other.as_str() == instance,
        });
    }
    library
}

/// The library out of the daemon's JSON.
pub fn parse_library(value: &Value) -> Library {
    let people = value["people"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|p| {
                    Some(Person {
                        id: p["id"].as_u64()?,
                        name: p["name"].as_str()?.to_string(),
                        owner: p["owner"].as_bool().unwrap_or(false),
                        older: matches!(p.get("instance"), Some(Value::Null)),
                        clips: p["clips"]
                            .as_array()
                            .map(|c| {
                                c.iter()
                                    .filter_map(|c| {
                                        Some(Clip {
                                            id: c["id"].as_u64()?,
                                            created_at: c["created_at"].as_i64().unwrap_or(0),
                                            seconds: c["seconds"].as_f64().unwrap_or(0.0),
                                            has_audio: c["has_audio"].as_bool().unwrap_or(false),
                                        })
                                    })
                                    .collect()
                            })
                            .unwrap_or_default(),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    Library {
        model: value["model"].as_str().unwrap_or_default().to_string(),
        people,
    }
}

/// The owner first, then by name (case-insensitively), then by id.
pub fn sort_people(people: &mut [Person]) {
    people.sort_by(|a, b| {
        b.owner
            .cmp(&a.owner)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then(a.id.cmp(&b.id))
    });
}

/// This Naru's people, and the older ones from before instances.
pub fn split_people(people: &[Person]) -> (Vec<Person>, Vec<Person>) {
    people.iter().cloned().partition(|p| !p.older)
}

/// The name to send, or `None` when it is blank: trimmed, inner whitespace
/// collapsed.
pub fn clean_name(name: &str) -> Option<String> {
    let n = name.split_whitespace().collect::<Vec<_>>().join(" ");
    (!n.is_empty()).then_some(n)
}

/// `no clips`, `1 clip`, `3 clips`.
pub fn clip_count(person: &Person) -> String {
    match person.clips.len() {
        0 => "no clips".to_string(),
        1 => "1 clip".to_string(),
        n => format!("{n} clips"),
    }
}

/// `12.4 s`, or `n/a` for a migrated clip that has no length.
pub fn clip_length(clip: &Clip) -> String {
    if clip.seconds > 0.0 {
        format!("{:.1} s", clip.seconds)
    } else {
        "n/a".to_string()
    }
}

/// `YYYY-MM-DD` of unix seconds (UTC).
fn day(secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    // Civil from days (Hinnant).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

/// One clip's line: its day, its length and, when it has none, why it will not
/// play.
pub fn clip_line(clip: &Clip) -> String {
    let when = if clip.created_at > 0 {
        day(clip.created_at)
    } else {
        "migrated".to_string()
    };
    if clip.has_audio {
        format!("{when} · {}", clip_length(clip))
    } else {
        format!("{when} · {} · no audio kept", clip_length(clip))
    }
}

// --- recording rules (voiceEnroll.ts) ----------------------------------------

/// The rate a clip is recorded and uploaded at (`TARGET_SAMPLE_RATE`).
pub const CLIP_RATE: u32 = 16_000;
/// The server needs at least this much audio.
pub const MIN_SECONDS: f64 = 8.0;
/// Stop enables here (the web keeps a margin over [`MIN_SECONDS`]).
pub const STOP_SECONDS: f64 = 9.0;
/// Recording stops by itself here.
pub const TARGET_SECONDS: f64 = 12.0;
/// A take whose loudest sample is below this barely picked anything up.
pub const NEAR_SILENT_DB: f64 = -40.0;
/// Two natural sentences, 24 words: about 9.6 s at 150 wpm.
pub const READ_ALOUD: &str = "Every morning I make coffee and look over the day ahead. Some days \
     are quiet, with a few messages and a walk at lunch.";

/// Whether Stop is enabled yet.
pub fn can_stop(elapsed: f64) -> bool {
    elapsed >= STOP_SECONDS
}

/// Whether the recording should end by itself.
pub fn should_auto_stop(elapsed: f64) -> bool {
    elapsed >= TARGET_SECONDS
}

/// Peak level of `pcm` in dBFS; -120 for silence.
pub fn peak_db(pcm: &[i16]) -> f64 {
    let peak = pcm.iter().map(|&s| i32::from(s).abs()).max().unwrap_or(0);
    if peak == 0 {
        -120.0
    } else {
        (20.0 * (f64::from(peak) / 32768.0).log10()).max(-120.0)
    }
}

pub fn near_silent(db: f64) -> bool {
    db < NEAR_SILENT_DB
}

/// RMS of `pcm` as a fraction of full scale.
pub fn rms(pcm: &[i16]) -> f32 {
    if pcm.is_empty() {
        return 0.0;
    }
    let sum: f64 = pcm.iter().map(|&s| (f64::from(s) / 32768.0).powi(2)).sum();
    (sum / pcm.len() as f64).sqrt() as f32
}

/// A live meter fill, 0..1, for an RMS level (-60 dBFS .. 0 dBFS).
pub fn meter_fraction(rms: f32) -> f32 {
    if rms <= 0.0 {
        return 0.0;
    }
    ((20.0 * rms.log10() + 60.0) / 60.0).clamp(0.0, 1.0)
}

/// The next meter value: jumps up to `target`, falls back gradually.
pub fn meter_step(prev: f32, target: f32) -> f32 {
    target.max(prev * 0.8)
}

/// `m:ss`.
pub fn clock(seconds: f64) -> String {
    let s = seconds.max(0.0).floor() as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

/// `pcm` (mono s16le) as a 44-byte-header WAV.
pub fn encode_wav(pcm: &[i16], rate: u32) -> Vec<u8> {
    let data = (pcm.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + pcm.len() * 2);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data.to_le_bytes());
    for s in pcm {
        out.extend_from_slice(&s.to_le_bytes());
    }
    out
}

/// A 16-bit PCM WAV as mono samples and their rate (channels averaged). A data
/// chunk that claims more than the file holds is read to the end.
pub fn decode_wav(bytes: &[u8]) -> Result<(Vec<i16>, u32), String> {
    let bad = || "not a 16-bit PCM WAV".to_string();
    if bytes.len() < 12 || &bytes[..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(bad());
    }
    let (mut channels, mut rate, mut bits, mut format) = (0usize, 0u32, 0u16, 0u16);
    let mut at = 12;
    while at + 8 <= bytes.len() {
        let id = &bytes[at..at + 4];
        let len = u32::from_le_bytes([bytes[at + 4], bytes[at + 5], bytes[at + 6], bytes[at + 7]])
            as usize;
        let body = at + 8;
        let end = body.saturating_add(len).min(bytes.len());
        if id == b"fmt " && end - body >= 16 {
            let f = &bytes[body..end];
            format = u16::from_le_bytes([f[0], f[1]]);
            channels = usize::from(u16::from_le_bytes([f[2], f[3]]));
            rate = u32::from_le_bytes([f[4], f[5], f[6], f[7]]);
            bits = u16::from_le_bytes([f[14], f[15]]);
        } else if id == b"data" {
            if format != 1 || bits != 16 || channels == 0 || rate == 0 {
                return Err(bad());
            }
            let pcm = bytes[body..end]
                .chunks_exact(2 * channels)
                .map(|frame| {
                    let sum: i32 = frame
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|b| i32::from(i16::from_le_bytes(*b)))
                        .sum();
                    (sum / channels as i32) as i16
                })
                .collect();
            return Ok((pcm, rate));
        }
        at = body.saturating_add(len).saturating_add(len & 1);
    }
    Err(bad())
}

/// A daemon answer that is not a 2xx as `<code>: naru-audio: <message>`
/// (`voice_refusal`).
pub fn refusal(status: u16, body: &[u8]) -> String {
    let said = serde_json::from_slice::<Value>(body)
        .ok()
        .and_then(|v| v["error"]["message"].as_str().map(String::from))
        .unwrap_or_else(|| format!("answered HTTP {status}"));
    let code = match status {
        400 | 413 | 415 | 422 => "validation",
        404 => "not_found",
        _ => "unavailable",
    };
    format!("{code}: naru-audio: {said}")
}

/// One call to naru-audio's speaker routes: the answer's bytes, or the message.
fn request_bytes(
    method: &str,
    path: &str,
    form: Option<(String, Vec<u8>)>,
) -> Result<Vec<u8>, String> {
    let url = config::audio_url().map_err(|m| format!("unavailable: {m}"))?;
    // A debug build never reaches the real daemon (a write would change the
    // real speaker library).
    crate::guard::check_audio(&url)?;
    let answer = audio::speaker_request(&url, method, path, form)
        .map_err(|m| format!("unavailable: {m}"))?;
    if (200..300).contains(&answer.status) {
        Ok(answer.body)
    } else {
        Err(refusal(answer.status, &answer.body))
    }
}

/// [`request_bytes`] with a JSON body, the answer read as JSON.
fn request(method: &str, path: &str, body: Option<Value>) -> Result<Value, String> {
    let form = body.map(|v| ("application/json".to_string(), v.to_string().into_bytes()));
    request_bytes(method, path, form).map(|b| serde_json::from_slice(&b).unwrap_or(Value::Null))
}

const PEOPLE: &str = "/v1/audio/speaker/people";

fn read_library() -> Result<Library, String> {
    crate::guard::check_config()?;
    let raw = request("GET", PEOPLE, None)?;
    let instance = config::instance_id().ok();
    let mut library = parse_library(&instance_people(raw, instance.as_deref()));
    sort_people(&mut library.people);
    Ok(library)
}

/// A write on its way.
enum Op {
    Add {
        name: String,
        owner: bool,
    },
    DeletePerson(u64),
    DeleteClip(u64, u64),
    /// The WAV of a take, for a person.
    AddClip(u64, Vec<u8>),
    Guard(bool),
}

/// How the app gets its capture and playback devices: `devices::open_default`,
/// or a stand-in a test sets.
pub use crate::audio::IoFactory;

/// What the capture thread hands the UI.
#[derive(Default)]
struct Shared {
    pcm: Vec<i16>,
    /// Loudest chunk RMS since the UI last looked.
    window_rms: f32,
    done: bool,
    error: Option<String>,
}

/// A finished recording, not yet saved.
#[derive(Clone, Debug, PartialEq)]
pub struct Take {
    pcm: Vec<i16>,
    pub seconds: f64,
    pub peak: f64,
}

enum Phase {
    /// Open, nothing recorded.
    Idle,
    Recording {
        shared: Arc<Mutex<Shared>>,
        stop: Arc<AtomicBool>,
        elapsed: f64,
        level: f32,
    },
    Taken(Take),
}

/// One person's clip recorder, open under their row.
struct Recorder {
    person: u64,
    phase: Phase,
    problem: Option<String>,
}

/// A clip playing.
struct Playing {
    person: u64,
    clip: u64,
    stop: Arc<AtomicBool>,
    done: Arc<AtomicBool>,
    error: Arc<Mutex<Option<String>>>,
}

/// The People section's state.
#[derive(Default)]
pub struct People {
    seq: u64,
    loaded: Option<Result<Library, String>>,
    guard: Option<Result<bool, String>>,
    name: Option<Entity<InputState>>,
    owner: bool,
    busy: bool,
    error: Option<String>,
    status: Save,
    _sub: Option<Subscription>,
    io: Option<IoFactory>,
    out: Option<OutFactory>,
    /// Bumped by each start and cancel, so an older tick ends.
    rec_seq: u64,
    rec: Option<Recorder>,
    play_seq: u64,
    playing: Option<Playing>,
}

/// Records from `io` into `shared` until `stop`, on its own thread (a cpal
/// stream is not `Send`, so the devices are opened here).
fn capture(io: IoFactory, shared: Arc<Mutex<Shared>>, stop: Arc<AtomicBool>) {
    std::thread::spawn(move || {
        let mut io = match io() {
            Ok(io) => io,
            Err(e) => {
                let mut s = shared.lock().unwrap();
                s.error = Some(e);
                s.done = true;
                return;
            }
        };
        // What was captured before this start is not the take.
        io.captured();
        loop {
            std::thread::sleep(Duration::from_millis(50));
            let stopping = stop.load(Ordering::SeqCst);
            let chunk = io.captured();
            {
                let mut s = shared.lock().unwrap();
                s.window_rms = s.window_rms.max(rms(&chunk));
                s.pcm.extend(chunk);
            }
            if stopping {
                break;
            }
        }
        shared.lock().unwrap().done = true;
    });
}

/// Fetches, decodes and plays a kept clip on its own thread; ends when it has
/// been heard, `stop` is set or something failed (then `error` says what).
fn play(out: OutFactory, path: String, p: &Playing) {
    let (stop, done, error) = (p.stop.clone(), p.done.clone(), p.error.clone());
    std::thread::spawn(move || {
        let heard = (|| {
            let bytes = request_bytes("GET", &path, None)?;
            let (pcm, rate) = decode_wav(&bytes)?;
            // Output only: playing a clip never opens the microphone.
            let mut out = out()?;
            let mut samples = Vec::new();
            Resampler::new(rate, out.rate()).process(&to_f32(&pcm), &mut samples);
            out.push(&samples);
            while !stop.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(50));
                if out.queued() == 0 {
                    // The last buffer is still sounding.
                    std::thread::sleep(Duration::from_millis(300));
                    break;
                }
            }
            Ok::<(), String>(())
        })();
        if let Err(e) = heard {
            *error.lock().unwrap() = Some(e);
        }
        done.store(true, Ordering::SeqCst);
    });
}

impl People {
    /// Test seam: the devices to record from and play to.
    pub fn set_io(&mut self, io: IoFactory) {
        self.io = Some(io);
    }
    /// Test seam: the output a kept clip is played to.
    pub fn set_out(&mut self, out: OutFactory) {
        self.out = Some(out);
    }
    fn out(&self) -> OutFactory {
        self.out
            .clone()
            .unwrap_or_else(|| Arc::new(super::voice_audio::open_output))
    }
    fn io(&self) -> IoFactory {
        self.io
            .clone()
            .unwrap_or_else(|| Arc::new(crate::devices::open_default))
    }
    /// The person whose recorder is open.
    pub fn recorder_person(&self) -> Option<u64> {
        self.rec.as_ref().map(|r| r.person)
    }
    /// The clip playing, as (person, clip).
    pub fn playing(&self) -> Option<(u64, u64)> {
        self.playing.as_ref().map(|p| (p.person, p.clip))
    }
    pub fn loaded(&self) -> bool {
        matches!(self.loaded, Some(Ok(_)))
    }
    pub fn people(&self) -> &[Person] {
        match &self.loaded {
            Some(Ok(l)) => &l.people,
            _ => &[],
        }
    }
    pub fn guard(&self) -> Option<bool> {
        match &self.guard {
            Some(Ok(g)) => Some(*g),
            _ => None,
        }
    }
    pub fn busy(&self) -> bool {
        self.busy
    }
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }
    pub fn status(&self) -> &Save {
        &self.status
    }
}

impl Main {
    /// Test seam: the devices a clip is recorded from.
    pub fn set_clip_io(&mut self, io: IoFactory) {
        self.prefs.people.set_io(io);
    }

    /// Test seam: the output a kept clip is played to.
    pub fn set_clip_out(&mut self, out: OutFactory) {
        self.prefs.people.set_out(out);
    }

    pub(crate) fn load_people(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.prefs.people.seq += 1;
        let seq = self.prefs.people.seq;
        let task = cx.background_spawn(async move {
            let library = read_library();
            let guard = crate::guard::check_config().and_then(|()| config::voice_guard());
            (library, guard)
        });
        cx.spawn_in(window, async move |this, cx| {
            let (library, guard) = task.await;
            this.update_in(cx, |this, window, cx| {
                let p = &mut this.prefs.people;
                if p.seq != seq {
                    return;
                }
                // A failed read keeps what is shown.
                match library {
                    Err(e) if matches!(p.loaded, Some(Ok(_))) => {
                        eprintln!("naru-desktop: voice library reload failed: {e}")
                    }
                    library => p.loaded = Some(library),
                }
                p.guard = Some(guard);
                if p.name.is_none() {
                    let input = cx.new(|cx| InputState::new(window, cx).placeholder("new person"));
                    p._sub = Some(cx.subscribe_in(
                        &input,
                        window,
                        |this, _, e: &InputEvent, window, cx| {
                            if matches!(e, InputEvent::PressEnter { .. }) {
                                this.add_person(window, cx);
                            }
                            cx.notify();
                        },
                    ));
                    p.name = Some(input);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn people_write(&mut self, op: Op, window: &Window, cx: &mut Context<Self>) {
        let p = &mut self.prefs.people;
        if p.busy {
            return;
        }
        p.busy = true;
        p.error = None;
        let is_add = matches!(op, Op::Add { .. });
        let is_clip = matches!(op, Op::AddClip(..));
        let task = cx.background_spawn(async move {
            crate::guard::check_config()?;
            match op {
                Op::Add { name, owner } => {
                    let mut sent = json!({ "name": name });
                    if owner {
                        sent["owner"] = json!(true);
                    }
                    if let Ok(instance) = config::instance_id() {
                        sent["instance"] = json!(instance);
                    }
                    request("POST", PEOPLE, Some(sent)).map(drop)
                }
                Op::DeletePerson(id) => {
                    request("DELETE", &format!("{PEOPLE}/{id}"), None).map(drop)
                }
                Op::DeleteClip(id, clip) => {
                    request("DELETE", &format!("{PEOPLE}/{id}/clips/{clip}"), None).map(drop)
                }
                Op::AddClip(id, wav) => request_bytes(
                    "POST",
                    &format!("{PEOPLE}/{id}/clips"),
                    Some(audio::speaker_clip_form(&wav)),
                )
                .map(drop),
                Op::Guard(live) => {
                    let updates = std::collections::HashMap::from([(
                        config::LIVE_VOICE_GUARD.to_string(),
                        Some(json!(live)),
                    )]);
                    locked(|| config::save_live(&updates)).map_err(save_error)
                }
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let done = task.await;
            this.update_in(cx, |this, window, cx| {
                let p = &mut this.prefs.people;
                p.busy = false;
                match done {
                    Ok(()) => {
                        if is_clip {
                            p.rec = None;
                        }
                        if is_add {
                            p.owner = false;
                            if let Some(n) = &p.name {
                                n.update(cx, |i, cx| i.set_value("", window, cx));
                            }
                        }
                    }
                    Err(e) => p.error = Some(e),
                }
                // Success or failure, show what the daemon holds.
                this.load_people(window, cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Opens `person`'s recorder, unless one is open already.
    fn open_recorder(&mut self, person: u64, cx: &mut Context<Self>) {
        let p = &mut self.prefs.people;
        if p.rec.is_some() {
            return;
        }
        p.rec = Some(Recorder {
            person,
            phase: Phase::Idle,
            problem: None,
        });
        cx.notify();
    }

    /// Leaving the Voice tab: closes the recorder and silences a clip.
    pub(crate) fn stop_people_audio(&mut self, cx: &mut Context<Self>) {
        self.cancel_recorder(cx);
        let p = &mut self.prefs.people;
        p.play_seq += 1;
        if let Some(old) = p.playing.take() {
            old.stop.store(true, Ordering::SeqCst);
        }
    }

    /// Closes the recorder, cutting a recording short without keeping it.
    fn cancel_recorder(&mut self, cx: &mut Context<Self>) {
        let p = &mut self.prefs.people;
        p.rec_seq += 1;
        if let Some(Recorder {
            phase: Phase::Recording { stop, .. },
            ..
        }) = &p.rec
        {
            stop.store(true, Ordering::SeqCst);
        }
        p.rec = None;
        cx.notify();
    }

    /// Starts (or restarts) capturing for the open recorder.
    fn start_recording(&mut self, window: &Window, cx: &mut Context<Self>) {
        let io = self.prefs.people.io();
        let p = &mut self.prefs.people;
        let Some(rec) = &mut p.rec else {
            return;
        };
        if matches!(rec.phase, Phase::Recording { .. }) {
            return;
        }
        let shared = Arc::new(Mutex::new(Shared::default()));
        let stop = Arc::new(AtomicBool::new(false));
        capture(io, shared.clone(), stop.clone());
        rec.problem = None;
        rec.phase = Phase::Recording {
            shared,
            stop,
            elapsed: 0.0,
            level: 0.0,
        };
        p.rec_seq += 1;
        let seq = p.rec_seq;
        let executor = cx.background_executor().clone();
        cx.spawn_in(window, async move |this, cx| {
            loop {
                executor.timer(Duration::from_millis(100)).await;
                let keep = this.update_in(cx, |this, _, cx| {
                    let p = &mut this.prefs.people;
                    let Some(Recorder { phase, problem, .. }) = &mut p.rec else {
                        return false;
                    };
                    if p.rec_seq != seq {
                        return false;
                    }
                    let Phase::Recording {
                        shared,
                        stop,
                        elapsed,
                        level,
                    } = phase
                    else {
                        return false;
                    };
                    let (secs, window_rms, done, error) = {
                        let mut s = shared.lock().unwrap();
                        let window_rms = std::mem::take(&mut s.window_rms);
                        (
                            s.pcm.len() as f64 / f64::from(CLIP_RATE),
                            window_rms,
                            s.done,
                            s.error.clone(),
                        )
                    };
                    // Length of what will be saved, not the wall clock.
                    *elapsed = secs;
                    *level = meter_step(*level, meter_fraction(window_rms));
                    if should_auto_stop(secs) {
                        stop.store(true, Ordering::SeqCst);
                    }
                    let keep = if let Some(e) = error {
                        *problem = Some(format!("Could not open the microphone: {e}"));
                        *phase = Phase::Idle;
                        false
                    } else if done {
                        let pcm = std::mem::take(&mut shared.lock().unwrap().pcm);
                        *phase = Phase::Taken(Take {
                            seconds: pcm.len() as f64 / f64::from(CLIP_RATE),
                            peak: peak_db(&pcm),
                            pcm,
                        });
                        false
                    } else {
                        true
                    };
                    cx.notify();
                    keep
                });
                if !matches!(keep, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    /// Ends the recording; the take appears on the next tick.
    fn stop_recording(&mut self) {
        if let Some(Recorder {
            phase: Phase::Recording { stop, elapsed, .. },
            ..
        }) = &self.prefs.people.rec
            && can_stop(*elapsed)
        {
            stop.store(true, Ordering::SeqCst);
        }
    }

    fn save_clip(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(Recorder {
            person,
            phase: Phase::Taken(take),
            ..
        }) = &self.prefs.people.rec
        else {
            return;
        };
        if take.seconds < MIN_SECONDS || near_silent(take.peak) {
            return;
        }
        let op = Op::AddClip(*person, encode_wav(&take.pcm, CLIP_RATE));
        self.people_write(op, window, cx);
    }

    /// Plays a kept clip, or stops it when it is the one playing.
    fn play_clip(&mut self, person: u64, clip: u64, window: &Window, cx: &mut Context<Self>) {
        let p = &mut self.prefs.people;
        p.play_seq += 1;
        let seq = p.play_seq;
        if let Some(old) = p.playing.take() {
            old.stop.store(true, Ordering::SeqCst);
            if (old.person, old.clip) == (person, clip) {
                cx.notify();
                return;
            }
        }
        p.error = None;
        let playing = Playing {
            person,
            clip,
            stop: Arc::new(AtomicBool::new(false)),
            done: Arc::new(AtomicBool::new(false)),
            error: Arc::new(Mutex::new(None)),
        };
        play(
            p.out(),
            format!("{PEOPLE}/{person}/clips/{clip}/audio"),
            &playing,
        );
        let (done, error) = (playing.done.clone(), playing.error.clone());
        p.playing = Some(playing);
        let executor = cx.background_executor().clone();
        cx.spawn_in(window, async move |this, cx| {
            loop {
                executor.timer(Duration::from_millis(100)).await;
                if !done.load(Ordering::SeqCst) {
                    if !matches!(
                        this.update_in(cx, |this, _, _| this.prefs.people.play_seq == seq),
                        Ok(true)
                    ) {
                        break;
                    }
                    continue;
                }
                this.update_in(cx, |this, _, cx| {
                    let p = &mut this.prefs.people;
                    if p.play_seq == seq {
                        p.playing = None;
                        if let Some(e) = error.lock().unwrap().take() {
                            p.error = Some(format!("Could not play that clip: {e}"));
                        }
                        cx.notify();
                    }
                })
                .ok();
                break;
            }
        })
        .detach();
        cx.notify();
    }

    fn add_person(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(input) = &self.prefs.people.name else {
            return;
        };
        let Some(name) = clean_name(&input.read(cx).value()) else {
            return;
        };
        let owner = self.prefs.people.owner;
        self.people_write(Op::Add { name, owner }, window, cx);
    }
}

/// The open recorder, drawn under its person (`.voice-people-recorder`).
fn recorder_panel(main: &WeakEntity<Main>, p: &People, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let Some(rec) = &p.rec else {
        return div().into_any_element();
    };
    let busy = p.busy;
    let btn =
        |id: &str, text: &str, enabled: bool, f: fn(&mut Main, &Window, &mut Context<Main>)| {
            let m = main.clone();
            button(id.to_string(), text, false, enabled, cx).on_click(move |_, window, cx| {
                m.update(cx, |m, cx| f(m, window, cx)).ok();
            })
        };
    let cancel = btn("prefs-rec-cancel", "cancel", !busy, |m, _, cx| {
        m.cancel_recorder(cx)
    });
    let start = |text: &str, id: &str| {
        btn(id, text, !busy, |m, window, cx| {
            m.start_recording(window, cx)
        })
    };
    let (body, buttons) = match &rec.phase {
        Phase::Idle => (
            None,
            div()
                .flex()
                .gap_2()
                .child(start("record", "prefs-rec-start"))
                .child(cancel),
        ),
        Phase::Recording { elapsed, level, .. } => {
            let stop_text = if can_stop(*elapsed) {
                "stop".to_string()
            } else {
                format!("stop (from {} s)", STOP_SECONDS as u32)
            };
            let sm = main.clone();
            (
                Some(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            tagged(
                                "prefs-rec-meter".to_string(),
                                format!("microphone level {:.0}%", level * 100.0),
                            )
                            .role(Role::ProgressIndicator)
                            .w(px(240.))
                            .h(px(8.))
                            .rounded(theme.radius)
                            .bg(theme.muted)
                            .child(
                                div()
                                    .h_full()
                                    .w(px(240. * level))
                                    .rounded(theme.radius)
                                    .bg(theme.primary),
                            ),
                        )
                        .child(label(
                            "prefs-rec-clock",
                            format!("{} / {}", clock(*elapsed), clock(TARGET_SECONDS)),
                        ))
                        .child(label("prefs-rec-script", READ_ALOUD.to_string())),
                ),
                div().flex().gap_2().child(
                    button(
                        "prefs-rec-stop".to_string(),
                        &stop_text,
                        false,
                        can_stop(*elapsed),
                        cx,
                    )
                    .on_click(move |_, _, cx| {
                        sm.update(cx, |m, cx| {
                            m.stop_recording();
                            cx.notify();
                        })
                        .ok();
                    }),
                ),
            )
        }
        Phase::Taken(take) => {
            let short = take.seconds < MIN_SECONDS;
            let silent = near_silent(take.peak);
            (
                Some(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(label(
                            "prefs-rec-take",
                            format!(
                                "Recorded {}; peak level {:.0} dBFS.",
                                clock(take.seconds),
                                take.peak
                            ),
                        ))
                        .when(short, |d| {
                            d.child(error_label(
                                "prefs-rec-short",
                                format!(
                                    "That is shorter than the {} seconds needed. Record again.",
                                    MIN_SECONDS as u32
                                ),
                                cx,
                            ))
                        })
                        .when(silent, |d| {
                            d.child(error_label(
                                "prefs-rec-silent",
                                "Your mic barely picked anything up — check the input device / \
                                 mic permission."
                                    .to_string(),
                                cx,
                            ))
                        }),
                ),
                div()
                    .flex()
                    .gap_2()
                    .child(btn(
                        "prefs-rec-save",
                        if busy { "saving…" } else { "save clip" },
                        !busy && !short && !silent,
                        |m, window, cx| m.save_clip(window, cx),
                    ))
                    .child(start("re-record", "prefs-rec-redo"))
                    .child(cancel),
            )
        }
    };
    div()
        .flex()
        .flex_col()
        .gap_1()
        .pl_4()
        .child(muted(
            format!(
                "Read the text aloud at a normal pace; it stops by itself at {} s. One clip works \
                 for every mic.",
                TARGET_SECONDS as u32
            ),
            cx,
        ))
        .when_some(body, |d, b| d.child(b))
        .when_some(rec.problem.clone(), |d, e| {
            d.child(error_label("prefs-rec-problem", e, cx))
        })
        .when_some(p.error.clone(), |d, e| {
            d.child(error_label("prefs-people-error", e, cx))
        })
        .child(buttons)
        .into_any_element()
}

pub fn render(main: &WeakEntity<Main>, prefs: &super::Prefs, cx: &App) -> AnyElement {
    let p = &prefs.people;
    let theme = cx.theme();
    let title = heading_h("People", cx);
    let (Some(Ok(library)), Some(name)) = (&p.loaded, &p.name) else {
        let error = match &p.loaded {
            Some(Err(e)) => Some(e.as_str()),
            _ => None,
        };
        return div()
            .flex()
            .flex_col()
            .gap_2()
            .child(title)
            .child(super::unloaded("prefs-people", error, cx))
            .into_any_element();
    };
    let busy = p.busy;
    let (mine, older) = split_people(&library.people);
    let person_row = |person: &Person| {
        let id = person.id;
        let rm = main.clone();
        let add_clip = main.clone();
        let clips = person.clips.iter().map(|clip| {
            let cid = clip.id;
            let rm = main.clone();
            let pm = main.clone();
            let sounding = p.playing() == Some((id, cid));
            div()
                .flex()
                .items_center()
                .gap_2()
                .pl_4()
                .child(
                    label(&format!("prefs-clip-{id}-{cid}"), clip_line(clip))
                        .text_color(theme.muted_foreground),
                )
                .when(clip.has_audio, |d| {
                    d.child(
                        button(
                            format!("prefs-clip-{id}-{cid}-play"),
                            if sounding { "stop" } else { "play" },
                            false,
                            true,
                            cx,
                        )
                        .on_click(move |_, window, cx| {
                            pm.update(cx, |m, cx| m.play_clip(id, cid, window, cx)).ok();
                        }),
                    )
                })
                .child(
                    button(
                        format!("prefs-clip-{id}-{cid}-delete"),
                        "delete",
                        false,
                        !busy,
                        cx,
                    )
                    .on_click(move |_, window, cx| {
                        rm.update(cx, |m, cx| {
                            m.people_write(Op::DeleteClip(id, cid), window, cx)
                        })
                        .ok();
                    }),
                )
        });
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(label(
                        &format!("prefs-person-{id}"),
                        format!(
                            "{}{} · {}",
                            person.name,
                            if person.owner { " (me)" } else { "" },
                            clip_count(person)
                        ),
                    ))
                    .child(
                        button(
                            format!("prefs-person-{id}-add-clip"),
                            "add clip",
                            false,
                            !busy && p.rec.is_none(),
                            cx,
                        )
                        .on_click(move |_, _, cx| {
                            add_clip.update(cx, |m, cx| m.open_recorder(id, cx)).ok();
                        }),
                    )
                    .child(
                        button(
                            format!("prefs-person-{id}-delete"),
                            "delete",
                            false,
                            !busy,
                            cx,
                        )
                        .on_click(move |_, window, cx| {
                            rm.update(cx, |m, cx| m.people_write(Op::DeletePerson(id), window, cx))
                                .ok();
                        }),
                    ),
            )
            .when(p.recorder_person() == Some(id), |d| {
                d.child(recorder_panel(main, p, cx))
            })
            .children(clips)
    };
    let (add, own) = (main.clone(), main.clone());
    let owner = p.owner;
    let guard = p.guard();
    let guard_switch = main.clone();
    div()
        .flex()
        .flex_col()
        .gap_2()
        .child(title)
        .child(muted(
            format!(
                "Who naru-audio knows by voice{}. Mark one person as \"me\": the live voice guard \
                 and ambient listening tell speakers apart by these voiceprints.",
                if library.model.is_empty() {
                    String::new()
                } else {
                    format!(" (model {})", library.model)
                }
            ),
            cx,
        ))
        .when(mine.is_empty(), |d| {
            d.child(
                label("prefs-people-empty", "No people yet.".to_string())
                    .text_color(theme.muted_foreground),
            )
        })
        .children(mine.iter().map(person_row))
        .when(!older.is_empty(), |d| {
            d.child(heading_h("From before each Naru had its own voices", cx))
                .children(older.iter().map(person_row))
        })
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .w(px(240.))
                        .child(line_input("prefs-people-name", "new person", name)),
                )
                .child(
                    super::switch("prefs-people-owner", "This is me", owner, cx).on_click(
                        move |_, _, cx| {
                            own.update(cx, |m, cx| {
                                m.prefs.people.owner = !m.prefs.people.owner;
                                cx.notify();
                            })
                            .ok();
                        },
                    ),
                )
                .child(
                    button(
                        "prefs-people-add".to_string(),
                        "add person",
                        false,
                        !busy,
                        cx,
                    )
                    .on_click(move |_, window, cx| {
                        add.update(cx, |m, cx| m.add_person(window, cx)).ok();
                    }),
                ),
        )
        .when(p.rec.is_none(), |d| {
            d.when_some(p.error.clone(), |d, e| {
                d.child(error_label("prefs-people-error", e, cx))
            })
        })
        .child(heading_h("Live voice guard", cx))
        .child(muted(
            "When on, a live conversation on this Naru drops speech that is not the person marked \
             \"me\": only segments of 2 s or longer, and only once \"me\" has a clip. The switch \
             and \"me\" are this Naru's own: another Naru sharing naru-audio keeps its own. \
             Ambient listening tags who spoke from the voiceprints either way.",
            cx,
        ))
        .child(match guard {
            Some(on) => super::switch("prefs-guard", "Voice guard", on, cx)
                .on_click(move |_, window, cx| {
                    guard_switch
                        .update(cx, |m, cx| m.people_write(Op::Guard(!on), window, cx))
                        .ok();
                })
                .into_any_element(),
            None => error_label(
                "prefs-guard-error",
                match &p.guard {
                    Some(Err(e)) => e.clone(),
                    _ => "Loading…".to_string(),
                },
                cx,
            )
            .into_any_element(),
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn library() -> Value {
        json!({
            "model": "wespeaker",
            "people": [
                {"id": 3, "name": "zed", "owner": false, "instance": "other", "clips": []},
                {"id": 2, "name": "Bob", "owner": false, "instance": "mine", "clips": [
                    {"id": 7, "created_at": 1_700_000_000, "seconds": 12.44, "has_audio": true},
                    {"id": 8, "seconds": 0, "has_audio": false}
                ]},
                {"id": 1, "name": "alice", "owner": true, "instance": null, "clips": []},
                {"id": 4, "name": "old", "owner": false, "clips": []}
            ]
        })
    }

    #[test]
    fn another_instances_people_are_left_out() {
        let kept = instance_people(library(), Some("mine"));
        let ids: Vec<u64> = kept["people"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["id"].as_u64().unwrap())
            .collect();
        assert_eq!(ids, [2, 1, 4]);
        // With no instance id, only the legacy ones survive.
        let kept = instance_people(library(), None);
        let ids: Vec<u64> = kept["people"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["id"].as_u64().unwrap())
            .collect();
        assert_eq!(ids, [1, 4]);
    }

    #[test]
    fn the_library_is_read_sorted_and_split() {
        let mut lib = parse_library(&instance_people(library(), Some("mine")));
        assert_eq!(lib.model, "wespeaker");
        sort_people(&mut lib.people);
        let names: Vec<&str> = lib.people.iter().map(|p| p.name.as_str()).collect();
        // The owner first, then by name ignoring case.
        assert_eq!(names, ["alice", "Bob", "old"]);
        let (mine, older) = split_people(&lib.people);
        // `instance: null` is older; an absent key is this Naru's.
        assert_eq!(older.iter().map(|p| p.id).collect::<Vec<_>>(), [1]);
        assert_eq!(mine.iter().map(|p| p.id).collect::<Vec<_>>(), [2, 4]);
    }

    #[test]
    fn clips_are_counted_and_described() {
        let lib = parse_library(&instance_people(library(), Some("mine")));
        let bob = lib.people.iter().find(|p| p.name == "Bob").unwrap();
        assert_eq!(clip_count(bob), "2 clips");
        assert_eq!(
            clip_count(&lib.people.iter().find(|p| p.id == 4).unwrap().clone()),
            "no clips"
        );
        let one = Person {
            clips: bob.clips[..1].to_vec(),
            ..bob.clone()
        };
        assert_eq!(clip_count(&one), "1 clip");
        assert_eq!(clip_line(&bob.clips[0]), "2023-11-14 · 12.4 s");
        assert_eq!(clip_line(&bob.clips[1]), "migrated · n/a · no audio kept");
    }

    #[test]
    fn a_name_is_collapsed_or_refused_when_blank() {
        assert_eq!(clean_name("  Ann   Lee "), Some("Ann Lee".to_string()));
        assert_eq!(clean_name("  \t "), None);
    }

    #[test]
    fn a_daemon_refusal_reads_with_its_code_and_message() {
        assert_eq!(
            refusal(422, br#"{"error":{"message":"clip too short"}}"#),
            "validation: naru-audio: clip too short"
        );
        assert_eq!(
            refusal(404, b"nope"),
            "not_found: naru-audio: answered HTTP 404"
        );
        assert_eq!(
            refusal(500, b""),
            "unavailable: naru-audio: answered HTTP 500"
        );
    }

    #[test]
    fn stop_enables_at_nine_seconds_and_the_take_ends_at_twelve() {
        assert!(!can_stop(8.99) && can_stop(9.0));
        assert!(!should_auto_stop(11.9) && should_auto_stop(12.0));
        assert_eq!(clock(0.0), "0:00");
        assert_eq!(clock(9.9), "0:09");
        assert_eq!(clock(72.0), "1:12");
        assert_eq!(clock(-3.0), "0:00");
    }

    #[test]
    fn the_peak_is_dbfs_and_a_quiet_take_is_near_silent() {
        assert_eq!(peak_db(&[]), -120.0);
        assert_eq!(peak_db(&[0, 0]), -120.0);
        assert!((peak_db(&[-16384, 3]) - (-6.02)).abs() < 0.01);
        assert!(near_silent(peak_db(&[200])));
        assert!(!near_silent(peak_db(&[2000])));
        // Exactly -40 dBFS is not below the floor.
        assert!(!near_silent(-40.0) && near_silent(-40.1));
    }

    #[test]
    fn the_meter_maps_minus_sixty_to_zero_dbfs_and_falls_gradually() {
        assert_eq!(meter_fraction(0.0), 0.0);
        assert_eq!(meter_fraction(1e-6), 0.0);
        assert_eq!(meter_fraction(2.0), 1.0);
        assert!((meter_fraction(0.1) - 2.0 / 3.0).abs() < 1e-4);
        assert_eq!(meter_step(0.2, 0.9), 0.9);
        assert!((meter_step(1.0, 0.0) - 0.8).abs() < 1e-6);
        assert!((rms(&[16384, -16384]) - 0.5).abs() < 1e-6);
        assert_eq!(rms(&[]), 0.0);
    }

    #[test]
    fn a_wav_round_trips_and_a_foreign_one_is_refused() {
        let pcm = vec![0i16, 1, -1, 32767, -32768];
        let wav = encode_wav(&pcm, 16_000);
        assert_eq!(wav.len(), 44 + 10);
        assert_eq!(&wav[..4], b"RIFF");
        assert_eq!(decode_wav(&wav), Ok((pcm.clone(), 16_000)));
        // Stereo is averaged to mono.
        let mut stereo = encode_wav(&[100, 300, -50, 50], 8_000);
        stereo[22] = 2;
        assert_eq!(decode_wav(&stereo), Ok((vec![200, 0], 8_000)));
        // A data chunk longer than the file reads to the end.
        let mut cut = encode_wav(&pcm, 16_000);
        cut.truncate(44 + 4);
        assert_eq!(decode_wav(&cut).unwrap().0, [0, 1]);
        // A chunk before `data` is skipped.
        let mut extra = wav[..36].to_vec();
        extra.extend_from_slice(b"LIST\x02\x00\x00\x00ab");
        extra.extend_from_slice(&wav[36..]);
        assert_eq!(decode_wav(&extra).unwrap().0, pcm);
        assert!(decode_wav(b"nope").is_err());
        let mut float = wav.clone();
        float[20] = 3;
        assert!(decode_wav(&float).is_err());
    }

    #[test]
    fn a_day_is_the_utc_date_of_unix_seconds() {
        assert_eq!(day(0), "1970-01-01");
        assert_eq!(day(1_700_000_000), "2023-11-14");
        assert_eq!(day(951_782_400), "2000-02-29");
    }
}
