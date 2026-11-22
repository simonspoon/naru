//! The Agents dock pane's live cards, the pure half (task 2982): ports of the
//! logic `AgentSidebar.tsx`'s `renderCard` leans on, from
//! `frontend/src/agentRow.ts`, `agentCard.ts`, `agentLive.ts`, `agentChild.ts`
//! and `agentProject.ts`. Same rules, same strings. The clock is an argument
//! everywhere (epoch ms), so the tests pin durations. Drawing is
//! `agents_panel.rs`.
//!
//! The alarm attribution is `agentAlarm.ts` (task 2992): a timer shell is its
//! subagent's countdown, not a card. Not ported: the lingering/dissolve
//! bookkeeping (`reconcileLingering`, `markSeen`).

use naru::core::{AgentChild, AgentChildKind, AgentChildState, AgentSession, Project};
use regex::Regex;
use std::sync::LazyLock;

/// The sidebar's three sections, in display order (`BUCKETS`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bucket {
    Blocked,
    Active,
    Done,
}

pub const BUCKETS: [Bucket; 3] = [Bucket::Blocked, Bucket::Active, Bucket::Done];

impl Bucket {
    /// The section head's text.
    pub fn label(self) -> &'static str {
        match self {
            Bucket::Blocked => "BLOCKED",
            Bucket::Active => "ACTIVE",
            Bucket::Done => "DONE",
        }
    }

    /// The AX id's tail.
    pub fn key(self) -> &'static str {
        match self {
            Bucket::Blocked => "blocked",
            Bucket::Active => "active",
            Bucket::Done => "done",
        }
    }
}

/// `bucketOf`: blocked keeps its own; active unless upstream reports `done`; a
/// `done` session with a shell or sub-agent still in flight stays active.
pub fn bucket_of(a: &AgentSession) -> Bucket {
    if a.state.as_deref() == Some("blocked") {
        return Bucket::Blocked;
    }
    if a.state.as_deref() != Some("done") {
        return Bucket::Active;
    }
    if a.live_shells + a.live_subagents > 0 {
        Bucket::Active
    } else {
        Bucket::Done
    }
}

/// `isRunningAgent`: has a process and does not report `done`.
pub fn is_running_agent(a: &AgentSession) -> bool {
    a.pid.is_some() && a.state.as_deref() != Some("done")
}

/// `agentLabel`.
pub fn agent_label(a: &AgentSession) -> String {
    a.name
        .clone()
        .or_else(|| a.id.clone())
        .unwrap_or_else(|| a.session_id.chars().take(8).collect())
}

/// `agentTint`: the dot and tint of a working session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tint {
    Active,
    Stale,
}

pub fn agent_tint(a: &AgentSession) -> Option<Tint> {
    let working = a.state.as_deref() == Some("working")
        || (a.state.is_none() && a.status.as_deref() == Some("busy"));
    if !working {
        return None;
    }
    Some(if a.status.as_deref() == Some("idle") {
        Tint::Stale
    } else {
        Tint::Active
    })
}

/// `projectForCwd`: the project whose `local_path` is `cwd` or a parent of it,
/// the longest path winning.
pub fn project_for_cwd<'a>(cwd: &str, projects: &'a [Project]) -> Option<&'a Project> {
    projects
        .iter()
        .filter(|p| {
            p.local_path.as_deref().is_some_and(|path| {
                cwd == path
                    || cwd
                        .strip_prefix(path)
                        .is_some_and(|rest| rest.starts_with('/'))
            })
        })
        // The web's stable sort takes the first of equal lengths; `max_by_key`
        // keeps the last, so walk it reversed.
        .rev()
        .max_by_key(|p| p.local_path.as_deref().map_or(0, str::len))
}

/// `agentChips`: both `None` when unknown, never invented.
#[derive(Debug, PartialEq, Eq)]
pub struct Chips {
    pub project: Option<String>,
    pub task: Option<String>,
}

pub fn agent_chips(a: &AgentSession, project: Option<&Project>) -> Chips {
    let folder = a
        .cwd
        .split('/')
        .rfind(|s| !s.is_empty())
        .map(str::to_string);
    Chips {
        project: project.map(|p| p.name.clone()).or(folder),
        task: a.task_id.map(|id| format!("#{id}")),
    }
}

/// `modelTag`: the family when the id names one, else the id without `claude-`,
/// a `[..]` tail and an 8-digit date suffix.
pub fn model_tag(model: Option<&str>) -> Option<String> {
    let m = model.filter(|m| !m.is_empty())?.to_lowercase();
    for family in ["opus", "sonnet", "haiku"] {
        if m.contains(family) {
            return Some(family.to_string());
        }
    }
    let mut short = m.strip_prefix("claude-").unwrap_or(&m).to_string();
    if short.ends_with(']')
        && let Some(open) = short.find('[')
    {
        short.truncate(open);
    }
    if let Some(i) = short.len().checked_sub(9)
        && short.is_char_boundary(i)
        && short[i..].starts_with('-')
        && short[i + 1..].chars().all(|c| c.is_ascii_digit())
    {
        short.truncate(i);
    }
    (!short.is_empty()).then_some(short)
}

const PALETTE: [u32; 6] = [0x2bd4ff, 0x5dffa8, 0xffb347, 0xff6b9a, 0x7aa2ff, 0xe6d95a];

/// `agentColor`: a card's accent (`0xRRGGBB`), hashed off the session id.
pub fn agent_color(session_id: &str) -> u32 {
    let mut h: u32 = 0;
    // The web hashes UTF-16 code units.
    for unit in session_id.encode_utf16() {
        h = h.wrapping_mul(31).wrapping_add(u32::from(unit));
    }
    PALETTE[h as usize % PALETTE.len()]
}

