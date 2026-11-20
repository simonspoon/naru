//! The Ambient screen (task 2907): the `ambient` route, a port of
//! `frontend/src/pages/AmbientView.tsx` (`docs/live.md`, "The Ambient view").
//! What the audio server's ambient listener heard in the last couple of
//! minutes, newest at the bottom.
//!
//! The lines live only in naru-audio's in-memory ring, which serve relays as
//! `GET /api/live/ambient/log`; audio stays in serve (`docs/desktop.md`,
//! Rules), so the screen polls that relay every [`TICK`] while it is open and
//! keeps nothing. Whether the listener is on is the live session's `ambient`
//! (`null` until a host reports), which the live poll already reads.
//! [`lines`] is a port of `frontend/src/ambientLog.ts`.

use crate::Main;
use crate::panels::tagged;
use crate::theme::{self, tokens};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, BoxShadow, InteractiveElement, IntoElement, ParentElement, Role, ScrollHandle,
    StatefulInteractiveElement, Styled, WeakEntity, div, px,
};
use gpui_component::ActiveTheme;
use serde_json::Value;
use std::collections::HashMap;
use std::time::Duration;

pub const ROUTE: &str = "ambient";

/// How often the log is read while the screen is open (the web page's `pollMs`).
pub const TICK: Duration = Duration::from_secs(1);

/// How close to the bottom (in pixels) still counts as following the newest line.
const FOLLOW_SLACK: f32 = 40.;

/// One drawn line: a transcribed chunk (`heard`), or one of the ambient
/// machine's markers: a wake word, or the gate flagging an idea or offering help.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub key: String,
    pub kind: &'static str,
    pub speaker: String,
    pub text: String,
}

/// Who said a line, as naru-audio's ambient machine decides it: a matched
/// person by name, else the enrolled owner, else a scored stranger, else
/// nobody could tell (no enrollment, too short, no model).
pub fn speaker_label(speaker: &Value) -> String {
    if let Some(person) = speaker["person"].as_str().filter(|p| !p.trim().is_empty()) {
        return person.to_string();
    }
    if speaker["reason"] == "scored" {
        return if speaker["is_him"] == true {
            "You"
        } else {
            "Someone else"
        }
        .to_string();
    }
    "Unknown".to_string()
}

/// `String(v)` as the web page writes a key part: a string bare, a missing
/// value `undefined`, anything else as JSON.
fn key_part(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "undefined".to_string(),
        v => v.to_string(),
    }
}

/// The events as lines, oldest first (the order naru-audio keeps them in, so
/// the newest is at the bottom). Anything that is not a line with text, or not
/// an object at all, is skipped rather than drawn empty.
pub fn lines(body: &Value) -> Vec<Line> {
    let Some(events) = body["events"].as_array() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    // Keys from the event itself, never its index: the ring drops lines off
    // the front every poll.
    let mut seen: HashMap<String, usize> = HashMap::new();
    for ev in events.iter().filter(|e| e.is_object()) {
        let text = ev["text"].as_str().map(str::trim).unwrap_or("");
        if text.is_empty() {
            continue;
        }
        let id = match &ev["id"] {
            Value::Null => &ev["at_ms"],
            id => id,
        };
        let id = if id.is_null() {
            String::new()
        } else {
            key_part(id)
        };
        let base = format!("{}-{id}-{text}", key_part(&ev["type"]));
        let n = seen.entry(base.clone()).or_insert(0);
        let key = if *n == 0 { base } else { format!("{base}#{n}") };
        *n += 1;
        let (kind, speaker) = match ev["type"].as_str() {
            Some("ambient_flag" | "utterance") => ("heard", speaker_label(&ev["speaker"])),
            Some("wake") => ("wake", "Wake word".to_string()),
            Some("ambient_verdict") if ev["kind"] == "idea" => ("idea", "Idea flagged".to_string()),
            Some("ambient_verdict") => ("can_help", "Naru can help".to_string()),
            _ => continue,
        };
        out.push(Line {
            key,
            kind,
            speaker,
            text: text.to_string(),
        });
    }
    out
}

/// The screen's state.
#[derive(Default)]
pub struct Ambient {
    /// `None` until the first read answers.
    lines: Option<Vec<Line>>,
    /// The last read's failure, cleared by the next good one.
    error: Option<String>,
    polling: bool,
    scroll: ScrollHandle,
}

impl Ambient {
    pub fn lines(&self) -> Option<&[Line]> {
        self.lines.as_deref()
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }
}

