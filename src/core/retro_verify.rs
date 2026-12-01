//! `naru retro verify` (naru task 3116, `docs/retro.md`): did a fix work?
//!
//! A **deterministic** before/after check — no model call anywhere in this
//! module — over every fix whose status is `pending` or `inconclusive`. The
//! measurement is Claude Code telemetry (the `cc_*` tables), not the retro
//! log: for each window, the rate is the distinct sessions with a detector
//! hit over the sessions started in that window that could have hit it
//! ([`eligible_tools`]; top-level and sidechain calls both count). A session
//! belongs to the window it **started** in.
//!
//! - before = the [`BEFORE_DAYS`] days ending at `landed_at`;
//! - after = from `landed_at` + [`GAP_DAYS`] until now.
//!
//! The verdict rules are [`decide`]; the detector is matched by
//! [`Matcher`]. A finding with no detector falls back to the sessions the
//! retro log recorded it in (`retro_sessions`), flagged `low_confidence`.

use std::collections::BTreeSet;

use regex::Regex;
use serde_json::{Value, json};

use super::store::CcToolErrorRecord;
use crate::core::{Error, Result, RetroFix, Store, cc};

const DAY: i64 = 86_400;
/// The before window: this many days ending at `landed_at`.
pub const BEFORE_DAYS: i64 = 14;
/// The after window starts this many days after `landed_at`.
pub const GAP_DAYS: i64 = 1;
/// No verdict until this many days have passed since landing…
pub const WAIT_DAYS: i64 = 7;
/// …and this many sessions have started in the after window.
pub const MIN_SESSIONS_AFTER: i64 = 30;
/// An inconclusive fix is looked at again once this many days have passed…
pub const RECHECK_DAYS: i64 = 14;
/// …and closed as inconclusive for good at this many.
pub const CLOSE_DAYS: i64 = 28;
/// Fewer expected after-hits than this cannot tell a fix from chance.
pub const MIN_EXPECTED: f64 = 3.0;
/// `verified` when the after-hits are at most this share of the expected.
pub const VERIFIED_RATIO: f64 = 0.5;
/// `failed` when the after-hits are at least this share of the expected.
pub const FAILED_RATIO: f64 = 0.8;
/// The most after-hit session ids the evidence lists.
const HIT_SESSIONS_MAX: usize = 50;

/// What one window saw.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Counts {
    pub sessions_before: i64,
    pub hits_before: i64,
    pub sessions_after: i64,
    pub hits_after: i64,
}

/// One verdict: the fix's new `status`, why, the expected after-hits when it
/// got that far, and whether it is **final** (never looked at again).
#[derive(Debug, Clone, PartialEq)]
pub struct Decision {
    pub status: &'static str,
    pub reason: &'static str,
    pub expected: Option<f64>,
    pub is_final: bool,
}

/// The checkpoint `days_after` falls in: 7, 14 or 28. An inconclusive fix is
/// re-judged only when this has moved since its last check.
pub fn stage(days_after: i64) -> i64 {
    if days_after >= CLOSE_DAYS {
        CLOSE_DAYS
    } else if days_after >= RECHECK_DAYS {
        RECHECK_DAYS
    } else {
        WAIT_DAYS
    }
}