/// `formatContextTokens`: `None` for absent, zero and negative.
pub fn format_context_tokens(tokens: Option<i64>) -> Option<String> {
    let t = tokens.filter(|t| *t > 0)? as f64;
    if t < 1000.0 {
        return Some(format!("{}", t.round() as i64));
    }
    let (value, suffix) = if t < 1_000_000.0 {
        (t / 1000.0, 'k')
    } else {
        (t / 1_000_000.0, 'M')
    };
    // JS `toFixed(1)` rounds half up; Rust's `{:.1}` rounds half to even.
    let text = format!("{:.1}", (value * 10.0 + 0.5 + 1e-9).floor() / 10.0);
    Some(format!(
        "{}{suffix}",
        text.strip_suffix(".0").unwrap_or(&text)
    ))
}

/// `elapsedSince`: `7s`, `4m`, `2h`, `3d`; floors, a future stamp is `0s`.
pub fn elapsed_since(started_ms: i64, now_ms: i64) -> String {
    compact_secs(((now_ms - started_ms) / 1000).max(0))
}

fn compact_secs(secs: i64) -> String {
    if secs < 60 {
        return format!("{secs}s");
    }
    let mins = secs / 60;
    if mins < 60 {
        return format!("{mins}m");
    }
    let hours = mins / 60;
    if hours < 24 {
        format!("{hours}h")
    } else {
        format!("{}d", hours / 24)
    }
}

/// `responsePreview`: whitespace collapsed to single spaces; `None` for
/// absent or blank.
pub fn response_preview(text: Option<&str>) -> Option<String> {
    let collapsed = text?.split_whitespace().collect::<Vec<_>>().join(" ");
    (!collapsed.is_empty()).then_some(collapsed)
}

/// `agentHeadline`: the server's `activity` while running, else the last reply.
pub fn agent_headline(a: &AgentSession) -> Option<String> {
    let activity = if is_running_agent(a) {
        response_preview(a.activity.as_deref())
    } else {
        None
    };
    activity.or_else(|| response_preview(a.last_response.as_deref()))
}

/// `naruTimeMs`: a stored `YYYY-MM-DD HH:MM:SS` (UTC) as epoch ms.
pub fn naru_time_ms(text: Option<&str>) -> Option<i64> {
    let s = text?.trim();
    let num = |a: usize, z: usize| -> Option<i64> {
        let part = s.get(a..z)?;
        part.bytes()
            .all(|b| b.is_ascii_digit())
            .then(|| part.parse().ok())?
    };
    if s.len() < 19 || s.as_bytes()[10] != b' ' && s.as_bytes()[10] != b'T' {
        return None;
    }
    let (y, mo, d) = (num(0, 4)?, num(5, 7)?, num(8, 10)?);
    let (h, mi, se) = (num(11, 13)?, num(14, 16)?, num(17, 19)?);
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || se > 59 {
        return None;
    }
    Some((days_from_civil(y, mo, d) * 86_400 + h * 3_600 + mi * 60 + se) * 1000)
}

/// Days since 1970-01-01 (Howard Hinnant's algorithm).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// `headlineSince`: when the step behind the headline began, only while the
/// headline is the server's `activity`.
pub fn headline_since(a: &AgentSession) -> Option<i64> {
    if !is_running_agent(a) || response_preview(a.activity.as_deref()).is_none() {
        return None;
    }
    naru_time_ms(a.activity_since.as_deref())
}

/// `isStalledRow`: the stall watchdog's flag, on a live process only.
pub fn is_stalled_row(a: &AgentSession) -> bool {
    a.stalled && a.pid.is_some()
}

/// `agentKindOf`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentKind {
    Background,
    Interactive,
    Runner,
}

pub fn agent_kind_of(a: &AgentSession) -> AgentKind {
    if a.kind == "runner" && a.run_id.is_some() {
        AgentKind::Runner
    } else if a.id.is_some() {
        AgentKind::Background
    } else {
        AgentKind::Interactive
    }
}

/// `agentRowActions(a).note`: the muted line under an interactive row.
pub fn row_note(a: &AgentSession) -> Option<&'static str> {
    (agent_kind_of(a) == AgentKind::Interactive).then_some("external terminal — not attachable")
}

// ---- the live conversation's agent --------------------------------------

/// `liveAgentId`: the job id the live conversation's agent runs under, from a
/// live session's `status` and `agent_id`; `None` unless it is live.
pub fn live_agent_id(status: &str, agent_id: Option<&str>) -> Option<String> {
    if status == "live" {
        agent_id.map(str::to_string)
    } else {
        None
    }
}

/// `isLiveAgentRow`: a `run:<job>` receipt names a runner row's `runId`, any
/// other id the row's own `id`.
pub fn is_live_agent_row(a: &AgentSession, agent_id: &str) -> bool {
    match agent_id.strip_prefix("run:") {
        Some(job) => a.run_id.as_deref() == Some(job),
        None => a.id.as_deref() == Some(agent_id),
    }
}

/// `withLingering`'s order: newest start first, ties keeping the server's order.
pub fn newest_first(agents: &[AgentSession]) -> Vec<&AgentSession> {
    let mut sorted: Vec<&AgentSession> = agents.iter().collect();
    sorted.sort_by_key(|a| std::cmp::Reverse(a.started_at));
    sorted
}

/// `pinLiveAgent`: the pinned live card and everything else, order kept.
pub fn pin_live_agent<'a>(
    agents: &[&'a AgentSession],
    agent_id: Option<&str>,
) -> (Option<&'a AgentSession>, Vec<&'a AgentSession>) {
    let Some(agent_id) = agent_id else {
        return (None, agents.to_vec());
    };
    let pos = agents.iter().position(|a| is_live_agent_row(a, agent_id));
    let rest = agents
        .iter()
        .enumerate()
        .filter(|(i, _)| Some(*i) != pos)
        .map(|(_, a)| *a)
        .collect();
    (pos.map(|i| agents[i]), rest)
}

/// `liveCardWait`: what the live card waits on, only a permission prompt.
pub fn live_card_wait(a: &AgentSession) -> Option<&str> {
    let waiting = a.waiting_for.as_deref().filter(|w| !w.is_empty())?;
    (a.state.as_deref() == Some("blocked") && waiting.to_lowercase().contains("permission"))
        .then_some(waiting)
}

