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
//! **Not ported**: recording or uploading a clip (microphone and the Mac
//! app's recorder), clip playback, renaming a person or moving "me", and
//! copying a person from before instances.

use super::{Save, button, error_label, heading_h, label, line_input, locked, muted, save_error};
use crate::Main;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, Subscription, WeakEntity, Window, div, px,
};
use gpui_component::ActiveTheme;
use gpui_component::input::{InputEvent, InputState};
use naru::core::audio;
use naru::core::config;
use serde_json::{Value, json};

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

/// One call to naru-audio's speaker routes: the JSON answer, or the message.
fn request(method: &str, path: &str, body: Option<Value>) -> Result<Value, String> {
    let url = config::audio_url().map_err(|m| format!("unavailable: {m}"))?;
    // A debug build never reaches the real daemon (a write would change the
    // real speaker library).
    crate::guard::check_audio(&url)?;
    let form = body.map(|v| ("application/json".to_string(), v.to_string().into_bytes()));
    let answer = audio::speaker_request(&url, method, path, form)
        .map_err(|m| format!("unavailable: {m}"))?;
    if (200..300).contains(&answer.status) {
        Ok(serde_json::from_slice(&answer.body).unwrap_or(Value::Null))
    } else {
        Err(refusal(answer.status, &answer.body))
    }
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
    Add { name: String, owner: bool },
    DeletePerson(u64),
    DeleteClip(u64, u64),
    Guard(bool),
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
}

impl People {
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
        let clips = person.clips.iter().map(|clip| {
            let cid = clip.id;
            let rm = main.clone();
            div()
                .flex()
                .items_center()
                .gap_2()
                .pl_4()
                .child(
                    label(&format!("prefs-clip-{id}-{cid}"), clip_line(clip))
                        .text_color(theme.muted_foreground),
                )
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
        .when_some(p.error.clone(), |d, e| {
            d.child(error_label("prefs-people-error", e, cx))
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
    fn a_day_is_the_utc_date_of_unix_seconds() {
        assert_eq!(day(0), "1970-01-01");
        assert_eq!(day(1_700_000_000), "2023-11-14");
        assert_eq!(day(951_782_400), "2000-02-29");
    }
}