/// The verdict rules (the design's section 3), in order:
///
/// 1. fewer than [`WAIT_DAYS`] days or [`MIN_SESSIONS_AFTER`] sessions after
///    landing: `pending`;
/// 2. no hit before landing: `inconclusive` / `bad-detector` — a detector
///    that never fired cannot vouch for a fix (a bad regex must not read as
///    `verified`); not final before [`CLOSE_DAYS`], since an unsynced window
///    looks the same;
/// 3. expected = rate_before × sessions_after; under [`MIN_EXPECTED`]:
///    `inconclusive` / `too-rare`;
/// 4. hits_after ≤ [`VERIFIED_RATIO`] × expected: `verified` (zero counts);
/// 5. hits_after ≥ [`FAILED_RATIO`] × expected: `failed`;
/// 6. otherwise `inconclusive` / `unclear`.
///
/// `verified` and `failed` are final; an `inconclusive` one is final from
/// [`CLOSE_DAYS`] on. The wait counts from landing, so at day 7 the after
/// window (which starts a day later) holds six days.
pub fn decide(days_after: i64, c: &Counts) -> Decision {
    let inconclusive = |reason, expected, is_final| Decision {
        status: "inconclusive",
        reason,
        expected,
        is_final,
    };
    if days_after < WAIT_DAYS || c.sessions_after < MIN_SESSIONS_AFTER {
        return Decision {
            status: "pending",
            reason: "waiting",
            expected: None,
            is_final: false,
        };
    }
    let closing = days_after >= CLOSE_DAYS;
    if c.hits_before == 0 || c.sessions_before == 0 {
        return inconclusive("bad-detector", None, closing);
    }
    let expected = c.hits_before as f64 / c.sessions_before as f64 * c.sessions_after as f64;
    if expected < MIN_EXPECTED {
        return inconclusive("too-rare", Some(expected), closing);
    }
    let hits = c.hits_after as f64;
    if hits <= VERIFIED_RATIO * expected {
        Decision {
            status: "verified",
            reason: "fewer-hits",
            expected: Some(expected),
            is_final: true,
        }
    } else if hits >= FAILED_RATIO * expected {
        Decision {
            status: "failed",
            reason: "still-hits",
            expected: Some(expected),
            is_final: true,
        }
    } else {
        inconclusive("unclear", Some(expected), closing)
    }
}

/// A finding's detector, compiled: which failed calls count as a hit.
///
/// `match` keys (all optional, all must hold): `prefix` — the Bash command
/// head (`cc::command_prefix`) starts with it, case-insensitive; `tool` — the
/// tool's name equals it; `regex` — found in the call's command/target or in
/// what the failure said (signature, excerpt; for a denial its reason and
/// command). `errors.*` sources count only failures that got through, never a
/// denial (a guard's own denial is the guard working); `denials` counts only
/// denials. `count_as` is kept as given and not read.
#[derive(Debug)]
pub enum Matcher {
    Errors {
        bash_only: bool,
        prefix: Option<String>,
        tool: Option<String>,
        regex: Option<Regex>,
    },
    Denials {
        prefix: Option<String>,
        tool: Option<String>,
        regex: Option<Regex>,
    },
    /// The finding's own recorded sessions (low confidence).
    RetroSessions,
}

impl Matcher {
    /// `Err(reason)` for a detector that cannot be run: not an object, an
    /// unknown source, a non-string match key, or a regex that does not
    /// compile.
    pub fn parse(detector: &Value) -> std::result::Result<Matcher, String> {
        let source = detector
            .get("source")
            .and_then(Value::as_str)
            .ok_or("detector has no source")?;
        let m = detector.get("match").cloned().unwrap_or(Value::Null);
        let key = |k: &str| -> std::result::Result<Option<String>, String> {
            match m.get(k) {
                None | Some(Value::Null) => Ok(None),
                Some(Value::String(s)) => Ok(Some(s.clone())),
                Some(_) => Err(format!("detector match.{k} is not a string")),
            }
        };
        let prefix = key("prefix")?.map(|p| p.to_lowercase());
        let tool = key("tool")?;
        let regex = key("regex")?
            .map(|r| Regex::new(&r).map_err(|e| format!("detector match.regex: {e}")))
            .transpose()?;
        match source {
            "errors.by_command" => Ok(Matcher::Errors {
                bash_only: true,
                prefix,
                tool,
                regex,
            }),
            "errors.by_tool" => Ok(Matcher::Errors {
                bash_only: false,
                prefix,
                tool,
                regex,
            }),
            "denials" => Ok(Matcher::Denials {
                prefix,
                tool,
                regex,
            }),
            "retro_sessions" => Ok(Matcher::RetroSessions),
            other => Err(format!("unknown detector source {other:?}")),
        }
    }