/// `isListenChild`: a shell running `naru live listen` (or `mesa live listen`),
/// the parked wait for the next spoken turn.
pub fn is_listen_child(c: &AgentChild) -> bool {
    c.kind == AgentChildKind::Shell && has_listen_command(c.command.as_deref().unwrap_or(&c.name))
}

/// `/\b(?:naru|mesa)\s+live\s+listen\b/`.
fn has_listen_command(text: &str) -> bool {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    ["naru", "mesa"].iter().any(|head| {
        text.match_indices(head).any(|(i, _)| {
            if text[..i].chars().next_back().is_some_and(word) {
                return false;
            }
            let mut rest = &text[i + head.len()..];
            for next in ["live", "listen"] {
                let trimmed = rest.trim_start();
                if trimmed.len() == rest.len() {
                    return false;
                }
                let Some(after) = trimmed.strip_prefix(next) else {
                    return false;
                };
                rest = after;
            }
            !rest.chars().next().is_some_and(word)
        })
    })
}

/// `withoutListen`.
pub fn without_listen(children: Vec<&AgentChild>) -> Vec<&AgentChild> {
    children
        .into_iter()
        .filter(|c| !is_listen_child(c))
        .collect()
}

// ---- sub-cards ----------------------------------------------------------

/// A running child older than this under a `done` session is a leaked process.
const STALE_CHILD_MS: i64 = 60 * 60 * 1000;

/// `visibleChildren`: a timer shell attributed to a subagent is that card's
/// countdown, not a card; a `done` session's running children older than an
/// hour are dropped; no start time is kept.
pub fn visible_children(a: &AgentSession, now_ms: i64) -> Vec<&AgentChild> {
    let alarms = attribute_alarms(&a.children);
    a.children
        .iter()
        .filter(|c| !alarms.is_hidden(c))
        .filter(|c| {
            if a.state.as_deref() != Some("done") || c.state != AgentChildState::Running {
                return true;
            }
            match naru_time_ms(c.started_at.as_deref()) {
                Some(started) => now_ms - started < STALE_CHILD_MS,
                None => true,
            }
        })
        .collect()
}

/// `orderedChildren`: running before finished, subagents before shells, stable.
pub fn ordered_children(children: Vec<&AgentChild>) -> Vec<&AgentChild> {
    let mut children = children;
    children.sort_by_key(|c| {
        (if c.state == AgentChildState::Running {
            0
        } else {
            2
        }) + (if c.kind == AgentChildKind::Subagent {
            0
        } else {
            1
        })
    });
    children
}

/// `cardChildren` without the lingering ones: the cards under one session.
pub fn card_children(children: Vec<&AgentChild>) -> Vec<&AgentChild> {
    ordered_children(children)
}

/// `childLabel`: a name that survives nothing falls back to the kind.
fn child_label(c: &AgentChild) -> String {
    response_preview(Some(&c.name)).unwrap_or_else(|| {
        match c.kind {
            AgentChildKind::Subagent => "subagent",
            AgentChildKind::Shell => "shell",
        }
        .to_string()
    })
}

/// `childCard`: the name beside the dot and the one line under it.
pub fn child_card(c: &AgentChild) -> (String, Option<String>) {
    match c.kind {
        AgentChildKind::Subagent => (
            child_label(c),
            response_preview(c.description.as_deref())
                .or_else(|| response_preview(c.detail.as_deref())),
        ),
        AgentChildKind::Shell => (
            "shell".to_string(),
            response_preview(c.description.as_deref())
                .or_else(|| response_preview(c.command.as_deref())),
        ),
    }
}

/// `childElapsed`: `None` when the start is unknown.
pub fn child_elapsed(started_at: Option<&str>, now_ms: i64) -> Option<String> {
    let started = naru_time_ms(started_at)?;
    Some(compact_secs(((now_ms - started) / 1000).max(0)))
}

// ---- the recent-steps trail and the live card's activity ----------------

/// One step of `stepTrail`: its one-line text and when it began (epoch ms).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrailStep {
    pub text: String,
    pub at_ms: Option<i64>,
}

/// `stepTrail`: the session's recent steps, newest first, each collapsed to
/// one line; a step with no text is dropped.
pub fn step_trail(a: &AgentSession) -> Vec<TrailStep> {
    a.recent_steps
        .iter()
        .rev()
        .filter_map(|s| {
            response_preview(Some(&s.text)).map(|text| TrailStep {
                text,
                at_ms: naru_time_ms(s.at.as_deref()),
            })
        })
        .collect()
}

/// `liveActivity`'s two answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Activity {
    Listening,
    Working,
}

impl Activity {
    /// The mark's accessible label (`aria-label={activity}`).
    pub fn label(self) -> &'static str {
        match self {
            Activity::Listening => "listening",
            Activity::Working => "working",
        }
    }
}

/// `liveActivity`: `Listening` while a listen child is running (the agent is
/// parked on the person), `Working` otherwise.
pub fn live_activity(children: &[AgentChild]) -> Activity {
    if children
        .iter()
        .any(|c| is_listen_child(c) && c.state == AgentChildState::Running)
    {
        Activity::Listening
    } else {
        Activity::Working
    }
}

// ---- alarms (`agentAlarm.ts`) --------------------------------------------

/// How long before a shell a subagent may have started and still be the one
/// its timer was armed for (`ATTRIBUTION_WINDOW_MS`).
const ATTRIBUTION_WINDOW_MS: i64 = 120 * 1000;
/// `SKEW_MS`: a subagent this far after the shell still counts as before it.
const SKEW_MS: i64 = 5 * 1000;
/// `naru alarm arm`'s own default for `--after`.
const ALARM_DEFAULT_SECS: f64 = 20. * 60.;

fn seconds_of(n: &str, unit: Option<&str>) -> Option<f64> {
    let scale = match unit.unwrap_or("s") {
        "s" => 1.,
        "m" => 60.,
        "h" => 3600.,
        "d" => 86400.,
        _ => return None,
    };
    let v = n.parse::<f64>().ok()? * scale;
    (v.is_finite() && v > 0.).then_some(v)
}