impl Main {
    /// Starts the poller (one per visit, reading at once and then every
    /// [`TICK`] until the screen is left) when Ambient is the open screen and
    /// serve is attached (`attach_live` calls it too, for a launch onto it).
    pub(crate) fn load_ambient(&mut self, cx: &mut gpui::Context<Self>) {
        if self.screen() != ROUTE || self.ambient.polling {
            return;
        }
        let Some(serve) = self.live.serve.clone() else {
            return;
        };
        // A new visit starts as the web page mounts: nothing from the last one.
        self.ambient = Ambient {
            polling: true,
            ..Ambient::default()
        };
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            loop {
                let serve = serve.clone();
                let got = executor
                    .spawn(async move { serve.get("/api/live/ambient/log") })
                    .await;
                let applied = this.update(cx, |this, cx| {
                    if this.on_ambient() {
                        this.ambient_read(got);
                        cx.notify();
                    }
                });
                executor.timer(TICK).await;
                // Checked before the next read, so leaving sends no more.
                if !matches!(this.update(cx, |this, _| this.on_ambient()), Ok(true))
                    || applied.is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    /// Whether Ambient is still the open screen; off it, the visit's poller
    /// is over.
    fn on_ambient(&mut self) -> bool {
        let on = self.screen() == ROUTE;
        if !on {
            self.ambient.polling = false;
        }
        on
    }

    fn ambient_read(&mut self, got: Result<Value, String>) {
        let a = &mut self.ambient;
        match got {
            Ok(body) => {
                let new = lines(&body);
                let old = a.lines.as_ref().and_then(|l| l.last()).map(|l| &l.key);
                // Follow the newest line unless the reader has scrolled up.
                let (offset, max) = (a.scroll.offset(), a.scroll.max_offset());
                let following = f32::from(max.y + offset.y) < FOLLOW_SLACK;
                if following && new.last().map(|l| &l.key) != old {
                    a.scroll.scroll_to_bottom();
                }
                a.lines = Some(new);
                a.error = None;
            }
            // A failed read keeps the last lines.
            Err(e) => a.error = Some(e),
        }
    }

    pub fn ambient(&self) -> &Ambient {
        &self.ambient
    }

    /// Whether the live session reports the ambient listener on.
    pub fn ambient_on(&self) -> bool {
        self.live.ambient() == Some(true)
    }
}

/// What a failed read shows: the server's sentence alone, without the
/// `<url>: HTTP <status>: ` prefix the relay's error carries (the web shows
/// only the message). The accessibility label keeps the whole error.
fn shown_error(error: &str) -> &str {
    error
        .split_once(": HTTP ")
        .and_then(|(_, rest)| rest.split_once(": "))
        .map_or(error, |(_, message)| message)
}

/// The screen title's extras on Ambient (`.ambient-head`), `None` elsewhere:
/// the 9px `.live-dot` that goes inside the `h1` before the word (`--green`
/// with its 8px glow while listening, `--border-bright` when not), and the
/// muted status that sits beside the `h1`.
pub fn head(state: &Main, cx: &App) -> Option<(AnyElement, AnyElement)> {
    if state.screen() != ROUTE {
        return None;
    }
    let p = theme::palette(cx);
    let on = state.ambient_on();
    let status = if on { "Listening" } else { "Not listening" };
    let mut glow = BoxShadow::new(px(0.), px(0.), p.green);
    glow.blur_radius = px(8.);
    let dot = div()
        .flex_none()
        .size(px(9.))
        .rounded_full()
        .when(on, |d| d.bg(p.green).shadow(vec![glow]))
        .when(!on, |d| d.bg(p.border_bright));
    let status = tagged("ambient-status".to_string(), status)
        .role(Role::Label)
        .text_color(p.muted)
        .child(format!("{status} · last 2 minutes, not saved"));
    Some((dot.into_any_element(), status.into_any_element()))
}

/// The Ambient screen, or `None` on any other screen.
pub fn render(_main: &WeakEntity<Main>, state: &Main, cx: &App) -> Option<AnyElement> {
    if state.screen() != ROUTE {
        return None;
    }
    let a = &state.ambient;
    let theme = cx.theme();
    let (muted, fg) = (theme::palette(cx).muted, theme.foreground);
    let on = state.ambient_on();
    let note = |id: &str, label: String, text: String, color| {
        tagged(id.to_string(), label)
            .role(Role::Label)
            .text_color(color)
            .child(text)
            .into_any_element()
    };
    let body = match (&a.error, &a.lines) {
        // Off, an unreachable log is expected news rather than a fault.
        (Some(e), _) => note(
            "ambient-error",
            e.clone(),
            shown_error(e).to_string(),
            if on { theme.danger } else { muted },
        ),
        (None, None) => note(
            "ambient-loading",
            "Loading…".to_string(),
            "Loading…".to_string(),
            muted,
        ),
        (None, Some(lines)) if lines.is_empty() => {
            let text = "Nothing heard in the last 2 minutes.".to_string();
            note("ambient-empty", text.clone(), text, muted)
        }
        (None, Some(lines)) => {
            let rows = lines.iter().enumerate().map(|(i, l)| {
                let color = match l.kind {
                    "wake" => theme.info,
                    "idea" => theme.warning,
                    "can_help" => theme.success,
                    _ => fg,
                };
                tagged(
                    format!("ambient-line-{i}"),
                    format!("{}: {}", l.speaker, l.text),
                )
                .role(Role::Label)
                .flex()
                .gap_2()
                .child(
                    div()
                        .flex_none()
                        .w(px(120.))
                        .text_color(if l.kind == "heard" { muted } else { color })
                        .child(l.speaker.clone()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .text_color(color)
                        .child(l.text.clone()),
                )
            });
            div()
                .id("ambient-lines")
                .track_scroll(&a.scroll)
                .flex_1()
                .min_h(px(0.))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap_1()
                .children(rows)
                .into_any_element()
        }
    };
    Some(
        tagged("ambient".to_string(), "Ambient")
            .role(Role::Group)
            .flex_1()
            .min_h(px(0.))
            // `.ambient-view`'s .75rem gap; the head is the screen title's
            // ([`head`]).
            .flex()
            .flex_col()
            .gap(tokens::SPACE_0_75)
            .child(body)
            .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn an_error_shows_only_the_servers_sentence() {
        let e = "http://127.0.0.1:7771/api/live/ambient/log: HTTP 503: Speech isn't available: x";
        assert_eq!(shown_error(e), "Speech isn't available: x");
        assert_eq!(shown_error("connection refused"), "connection refused");
    }

    // The cases of `frontend/src/ambientLog.test.ts`.

    #[test]
    fn speakers_are_named_as_the_web_names_them() {
        assert_eq!(
            speaker_label(&json!({"person": "Ana", "reason": "scored"})),
            "Ana"
        );
        assert_eq!(
            speaker_label(&json!({"person": "  ", "reason": "scored", "is_him": true})),
            "You"
        );
        assert_eq!(
            speaker_label(&json!({"reason": "scored", "is_him": false})),
            "Someone else"
        );
        assert_eq!(
            speaker_label(&json!({"reason": "no_enrollment", "is_him": true})),
            "Unknown"
        );
        assert_eq!(speaker_label(&Value::Null), "Unknown");
    }

    #[test]
    fn events_become_lines_oldest_first_and_junk_is_skipped() {
        let body = json!({"events": [
            {"type": "utterance", "id": 1, "text": " hello ", "speaker": {"reason": "scored", "is_him": true}},
            {"type": "wake", "at_ms": 5, "text": "hey naru"},
            {"type": "ambient_verdict", "id": 2, "kind": "idea", "text": "an app"},
            {"type": "ambient_verdict", "id": 3, "kind": "can_help", "text": "I can"},
            {"type": "ambient_flag", "id": 4, "text": "flagged", "speaker": {"person": "Bo"}},
            {"type": "utterance", "id": 6, "text": "   "},
            {"type": "state", "text": "listening"},
            "junk",
            null,
        ]});
        let got: Vec<_> = lines(&body)
            .into_iter()
            .map(|l| (l.kind, l.speaker, l.text))
            .collect();
        let want = [
            ("heard", "You", "hello"),
            ("wake", "Wake word", "hey naru"),
            ("idea", "Idea flagged", "an app"),
            ("can_help", "Naru can help", "I can"),
            ("heard", "Bo", "flagged"),
        ];
        assert_eq!(got.len(), want.len());
        for (g, w) in got.iter().zip(want) {
            assert_eq!((g.0, g.1.as_str(), g.2.as_str()), w);
        }
        assert!(lines(&json!({})).is_empty());
        assert!(lines(&json!({"events": "no"})).is_empty());
        assert!(lines(&Value::Null).is_empty());
    }

    #[test]
    fn keys_come_from_the_event_and_repeats_get_a_suffix() {
        let ev = json!({"type": "utterance", "id": 7, "text": "again"});
        let keys: Vec<_> = lines(&json!({"events": [ev, ev, {"type": "wake", "text": "x"}]}))
            .into_iter()
            .map(|l| l.key)
            .collect();
        assert_eq!(
            keys,
            ["utterance-7-again", "utterance-7-again#1", "wake--x"]
        );
    }
}