    /// Whether one failed call is a hit.
    pub fn hits(&self, r: &CcToolErrorRecord) -> bool {
        let prefix_ok = |prefix: &Option<String>, command: Option<&str>| match prefix {
            None => true,
            Some(p) => command
                .and_then(cc::command_prefix)
                .is_some_and(|head| head.starts_with(p.as_str())),
        };
        let regex_ok = |regex: &Option<Regex>, texts: &[Option<&str>]| match regex {
            None => true,
            Some(re) => texts.iter().flatten().any(|t| re.is_match(t)),
        };
        match self {
            Matcher::Errors {
                bash_only,
                prefix,
                tool,
                regex,
            } => {
                let name = r.name.as_deref();
                r.denial_kind.is_none()
                    && (!bash_only || name == Some("Bash"))
                    && tool.as_deref().is_none_or(|t| name == Some(t))
                    && prefix_ok(prefix, r.target.as_deref())
                    && regex_ok(
                        regex,
                        &[
                            r.target.as_deref(),
                            r.signature.as_deref(),
                            r.excerpt.as_deref(),
                        ],
                    )
            }
            Matcher::Denials {
                prefix,
                tool,
                regex,
            } => {
                let name = r.denial_tool.as_deref().or(r.name.as_deref());
                let command = r.denial_command.as_deref().or(r.target.as_deref());
                r.denial_kind.is_some()
                    && tool.as_deref().is_none_or(|t| name == Some(t))
                    && prefix_ok(prefix, command)
                    && regex_ok(
                        regex,
                        &[
                            command,
                            r.target.as_deref(),
                            r.denial_reason.as_deref(),
                            r.signature.as_deref(),
                            r.excerpt.as_deref(),
                        ],
                    )
            }
            Matcher::RetroSessions => false,
        }
    }
}

/// The distinct sessions started in `[from, to)` that hit any of `matchers`
/// (each paired with its finding, for the `retro_sessions` fallback).
fn hit_sessions(
    store: &Store,
    matchers: &[(i64, Matcher)],
    from: i64,
    to: i64,
) -> Result<BTreeSet<String>> {
    let mut hits = BTreeSet::new();
    if matchers
        .iter()
        .any(|(_, m)| !matches!(m, Matcher::RetroSessions))
    {
        for r in store.cc_tool_errors_of_sessions_started(from, to)? {
            if matchers.iter().any(|(_, m)| m.hits(&r)) {
                hits.insert(r.session_id);
            }
        }
    }
    for (finding, m) in matchers {
        if matches!(m, Matcher::RetroSessions) {
            hits.extend(store.retro_finding_sessions_started(*finding, from, to)?);
        }
    }
    Ok(hits)
}

/// Which sessions can hit `matchers` (naru task 3119): `None` = every
/// session (a `retro_sessions` fallback, or no matcher at all), `Some(None)`
/// = those with any tool call, `Some(Some(tools))` = those with a call of one
/// of `tools`. The union over the matchers, so every hit session is in it.
pub fn eligible_tools(matchers: &[(i64, Matcher)]) -> Option<Option<Vec<String>>> {
    let mut tools = BTreeSet::new();
    let mut any_tool = false;
    for (_, m) in matchers {
        match m {
            Matcher::RetroSessions => return None,
            Matcher::Errors {
                bash_only: true, ..
            } => {
                tools.insert("Bash".to_string());
            }
            Matcher::Errors { tool, .. } | Matcher::Denials { tool, .. } => match tool {
                Some(t) => {
                    tools.insert(t.clone());
                }
                None => any_tool = true,
            },
        }
    }
    if matchers.is_empty() {
        None
    } else if any_tool {
        Some(None)
    } else {
        Some(Some(tools.into_iter().collect()))
    }
}

fn rate(hits: i64, sessions: i64) -> Value {
    if sessions == 0 {
        Value::Null
    } else {
        json!(hits as f64 / sessions as f64)
    }
}