/// `commandText`: the paired Bash call's command, else the body of the
/// `eval '…'` in the raw `zsh -c 'source … && eval …'` ps wrapper.
fn command_text(c: &AgentChild) -> String {
    if let Some(cmd) = c.command.as_deref().filter(|s| !s.is_empty()) {
        return cmd.trim().to_string();
    }
    static EVAL: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?s)eval '(.*?)'(?: <|$)").expect("static regex"));
    match EVAL.captures(&c.name) {
        Some(m) => m[1].trim().to_string(),
        None => c.name.trim().to_string(),
    }
}

/// `timerSeconds`: the seconds a timer command waits, `None` when it is not
/// one: `sleep <n>[smhd]` alone or backgrounded (`sleep <n> & …`), or
/// `naru|mesa alarm arm … [--after <dur>]` (default 20m). (The web's
/// lookaheads are written as consumed alternatives; the captures are the same.)
pub fn timer_seconds(cmd: &str) -> Option<f64> {
    let text = cmd.trim();
    static SLEEP: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^sleep\s+([0-9]+(?:\.[0-9]+)?)([smhd])?\s*(?:$|&(?:[^&]|$))")
            .expect("static regex")
    });
    static ARM: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(?:naru|mesa)\s+alarm\s+arm(?:\s|$)").expect("static regex")
    });
    static AFTER: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"--after[=\s]+([0-9]+(?:\.[0-9]+)?)([smhd])?(?:\s|$|[&;|])")
            .expect("static regex")
    });
    if let Some(m) = SLEEP.captures(text) {
        return seconds_of(&m[1], m.get(2).map(|u| u.as_str()));
    }
    if ARM.is_match(text) {
        return match AFTER.captures(text) {
            Some(a) => seconds_of(&a[1], a.get(2).map(|u| u.as_str())),
            None => Some(ALARM_DEFAULT_SECS),
        };
    }
    None
}

fn start_of(c: &AgentChild) -> Option<i64> {
    naru_time_ms(c.started_at.as_deref())
}

/// `mentions`: `name` (trimmed, lowercased) in `haystack` as a whole word,
/// where a word runs over `[A-Za-z0-9_-]`.
fn mentions(haystack: &str, name: &str) -> bool {
    let n = name.trim().to_lowercase();
    if n.is_empty() {
        return false;
    }
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    haystack.match_indices(&n).any(|(i, _)| {
        !haystack[..i].chars().next_back().is_some_and(word)
            && !haystack[i + n.len()..].chars().next().is_some_and(word)
    })
}

/// `attributeAlarms`' answer, keyed by the child itself (the web's `Map` and
/// `Set` key on object identity too).
#[derive(Default)]
pub struct Alarms<'a> {
    /// Subagent → the epoch ms its attributed timer ends.
    ends_at: Vec<(&'a AgentChild, i64)>,
    /// Timer shells attributed to a subagent: not drawn as cards.
    hidden: Vec<&'a AgentChild>,
}

impl<'a> Alarms<'a> {
    pub fn end_of(&self, c: &AgentChild) -> Option<i64> {
        self.ends_at
            .iter()
            .find(|(s, _)| std::ptr::eq(*s, c))
            .map(|(_, end)| *end)
    }

    pub fn is_hidden(&self, c: &AgentChild) -> bool {
        self.hidden.iter().any(|s| std::ptr::eq(*s, c))
    }

    /// Any countdown still running at `now_ms` (the panel then repaints each second).
    pub fn any_left(&self, now_ms: i64) -> bool {
        self.ends_at
            .iter()
            .any(|(_, end)| remaining_ms(*end, now_ms).is_some())
    }
}

/// The newest-started of `subs` (no start counts as 0); the first on a tie,
/// like the web's stable sort.
fn newest<'a>(subs: impl Iterator<Item = &'a AgentChild>) -> Option<&'a AgentChild> {
    let mut best: Option<(&AgentChild, i64)> = None;
    for s in subs {
        let t = start_of(s).unwrap_or(0);
        if best.is_none_or(|(_, b)| t > b) {
            best = Some((s, t));
        }
    }
    best.map(|(s, _)| s)
}

/// `attributeAlarms`: each timer shell among one session's children goes to a
/// subagent, running or finished: (1) by label, the shell's description or
/// command names it (its agent type as a whole word, or its description as
/// text), the newest-started of several; (2) by timing, the newest that
/// started at or before the shell, at most 120s earlier; (3) else none, and
/// the shell stays a card. An attributed shell is hidden whatever its state; a
/// subagent with several running timers shows the latest end.
pub fn attribute_alarms(children: &[AgentChild]) -> Alarms<'_> {
    let mut out = Alarms::default();
    let subs: Vec<&AgentChild> = children
        .iter()
        .filter(|c| c.kind == AgentChildKind::Subagent)
        .collect();
    for shell in children.iter().filter(|c| c.kind == AgentChildKind::Shell) {
        let cmd = command_text(shell);
        let (Some(secs), Some(started)) = (timer_seconds(&cmd), start_of(shell)) else {
            continue;
        };
        let text = format!("{}\n{cmd}", shell.description.as_deref().unwrap_or("")).to_lowercase();
        let by_label = newest(subs.iter().copied().filter(|s| {
            mentions(&text, &s.name)
                || s.description.as_deref().is_some_and(|d| {
                    let d = d.trim();
                    !d.is_empty() && text.contains(&d.to_lowercase())
                })
        }));
        let target = by_label.or_else(|| {
            newest(subs.iter().copied().filter(|s| {
                start_of(s)
                    .is_some_and(|t| t <= started + SKEW_MS && started - t <= ATTRIBUTION_WINDOW_MS)
            }))
        });
        let Some(target) = target else {
            continue;
        };
        out.hidden.push(shell);
        if shell.state != AgentChildState::Running {
            continue;
        }
        let end = started + (secs * 1000.) as i64;
        match out
            .ends_at
            .iter_mut()
            .find(|(s, _)| std::ptr::eq(*s, target))
        {
            Some((_, e)) => *e = (*e).max(end),
            None => out.ends_at.push((target, end)),
        }
    }
    out
}