/// Whether a fix's stored evidence says it is closed, or was already judged
/// inconclusive at this `stage` (then it waits for the next checkpoint).
fn settled(fix: &RetroFix, stage: i64) -> bool {
    let ev = fix.evidence.as_ref();
    let is_final = ev
        .and_then(|e| e.get("final"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let same_stage = ev.and_then(|e| e.get("stage")).and_then(Value::as_i64) == Some(stage);
    is_final || (fix.status == "inconclusive" && same_stage)
}

/// Judges every landed `pending`/`inconclusive` fix at `now` (Unix seconds)
/// and stores the verdict; returns the fixes it looked at, as they now
/// stand. Skipped (left untouched, not returned): a fix not landed yet, and
/// one [`settled`]. Re-running never changes a decided verdict: `verified`
/// and `failed` are not selected again and a final `inconclusive` is
/// skipped. A `verified` verdict marks its findings `fixed-verified`, a
/// `failed` one `fix-failed`.
pub fn verify(store: &mut Store, now: i64) -> Result<Vec<RetroFix>> {
    let mut out = Vec::new();
    for fix in store.retro_fixes_to_verify()? {
        let Some(landed) = fix.landed_at.as_deref().and_then(cc::parse_ts) else {
            continue;
        };
        let days_after = (now - landed).div_euclid(DAY);
        let stage = stage(days_after);
        if settled(&fix, stage) {
            out.push(fix);
            continue;
        }

        let mut matchers = Vec::new();
        let mut detectors = Vec::new();
        let mut bad: Option<String> = None;
        for &finding_id in &fix.finding_ids {
            let finding = match store.get_retro_finding(finding_id) {
                Ok(f) => f,
                Err(Error::NotFound(_)) => continue,
                Err(e) => return Err(e),
            };
            let spec = finding
                .detector
                .clone()
                .unwrap_or_else(|| json!({"source": "retro_sessions"}));
            let low_confidence =
                spec.get("source").and_then(Value::as_str) == Some("retro_sessions");
            detectors.push(json!({
                "finding_id": finding_id,
                "detector": spec,
                "low_confidence": low_confidence,
            }));
            match Matcher::parse(&spec) {
                Ok(m) => matchers.push((finding_id, m)),
                // Only this finding's detector is dropped; the fix is
                // judged on the rest.
                Err(e) => bad = Some(format!("finding {finding_id}: {e}")),
            }
        }
        let low_confidence = detectors
            .iter()
            .any(|d| d["low_confidence"].as_bool() == Some(true));

        let (b_from, b_to) = (landed - BEFORE_DAYS * DAY, landed);
        let (a_from, a_to) = (landed + GAP_DAYS * DAY, now.max(landed + GAP_DAYS * DAY));
        let all_before = store.cc_sessions_started_count(b_from, b_to)?;
        let all_after = store.cc_sessions_started_count(a_from, a_to)?;
        let (sessions_before, sessions_after) = match eligible_tools(&matchers) {
            None => (all_before, all_after),
            Some(tools) => (
                store.cc_eligible_sessions_started_count(b_from, b_to, tools.as_deref())?,
                store.cc_eligible_sessions_started_count(a_from, a_to, tools.as_deref())?,
            ),
        };
        let (before, after) = if matchers.is_empty() {
            (BTreeSet::new(), BTreeSet::new())
        } else {
            (
                hit_sessions(store, &matchers, b_from, b_to)?,
                hit_sessions(store, &matchers, a_from, a_to)?,
            )
        };
        let counts = Counts {
            sessions_before,
            hits_before: before.len() as i64,
            sessions_after,
            hits_after: after.len() as i64,
        };
        let mut decision = decide(days_after, &counts);
        // No detector could run: nothing to measure, and it never will be
        // (a detector is set once), so this is final at once.
        if matchers.is_empty() && decision.status != "pending" {
            decision = Decision {
                status: "inconclusive",
                reason: "bad-detector",
                expected: None,
                is_final: true,
            };
        }
        let evidence = json!({
            "verdict": decision.status,
            "reason": decision.reason,
            "detector_error": bad,
            "final": decision.is_final,
            "stage": stage,
            "days_after": days_after,
            "low_confidence": low_confidence,
            "detectors": detectors,
            "before": {
                "from": cc::fmt_store_ts(b_from),
                "to": cc::fmt_store_ts(b_to),
                "sessions": counts.sessions_before,
                "all_sessions": all_before,
                "hits": counts.hits_before,
                "rate": rate(counts.hits_before, counts.sessions_before),
            },
            "after": {
                "from": cc::fmt_store_ts(a_from),
                "to": cc::fmt_store_ts(a_to),
                "sessions": counts.sessions_after,
                "all_sessions": all_after,
                "hits": counts.hits_after,
                "rate": rate(counts.hits_after, counts.sessions_after),
                "hit_sessions": after.iter().take(HIT_SESSIONS_MAX).collect::<Vec<_>>(),
            },
            "expected": decision.expected,
        });
        let finding_status = match decision.status {
            "verified" => Some("fixed-verified"),
            "failed" => Some("fix-failed"),
            _ => None,
        };
        out.push(store.record_retro_fix_check(
            fix.id,
            decision.status,
            &evidence,
            finding_status,
        )?);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn counts(sb: i64, hb: i64, sa: i64, ha: i64) -> Counts {
        Counts {
            sessions_before: sb,
            hits_before: hb,
            sessions_after: sa,
            hits_after: ha,
        }
    }

    #[test]
    fn decide_waits_for_days_and_sessions() {
        // < 7 days, plenty of sessions.
        assert_eq!(decide(6, &counts(100, 20, 500, 0)).status, "pending");
        // >= 7 days but < 30 sessions after.
        assert_eq!(decide(10, &counts(100, 20, 29, 0)).status, "pending");
        assert_eq!(decide(10, &counts(100, 20, 30, 0)).status, "verified");
    }

    #[test]
    fn decide_bad_detector_when_nothing_before() {
        let d = decide(10, &counts(100, 0, 100, 0));
        assert_eq!(
            (d.status, d.reason, d.is_final),
            ("inconclusive", "bad-detector", false)
        );
        assert!(decide(28, &counts(100, 0, 100, 0)).is_final);
    }

    #[test]
    fn decide_too_rare_when_expected_under_three() {
        // rate 2/100 × 100 after = 2 expected.
        let d = decide(10, &counts(100, 2, 100, 0));
        assert_eq!(
            (d.status, d.reason, d.is_final),
            ("inconclusive", "too-rare", false)
        );
        assert!(decide(28, &counts(100, 2, 100, 0)).is_final);
    }

    #[test]
    fn decide_verified_failed_unclear() {
        // rate 0.1 × 100 = 10 expected.
        assert_eq!(decide(10, &counts(100, 10, 100, 5)).status, "verified");
        assert_eq!(decide(10, &counts(100, 10, 100, 0)).status, "verified");
        assert_eq!(decide(10, &counts(100, 10, 100, 8)).status, "failed");
        assert_eq!(decide(10, &counts(100, 10, 100, 12)).status, "failed");
        let d = decide(10, &counts(100, 10, 100, 6));
        assert_eq!(
            (d.status, d.reason, d.is_final),
            ("inconclusive", "unclear", false)
        );
        assert!(decide(30, &counts(100, 10, 100, 6)).is_final);
    }

    #[test]
    fn stage_checkpoints() {
        assert_eq!(stage(7), 7);
        assert_eq!(stage(13), 7);
        assert_eq!(stage(14), 14);
        assert_eq!(stage(27), 14);
        assert_eq!(stage(28), 28);
    }

    fn rec(name: &str, target: &str, denial: Option<&str>, sig: &str) -> CcToolErrorRecord {
        CcToolErrorRecord {
            tool_use_id: "t".into(),
            session_id: "s".into(),
            sidechain: false,
            denial_kind: denial.map(str::to_string),
            denial_tool: None,
            denial_command: None,
            denial_reason: denial.map(|_| "blocked python3 -i".to_string()),
            signature: Some(sig.into()),
            name: Some(name.into()),
            target: Some(target.into()),
            excerpt: None,
        }
    }

    #[test]
    fn matcher_by_command_skips_denials_and_other_commands() {
        let m = Matcher::parse(&json!({
            "source": "errors.by_command",
            "match": {"prefix": "python3", "regex": "-i|stdin|timed out"},
            "count_as": "failure"
        }))
        .unwrap();
        assert!(m.hits(&rec("Bash", "python3 -i x.py", None, "Traceback")));
        assert!(m.hits(&rec("Bash", "python3 - ", None, "Command timed out")));
        // The guard's own denial is not a failure.
        assert!(!m.hits(&rec("Bash", "python3 -i x.py", Some("hook"), "blocked")));
        assert!(!m.hits(&rec("Bash", "grep -i x", None, "timed out")));
        assert!(!m.hits(&rec("Read", "python3 -i", None, "x")));
        let d =
            Matcher::parse(&json!({"source": "denials", "match": {"prefix": "python3"}})).unwrap();
        assert!(d.hits(&rec("Bash", "python3 -i x.py", Some("hook"), "blocked")));
        assert!(!d.hits(&rec("Bash", "python3 -i x.py", None, "Traceback")));
    }

    #[test]
    fn matcher_rejects_bad_regex() {
        let e = Matcher::parse(&json!({"source": "errors.by_tool", "match": {"regex": "("}}));
        assert!(e.is_err());
    }
}