/// `remainingMs`: the milliseconds left, `None` once run out (no badge).
pub fn remaining_ms(ends_at: i64, now_ms: i64) -> Option<i64> {
    let left = ends_at - now_ms;
    (left > 0).then_some(left)
}

/// `formatCountdown`: `m:ss` under an hour, `h:mm:ss` from one up; rounds up
/// so it never reads `0:00` while time remains.
pub fn format_countdown(ms: i64) -> String {
    let total = (ms.max(0) + 999) / 1000;
    let (h, m, s) = (total / 3600, (total % 3600) / 60, total % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(json: &str) -> AgentSession {
        let base = r#"{"pid":1,"id":"job1","cwd":"/a/b/proj","kind":"background","startedAt":0,
            "sessionId":"abcdef12-0000","name":null,"status":"busy","state":"working",
            "waitingFor":null,"liveShells":0,"liveSubagents":0,"lastResponse":null,
            "contextTokens":null,"model":null,"children":[],"activity":null,
            "activitySince":null,"recentSteps":[],"taskId":null,"taskName":null,
            "runId":null,"stalled":false}"#;
        let mut v: serde_json::Value = serde_json::from_str(base).unwrap();
        let over: serde_json::Value = serde_json::from_str(json).unwrap();
        for (k, val) in over.as_object().unwrap() {
            v[k] = val.clone();
        }
        serde_json::from_value(v).unwrap()
    }

    fn child(json: &str) -> AgentChild {
        let base = r#"{"id":null,"kind":"shell","name":"zsh","detail":null,"startedAt":null,
            "contextTokens":null,"model":null,"description":null,"command":null,
            "state":"running"}"#;
        let mut v: serde_json::Value = serde_json::from_str(base).unwrap();
        let over: serde_json::Value = serde_json::from_str(json).unwrap();
        for (k, val) in over.as_object().unwrap() {
            v[k] = val.clone();
        }
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn buckets_follow_the_state_and_what_is_in_flight() {
        assert_eq!(
            bucket_of(&session(r#"{"state":"blocked"}"#)),
            Bucket::Blocked
        );
        assert_eq!(
            bucket_of(&session(r#"{"state":"working"}"#)),
            Bucket::Active
        );
        assert_eq!(bucket_of(&session(r#"{"state":null}"#)), Bucket::Active);
        assert_eq!(bucket_of(&session(r#"{"state":"done"}"#)), Bucket::Done);
        assert_eq!(
            bucket_of(&session(r#"{"state":"done","liveShells":1}"#)),
            Bucket::Active
        );
        assert_eq!(BUCKETS.map(Bucket::label), ["BLOCKED", "ACTIVE", "DONE"]);
    }

    #[test]
    fn labels_tints_and_running() {
        assert_eq!(agent_label(&session(r#"{"name":"naru: x"}"#)), "naru: x");
        assert_eq!(agent_label(&session(r#"{"name":null}"#)), "job1");
        assert_eq!(
            agent_label(&session(r#"{"name":null,"id":null}"#)),
            "abcdef12"
        );
        assert_eq!(agent_tint(&session("{}")), Some(Tint::Active));
        assert_eq!(
            agent_tint(&session(r#"{"status":"idle"}"#)),
            Some(Tint::Stale)
        );
        assert_eq!(agent_tint(&session(r#"{"state":"blocked"}"#)), None);
        assert_eq!(
            agent_tint(&session(r#"{"state":null,"status":"busy"}"#)),
            Some(Tint::Active)
        );
        assert!(is_running_agent(&session("{}")));
        assert!(!is_running_agent(&session(r#"{"state":"done"}"#)));
        assert!(!is_running_agent(&session(r#"{"pid":null}"#)));
    }

    #[test]
    fn chips_use_the_project_else_the_folder() {
        let a = session(r#"{"taskId":42}"#);
        let c = agent_chips(&a, None);
        assert_eq!(c.project.as_deref(), Some("proj"));
        assert_eq!(c.task.as_deref(), Some("#42"));
        assert_eq!(agent_chips(&session("{}"), None).task, None);
        let empty = session(r#"{"cwd":"/"}"#);
        assert_eq!(agent_chips(&empty, None).project, None);
    }

    fn project(name: &str, path: Option<&str>) -> Project {
        serde_json::from_value(serde_json::json!({
            "id": 1, "name": name, "description": null, "root_commit": null,
            "local_path": path, "archived": false, "sort_order": 0.0, "parent_id": null,
            "shared_notebook": false, "previous_paths": [], "run_profile": null,
        }))
        .unwrap_or_else(|e| panic!("project fixture: {e}"))
    }

    #[test]
    fn the_longest_local_path_claims_a_cwd() {
        let projects = [
            project("outer", Some("/a")),
            project("inner", Some("/a/b")),
            project("none", None),
            project("sibling", Some("/a/bc")),
        ];
        assert_eq!(
            project_for_cwd("/a/b/proj", &projects).map(|p| p.name.as_str()),
            Some("inner")
        );
        assert_eq!(
            project_for_cwd("/a/b", &projects).map(|p| p.name.as_str()),
            Some("inner")
        );
        assert_eq!(
            project_for_cwd("/a/x", &projects).map(|p| p.name.as_str()),
            Some("outer")
        );
        assert!(project_for_cwd("/z", &projects).is_none());
    }

    #[test]
    fn model_tags() {
        assert_eq!(
            model_tag(Some("claude-opus-4-7[1m]")).as_deref(),
            Some("opus")
        );
        assert_eq!(
            model_tag(Some("claude-3-5-sonnet-20241022")).as_deref(),
            Some("sonnet")
        );
        assert_eq!(
            model_tag(Some("claude-foo-20250101")).as_deref(),
            Some("foo")
        );
        assert_eq!(model_tag(Some("gpt-5[x]")).as_deref(), Some("gpt-5"));
        assert_eq!(model_tag(Some("")), None);
        assert_eq!(model_tag(None), None);
    }

    #[test]
    fn the_accent_is_stable_and_from_the_palette() {
        let c = agent_color("abcdef12-0000");
        assert_eq!(c, agent_color("abcdef12-0000"));
        assert!(PALETTE.contains(&c));
        // "a" = 97, 97 % 6 = 1.
        assert_eq!(agent_color("a"), 0x5dffa8);
        assert_eq!(agent_color(""), 0x2bd4ff);
    }

    #[test]
    fn context_tokens_are_compact() {
        assert_eq!(format_context_tokens(None), None);
        assert_eq!(format_context_tokens(Some(0)), None);
        assert_eq!(format_context_tokens(Some(-5)), None);
        assert_eq!(format_context_tokens(Some(999)).as_deref(), Some("999"));
        assert_eq!(format_context_tokens(Some(1000)).as_deref(), Some("1k"));
        assert_eq!(
            format_context_tokens(Some(48_213)).as_deref(),
            Some("48.2k")
        );
        assert_eq!(
            format_context_tokens(Some(1_500_000)).as_deref(),
            Some("1.5M")
        );
    }

    #[test]
    fn elapsed_floors_and_never_goes_negative() {
        assert_eq!(elapsed_since(0, 7_999), "7s");
        assert_eq!(elapsed_since(0, 4 * 60_000 + 59_000), "4m");
        assert_eq!(elapsed_since(0, 2 * 3_600_000), "2h");
        assert_eq!(elapsed_since(0, 3 * 86_400_000), "3d");
        assert_eq!(elapsed_since(10_000, 0), "0s");
    }

    #[test]
    fn headline_prefers_activity_while_running() {
        let a = session(r#"{"activity":"  Running\n tests ","lastResponse":"done it"}"#);
        assert_eq!(agent_headline(&a).as_deref(), Some("Running tests"));
        let done = session(r#"{"state":"done","activity":"x","lastResponse":"all\ndone"}"#);
        assert_eq!(agent_headline(&done).as_deref(), Some("all done"));
        assert_eq!(agent_headline(&session(r#"{"lastResponse":"   "}"#)), None);
    }

    #[test]
    fn the_step_age_only_belongs_to_activity() {
        let a = session(r#"{"activity":"x","activitySince":"2026-06-15 01:44:23"}"#);
        // 2026-06-15T01:44:23Z
        assert_eq!(headline_since(&a), Some(1_781_487_863_000));
        assert_eq!(headline_since(&session(r#"{"lastResponse":"x"}"#)), None);
        let done =
            session(r#"{"state":"done","activity":"x","activitySince":"2026-06-15 01:44:23"}"#);
        assert_eq!(headline_since(&done), None);
        assert_eq!(naru_time_ms(Some("nope")), None);
        assert_eq!(naru_time_ms(Some("1970-01-01 00:00:01")), Some(1000));
    }

    #[test]
    fn stalled_needs_a_process() {
        assert!(is_stalled_row(&session(r#"{"stalled":true}"#)));
        assert!(!is_stalled_row(&session(r#"{"stalled":true,"pid":null}"#)));
        assert!(!is_stalled_row(&session("{}")));
    }

    #[test]
    fn kinds_and_the_interactive_note() {
        assert_eq!(agent_kind_of(&session("{}")), AgentKind::Background);
        assert_eq!(
            agent_kind_of(&session(r#"{"id":null,"kind":"runner","runId":"r1"}"#)),
            AgentKind::Runner
        );
        let tty = session(r#"{"id":null,"kind":"interactive"}"#);
        assert_eq!(agent_kind_of(&tty), AgentKind::Interactive);
        assert_eq!(row_note(&tty), Some("external terminal — not attachable"));
        assert_eq!(row_note(&session("{}")), None);
        // A runner row with no run id falls to interactive, as the web's does.
        assert_eq!(
            agent_kind_of(&session(r#"{"id":null,"kind":"runner"}"#)),
            AgentKind::Interactive
        );
    }

    #[test]
    fn the_live_agent_is_pinned_out_of_the_list() {
        assert_eq!(live_agent_id("live", Some("job2")).as_deref(), Some("job2"));
        assert_eq!(live_agent_id("ended", Some("job2")), None);
        assert_eq!(live_agent_id("live", None), None);
        let list = [
            session(r#"{"id":"job1"}"#),
            session(r#"{"id":"job2"}"#),
            session(r#"{"id":null,"kind":"runner","runId":"r9"}"#),
        ];
        let list: Vec<&AgentSession> = list.iter().collect();
        let (live, rest) = pin_live_agent(&list, Some("job2"));
        assert_eq!(live.and_then(|a| a.id.as_deref()), Some("job2"));
        assert_eq!(rest.len(), 2);
        let (live, rest) = pin_live_agent(&list, Some("run:r9"));
        assert_eq!(live.and_then(|a| a.run_id.as_deref()), Some("r9"));
        assert_eq!(rest.len(), 2);
        let (live, rest) = pin_live_agent(&list, Some("gone"));
        assert!(live.is_none());
        assert_eq!(rest.len(), 3);
        assert!(pin_live_agent(&list, None).0.is_none());
    }

    #[test]
    fn cards_sort_newest_start_first_and_stably() {
        let list = [
            session(r#"{"id":"a","startedAt":100}"#),
            session(r#"{"id":"b","startedAt":300}"#),
            session(r#"{"id":"c","startedAt":100}"#),
            session(r#"{"id":"d","startedAt":200}"#),
        ];
        let ids: Vec<_> = newest_first(&list)
            .iter()
            .map(|a| a.id.clone().unwrap())
            .collect();
        assert_eq!(ids, ["b", "d", "a", "c"]);
    }

    #[test]
    fn equal_length_paths_take_the_first_project() {
        let projects = [
            project("first", Some("/a/x")),
            project("second", Some("/a/y")),
        ];
        // Different folders never tie on one cwd, so a duplicate path does.
        let dup = [project("first", Some("/a")), project("second", Some("/a"))];
        assert_eq!(
            project_for_cwd("/a/x", &dup).map(|p| p.name.as_str()),
            Some("first")
        );
        assert_eq!(
            project_for_cwd("/a/y", &projects).map(|p| p.name.as_str()),
            Some("second")
        );
    }

    #[test]
    fn second_sixty_is_not_a_time() {
        assert_eq!(naru_time_ms(Some("2026-06-15 01:44:60")), None);
        assert!(naru_time_ms(Some("2026-06-15 01:44:59")).is_some());
    }

    #[test]
    fn the_live_card_shows_only_a_permission_wait() {
        let perm = session(r#"{"state":"blocked","waitingFor":"Permission prompt"}"#);
        assert_eq!(live_card_wait(&perm), Some("Permission prompt"));
        let other = session(r#"{"state":"blocked","waitingFor":"input"}"#);
        assert_eq!(live_card_wait(&other), None);
        let working = session(r#"{"waitingFor":"permission"}"#);
        assert_eq!(live_card_wait(&working), None);
    }

    #[test]
    fn a_parked_listen_is_not_work() {
        let listen = child(r#"{"command":"naru live listen --session 3"}"#);
        let old = child(r#"{"name":"zsh -c 'mesa  live\tlisten'"}"#);
        let other = child(r#"{"command":"naru live listener"}"#);
        let glued = child(r#"{"command":"xnaru live listen"}"#);
        let sub = child(r#"{"kind":"subagent","name":"naru live listen"}"#);
        assert!(is_listen_child(&listen));
        assert!(is_listen_child(&old));
        assert!(!is_listen_child(&other));
        assert!(!is_listen_child(&glued));
        assert!(!is_listen_child(&sub));
        let kept = without_listen(vec![&listen, &other, &sub]);
        assert_eq!(kept.len(), 2);
    }

    #[test]
    fn a_done_sessions_leaked_child_is_dropped() {
        let now = naru_time_ms(Some("2026-06-15 12:00:00")).unwrap();
        let a = session(
            r#"{"state":"done","liveShells":1,"children":[
                {"id":null,"kind":"shell","name":"old","detail":null,"startedAt":"2026-06-15 09:00:00",
                 "contextTokens":null,"model":null,"description":null,"command":null,"state":"running"},
                {"id":null,"kind":"shell","name":"fresh","detail":null,"startedAt":"2026-06-15 11:30:00",
                 "contextTokens":null,"model":null,"description":null,"command":null,"state":"running"},
                {"id":null,"kind":"shell","name":"undated","detail":null,"startedAt":null,
                 "contextTokens":null,"model":null,"description":null,"command":null,"state":"running"}]}"#,
        );
        let names: Vec<_> = visible_children(&a, now)
            .iter()
            .map(|c| c.name.clone())
            .collect();
        assert_eq!(names, ["fresh", "undated"]);
        // A working session keeps every child.
        let mut working = a.clone();
        working.state = Some("working".into());
        assert_eq!(visible_children(&working, now).len(), 3);
    }

    #[test]
    fn children_order_running_subagents_first() {
        let fin_sub = child(r#"{"kind":"subagent","name":"a","state":"finished"}"#);
        let run_shell = child(r#"{"name":"b"}"#);
        let run_sub = child(r#"{"kind":"subagent","name":"c"}"#);
        let fin_shell = child(r#"{"name":"d","state":"finished"}"#);
        let run_shell2 = child(r#"{"name":"e"}"#);
        let order: Vec<_> = card_children(vec![
            &fin_sub,
            &run_shell,
            &run_sub,
            &fin_shell,
            &run_shell2,
        ])
        .iter()
        .map(|c| c.name.clone())
        .collect();
        assert_eq!(order, ["c", "b", "e", "a", "d"]);
    }

    #[test]
    fn child_cards_say_one_line() {
        let sub = child(
            r#"{"kind":"subagent","name":"implementer","description":"Fix\nthe bug","detail":"x"}"#,
        );
        assert_eq!(
            child_card(&sub),
            ("implementer".to_string(), Some("Fix the bug".to_string()))
        );
        let sub2 = child(r#"{"kind":"subagent","name":"  ","detail":"read file"}"#);
        assert_eq!(
            child_card(&sub2),
            ("subagent".to_string(), Some("read file".to_string()))
        );
        let sh = child(r#"{"command":"cargo test"}"#);
        assert_eq!(
            child_card(&sh),
            ("shell".to_string(), Some("cargo test".to_string()))
        );
        let sh2 = child(r#"{"command":"cargo test","description":"Run tests"}"#);
        assert_eq!(child_card(&sh2).1.as_deref(), Some("Run tests"));
        assert_eq!(child_card(&child("{}")).1, None);
    }

    #[test]
    fn a_child_clock_needs_a_start() {
        assert_eq!(child_elapsed(None, 0), None);
        assert_eq!(child_elapsed(Some("garbage"), 0), None);
        assert_eq!(
            child_elapsed(Some("1970-01-01 00:01:00"), 125_000).as_deref(),
            Some("1m")
        );
        assert_eq!(
            child_elapsed(Some("1970-01-01 00:01:00"), 0).as_deref(),
            Some("0s")
        );
    }

    // ---- task 2992: the trail, the live activity, the alarms (`agentAlarm.test.ts`)

    #[test]
    fn the_trail_is_newest_first_one_line_and_skips_empties() {
        let a = session(
            r#"{"recentSteps":[{"text":"first","at":"2026-10-12 08:00:00"},
                {"text":"  ","at":null},{"text":"second\n  step","at":null}]}"#,
        );
        assert_eq!(
            step_trail(&a),
            vec![
                TrailStep {
                    text: "second step".into(),
                    at_ms: None
                },
                TrailStep {
                    text: "first".into(),
                    at_ms: naru_time_ms(Some("2026-10-12 08:00:00"))
                },
            ]
        );
    }

    #[test]
    fn the_live_card_is_listening_only_while_a_listen_runs() {
        let listen = child(r#"{"command":"naru live listen"}"#);
        let done = child(r#"{"command":"naru live listen","state":"finished"}"#);
        let sub = child(r#"{"kind":"subagent","name":"Explore"}"#);
        assert_eq!(live_activity(&[listen, sub.clone()]), Activity::Listening);
        assert_eq!(
            live_activity(&[child(r#"{"command":"sleep 5"}"#), sub]),
            Activity::Working
        );
        assert_eq!(live_activity(&[done]), Activity::Working);
        assert_eq!(live_activity(&[]), Activity::Working);
    }

    #[test]
    fn timer_seconds_reads_a_lone_or_backgrounded_sleep_and_alarm_arm() {
        assert_eq!(
            timer_seconds(r#"sleep 1200 & echo "alarm pid $!"; wait $!"#),
            Some(1200.)
        );
        assert_eq!(timer_seconds("sleep 2m"), Some(120.));
        assert_eq!(
            timer_seconds("naru alarm arm recon --after 20m"),
            Some(1200.)
        );
        assert_eq!(timer_seconds("mesa alarm arm --after 90"), Some(90.));
        assert_eq!(timer_seconds("naru alarm arm reviewer"), Some(1200.));
        assert_eq!(timer_seconds("sleep 90"), Some(90.));
        assert_eq!(timer_seconds("sleep 1200 &"), Some(1200.));
        for no in [
            "npm test",
            "echo hi; sleep 5",
            "cat x | sleep 5",
            "sleep infinity",
            "timeout 30 npm test",
            "sleep 30; npm test",
            "sleep 5 && curl http://x",
            "sleep 5 | x",
            "naru task list",
        ] {
            assert_eq!(timer_seconds(no), None, "{no}");
        }
    }

    fn sub_at(name: &str, at: &str, extra: &str) -> AgentChild {
        child(&format!(
            r#"{{"kind":"subagent","id":"agent-{name}","name":"{name}","startedAt":"{at}"{extra}}}"#
        ))
    }

    fn timer_at(at: &str, extra: &str) -> AgentChild {
        child(&format!(
            r#"{{"startedAt":"{at}","command":"sleep 1200 & wait"{extra}}}"#
        ))
    }

    const T0: &str = "2026-01-01 10:00:00";

    fn t0_ms() -> i64 {
        naru_time_ms(Some(T0)).unwrap()
    }

    #[test]
    fn alarms_go_by_label_to_the_newest_of_several() {
        let kids = vec![
            sub_at("Explore", "2026-01-01 09:59:00", ""),
            sub_at("Explore", "2026-01-01 09:59:30", ""),
            sub_at("Plan", "2026-01-01 09:59:50", ""),
            timer_at(T0, r#","description":"Arm alarm for explore recon""#),
        ];
        let r = attribute_alarms(&kids);
        assert_eq!(r.end_of(&kids[0]), None);
        assert_eq!(r.end_of(&kids[1]), Some(t0_ms() + 1_200_000));
        assert_eq!(r.end_of(&kids[2]), None);
        assert!(r.is_hidden(&kids[3]));
    }

    #[test]
    fn alarms_fall_back_to_timing_or_stay_unattributed() {
        let kids = vec![
            sub_at("Explore", "2026-01-01 09:59:00", ""),
            sub_at("Plan", "2026-01-01 09:59:50", ""),
            timer_at(T0, ""),
        ];
        let r = attribute_alarms(&kids);
        assert_eq!(r.end_of(&kids[0]), None);
        assert!(r.end_of(&kids[1]).is_some());

        let kids = vec![
            sub_at("Explore", "2026-01-01 09:50:00", ""),
            sub_at("Plan", "2026-01-01 10:05:00", ""),
            timer_at(T0, ""),
        ];
        let r = attribute_alarms(&kids);
        assert!(!r.is_hidden(&kids[2]));
        assert!(!r.any_left(0));
        let npm = [child(&format!(
            r#"{{"command":"npm test","startedAt":"{T0}"}}"#
        ))];
        assert!(!attribute_alarms(&npm).is_hidden(&npm[0]));
    }

    #[test]
    fn a_finished_subagent_keeps_its_timer_hidden_and_a_finished_timer_shows_no_badge() {
        let kids = vec![
            sub_at("Explore", "2026-01-01 09:59:50", r#","state":"finished""#),
            timer_at(T0, ""),
        ];
        let r = attribute_alarms(&kids);
        assert!(r.is_hidden(&kids[1]));
        assert_eq!(r.end_of(&kids[0]), Some(t0_ms() + 1_200_000));

        let kids = vec![
            sub_at("Explore", "2026-01-01 09:59:50", ""),
            timer_at(T0, r#","state":"finished""#),
        ];
        let r = attribute_alarms(&kids);
        assert!(r.is_hidden(&kids[1]));
        assert_eq!(r.end_of(&kids[0]), None);
    }

    #[test]
    fn alarms_read_the_eval_body_of_a_raw_ps_name_and_drop_out_of_the_cards() {
        let kids = vec![
            sub_at("Explore", "2026-01-01 09:59:50", ""),
            child(&format!(
                r#"{{"startedAt":"{T0}","name":"/bin/zsh -c source /x/snap && eval 'sleep 600 & wait' < /dev/null && pwd"}}"#
            )),
        ];
        let r = attribute_alarms(&kids);
        assert_eq!(r.end_of(&kids[0]), Some(t0_ms() + 600_000));
        assert!(r.any_left(t0_ms()));
        assert!(!r.any_left(t0_ms() + 600_000));
        let a = AgentSession {
            children: kids,
            ..session("{}")
        };
        let shown = visible_children(&a, t0_ms());
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].name, "Explore");
    }

    #[test]
    fn the_countdown_rounds_up_and_ends_at_zero() {
        assert_eq!(format_countdown(1_182_000), "19:42");
        assert_eq!(format_countdown(3_725_000), "1:02:05");
        assert_eq!(format_countdown(400), "0:01");
        assert_eq!(remaining_ms(1000, 1000), None);
        assert_eq!(remaining_ms(2000, 1000), Some(1000));
    }
}
