//! The CC Dashboard (task 2897): the `dashboard` route, the first-launch
//! screen. A port of `frontend/src/pages/CCDashboardView.tsx` over the
//! calls `naru cc summary` / `naru cc scorecard` / the live and usage
//! endpoints make: `cc::sync` then `cc::collect` (or `collect_since` for the
//! two subscription windows, whose cutoff the usage read supplies) on a store
//! of its own off the data thread (`Data::open_store`), as is `cc::live`. The
//! one HTTP read is subscription usage: serve's cached `GET /api/cc/usage`,
//! as the web's and the header chips' (task 2998), never `usage::fetch()`
//! here: a second caller on the same token is answered 429.
//!
//! Reload rules (`docs/desktop.md`): on opening the screen, a window change,
//! Refresh, and every 20 s while the screen is open; live sessions every 5 s
//! and subscription usage every 60 s while the overview shows. Not on a
//! `Changes` (collecting is expensive and the transcripts are not the db).
//!
//! The formatters, sort, donut folding and bar scales are plain functions with
//! unit tests below; the render half only draws what they return.

use crate::Main;
use crate::inbox::button;
use crate::panels::tagged;
use crate::serve::Serve;
use crate::theme::{self, tokens};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, BoxShadow, Context, Div, Entity, Hsla, InteractiveElement,
    IntoElement, ParentElement, Role, Stateful, StatefulInteractiveElement, Styled, Subscription,
    WeakEntity, Window, div, px, relative, rgb,
};
use gpui_component::ActiveTheme;
use gpui_component::chart::PieChart;
use gpui_component::input::{Input, InputEvent, InputState};
use naru::core::cc as core_cc;
use naru::core::{
    CcDashboard, CcLive, CcModelChange, CcOverview, CcScorecardRow, CcUsage, CcUsageWindow, Error,
};
use std::collections::HashMap;
use std::time::Duration;

pub const ROUTE: &str = "dashboard";

/// The project tab that is this screen scoped to one project
/// (`projects/<id>/dashboard`, the web's `CCDashboardView projectId=...`).
pub const PROJECT_TAB: &str = "dashboard";

/// Which dashboard `route` is: `Some(None)` for the global one,
/// `Some(Some(id))` for project `id`'s tab, `None` for any other route.
pub fn scope_of(route: &str) -> Option<Option<i64>> {
    if route == ROUTE {
        return Some(None);
    }
    (crate::route::project_tab(route) == Some(PROJECT_TAB))
        .then(|| crate::route::project_id(route))
        .flatten()
        .map(Some)
}

/// The windows the selector offers: `(id, label)`, the web's list. The two
/// `cc-*` ids are the subscription windows.
pub const WINDOWS: [(&str, &str); 6] = [
    ("7d", "7 days"),
    ("30d", "30 days"),
    ("90d", "90 days"),
    ("all", "All time"),
    ("cc-5h", "Current 5H CC session"),
    ("cc-7d", "Current 7D CC session"),
];

/// The window the screen opens on (the web's default).
pub const DEFAULT_WINDOW: &str = "30d";

/// The poller's tick; the other cadences are multiples of it.
const TICK: Duration = Duration::from_secs(5);
/// Every `n`th tick: the dashboard (20 s) and the usage card (60 s).
const DASH_EVERY: u64 = 4;
const USAGE_EVERY: u64 = 12;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Overview,
    SkillsAgents,
    Projects,
    Sessions,
}

pub const TABS: [Tab; 4] = [
    Tab::Overview,
    Tab::SkillsAgents,
    Tab::Projects,
    Tab::Sessions,
];

impl Tab {
    pub fn id(self) -> &'static str {
        match self {
            Tab::Overview => "overview",
            Tab::SkillsAgents => "skills-agents",
            Tab::Projects => "projects",
            Tab::Sessions => "sessions",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Tab::Overview => "Overview",
            Tab::SkillsAgents => "Skills & Agents",
            Tab::Projects => "Projects",
            Tab::Sessions => "Sessions",
        }
    }
}

// ---- formatters (frontend/src/sessionDetail.ts, ccScorecard.ts) ----

/// JS `Math.round`: half rounds up.
fn js_round(x: f64) -> i64 {
    (x + 0.5).floor() as i64
}

/// JS `Number.prototype.toFixed`: a tie picks the larger magnitude (Rust's
/// `{:.N}` rounds a tie to even, so `1.25` → `1.2` there and `1.3` here).
pub fn to_fixed(x: f64, digits: usize) -> String {
    let p = 10f64.powi(digits as i32);
    let scaled = x.abs() * p;
    let tie = scaled.fract() == 0.5;
    let v = if tie {
        (scaled.floor() + 1.0) / p
    } else {
        x.abs()
    };
    let s = format!("{:.*}", digits, v);
    if x < 0.0 && s.chars().any(|c| c.is_ascii_digit() && c != '0') {
        format!("-{s}")
    } else {
        s
    }
}

/// `n.toLocaleString()` for an integer: comma-grouped.
pub fn fmt_int(n: i64) -> String {
    let digits = n.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    if n < 0 { format!("-{out}") } else { out }
}

pub fn fmt_tok(n: i64) -> String {
    let f = n as f64;
    if f >= 1e9 {
        format!("{}B", to_fixed(f / 1e9, 2))
    } else if f >= 1e6 {
        format!("{}M", to_fixed(f / 1e6, 2))
    } else if f >= 1e3 {
        format!("{}k", to_fixed(f / 1e3, 1))
    } else {
        n.to_string()
    }
}

pub fn fmt_usd(n: f64) -> String {
    if n >= 1000.0 {
        format!("${}k", to_fixed(n / 1000.0, 2))
    } else {
        format!("${}", to_fixed(n, 2))
    }
}

pub fn fmt_pct(n: f64) -> String {
    format!("{}%", to_fixed(n * 100.0, 1))
}

/// The dashboard's coarse minutes/hours reading (`fmtMin`).
pub fn fmt_min(n: f64) -> String {
    if n >= 60.0 {
        format!("{}h", to_fixed(n / 60.0, 1))
    } else {
        format!("{}m", js_round(n))
    }
}

pub fn fmt_ago(s: i64) -> String {
    if s < 60 {
        format!("{s}s ago")
    } else if s < 3600 {
        format!("{}m ago", s / 60)
    } else {
        format!("{}h ago", s / 3600)
    }
}

/// Drops the `claude-` prefix and a `-YYYYMMDD` suffix (`shortModel`).
pub fn short_model(model: &str) -> Option<String> {
    if model.is_empty() {
        return None;
    }
    let m = model.strip_prefix("claude-").unwrap_or(model);
    let m = match m.rsplit_once('-') {
        Some((head, tail)) if tail.len() == 8 && tail.bytes().all(|b| b.is_ascii_digit()) => head,
        _ => m,
    };
    Some(m.to_string())
}

fn model_label(m: &str) -> String {
    short_model(m).unwrap_or_else(|| m.to_string())
}

fn models_label(models: &[String]) -> String {
    models
        .iter()
        .map(|m| model_label(m))
        .collect::<Vec<_>>()
        .join(", ")
}

/// `45s` / `3m 05s` / `1h 02m` (`fmtWall`).
pub fn fmt_wall(secs: f64) -> String {
    let s = js_round(secs.max(0.0));
    if s < 60 {
        return format!("{s}s");
    }
    let m = s / 60;
    if m < 60 {
        return format!("{m}m {:02}s", s % 60);
    }
    format!("{}h {:02}m", m / 60, m % 60)
}

pub fn fmt_run_cost(n: f64) -> String {
    if n == 0.0 {
        "$0.00".into()
    } else if n < 0.01 {
        "<$0.01".into()
    } else {
        format!("${}", to_fixed(n, 2))
    }
}

pub fn fmt_turns(n: f64) -> String {
    if n.fract() == 0.0 {
        format!("{}", n as i64)
    } else {
        to_fixed(n, 1)
    }
}

/// `n` live boards as the badge a session row wears, none for 0/absent.
pub fn board_badge(count: Option<i64>) -> Option<String> {
    match count {
        Some(1) => Some("1 board".into()),
        Some(n) if n > 1 => Some(format!("{n} boards")),
        _ => None,
    }
}

/// `YYYY-MM-DD HH:MM` of an ISO start (`replace('T', ' ').slice(0, 16)`).
pub fn fmt_start(start: &str) -> String {
    start.replace('T', " ").chars().take(16).collect()
}

/// `done 3/4 · requeued 1`, or `—` when no run linked to a task.
pub fn fmt_outcome(r: &CcScorecardRow) -> String {
    if r.task_runs == 0 {
        "—".into()
    } else {
        format!(
            "done {}/{} · requeued {}",
            r.task_done, r.task_runs, r.task_requeued
        )
    }
}

fn outcome_rate(r: &CcScorecardRow) -> f64 {
    if r.task_runs == 0 {
        -1.0
    } else {
        r.task_done as f64 / r.task_runs as f64
    }
}

fn model_with_effort(model: &Option<String>, effort: &Option<String>) -> String {
    let m = model
        .as_deref()
        .and_then(short_model)
        .unwrap_or_else(|| "unset".into());
    match effort {
        Some(e) if !e.is_empty() => format!("{m} ({e})"),
        _ => m,
    }
}

/// `opus → sonnet (high)`; a first version reads `set to opus`.
pub fn fmt_model_change(c: &CcModelChange) -> String {
    let to = model_with_effort(&c.to_model, &c.to_effort);
    if c.from_model.is_none() && c.from_effort.is_none() {
        return format!("set to {to}");
    }
    format!(
        "{} → {to}",
        model_with_effort(&c.from_model, &c.from_effort)
    )
}

/// Newest first, then by agent.
pub fn sorted_changes(changes: &[CcModelChange]) -> Vec<&CcModelChange> {
    let mut out: Vec<&CcModelChange> = changes.iter().collect();
    out.sort_by(|a, b| b.at.cmp(&a.at).then_with(|| a.agent.cmp(&b.agent)));
    out
}

// ---- subscription usage ----

/// The window's utilization clamped to 0–100.
pub fn usage_pct(w: &CcUsageWindow) -> f64 {
    if w.utilization.is_finite() {
        w.utilization.clamp(0.0, 100.0)
    } else {
        0.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    Ok,
    Warn,
    Crit,
}

/// Warn from 70 %, critical from 90 %.
pub fn usage_severity(pct: f64) -> Severity {
    if pct >= 90.0 {
        Severity::Crit
    } else if pct >= 70.0 {
        Severity::Warn
    } else {
        Severity::Ok
    }
}

/// Days since 1970-01-01 of a civil date.
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// Unix seconds of `YYYY-MM-DDTHH:MM:SS[.frac](Z|±HH:MM)`.
pub fn parse_iso_unix(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() < 19 || b[4] != b'-' || b[7] != b'-' || !(b[10] == b'T' || b[10] == b' ') {
        return None;
    }
    let num = |a: usize, z: usize| s.get(a..z)?.parse::<i64>().ok();
    let (y, mo, d) = (num(0, 4)?, num(5, 7)?, num(8, 10)?);
    let (h, mi, se) = (num(11, 13)?, num(14, 16)?, num(17, 19)?);
    let mut rest = &s[19..];
    if let Some(frac) = rest.strip_prefix('.') {
        rest = frac.trim_start_matches(|c: char| c.is_ascii_digit());
    }
    let offset = match rest {
        "" | "Z" => 0,
        r if r.len() == 6 && (r.starts_with('+') || r.starts_with('-')) => {
            let secs =
                r.get(1..3)?.parse::<i64>().ok()? * 3600 + r.get(4..6)?.parse::<i64>().ok()? * 60;
            if r.starts_with('-') { -secs } else { secs }
        }
        _ => return None,
    };
    Some(days_from_civil(y, mo, d) * 86400 + h * 3600 + mi * 60 + se - offset)
}

/// `resets in 1h 48m` / `2d 4h` (`fmtReset`).
pub fn fmt_reset(resets_unix: i64, now_unix: i64) -> String {
    let secs = resets_unix - now_unix;
    if secs <= 0 {
        return "resetting…".into();
    }
    let mins = secs / 60;
    if mins < 60 {
        return format!("resets in {mins}m");
    }
    let hrs = mins / 60;
    if hrs < 24 {
        return format!("resets in {hrs}h {}m", mins % 60);
    }
    format!("resets in {}d {}h", hrs / 24, hrs % 24)
}

fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// `HH:MM:SS UTC` of a Unix time.
pub fn fmt_hms(unix: i64) -> String {
    let s = unix.rem_euclid(86400);
    format!("{:02}:{:02}:{:02} UTC", s / 3600, s % 3600 / 60, s % 60)
}

// ---- charts ----

/// Palette slots for the model donut: seven colours, then `other`.
pub const OTHER_SLOT: usize = 7;

/// One donut slice: the model (or `other`), its tokens, its palette slot.
#[derive(Clone, Debug, PartialEq)]
pub struct SliceSpec {
    pub label: String,
    pub value: i64,
    pub slot: usize,
}

/// The top six models by the order given (the dashboard sorts by tokens),
/// the rest folded into one `other` slice when it holds any tokens.
pub fn fold_slices(models: &[(String, i64)]) -> Vec<SliceSpec> {
    let mut out: Vec<SliceSpec> = models
        .iter()
        .take(6)
        .enumerate()
        .map(|(i, (label, value))| SliceSpec {
            label: label.clone(),
            value: *value,
            slot: i,
        })
        .collect();
    let rest: i64 = models.iter().skip(6).map(|(_, v)| v).sum();
    if rest > 0 {
        out.push(SliceSpec {
            label: "other".into(),
            value: rest,
            slot: OTHER_SLOT,
        });
    }
    out
}

/// The independent scales of the daily chart: `(up, down)` is the largest
/// day's cache (read + write) and input + output.
pub fn daily_scales(daily: &[naru::core::CcDayPoint]) -> (i64, i64) {
    let up = daily
        .iter()
        .map(|d| d.tokens.cache_read + d.tokens.cache_creation)
        .max()
        .unwrap_or(0)
        .max(0);
    let down = daily
        .iter()
        .map(|d| d.tokens.input + d.tokens.output)
        .max()
        .unwrap_or(0)
        .max(0);
    (up, down)
}

/// Pixel heights of `values` against `max` over `span` pixels; any nonzero
/// value is floored to one pixel so activity is visible.
pub fn bar_heights(values: &[i64], max: i64, span: f32) -> Vec<f32> {
    values
        .iter()
        .map(|&v| {
            if v > 0 && max > 0 {
                (v as f32 / max as f32 * span).max(1.0)
            } else {
                0.0
            }
        })
        .collect()
}

// ---- sorting (frontend/src/components/ccTable.tsx) ----

#[derive(Clone, Debug, PartialEq, PartialOrd)]
pub enum SortVal {
    Num(f64),
    Text(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sort {
    pub key: &'static str,
    pub desc: bool,
}

impl Sort {
    /// A header click: the same key flips direction, a new key starts descending.
    pub fn clicked(self, key: &'static str) -> Sort {
        if self.key == key {
            Sort {
                key,
                desc: !self.desc,
            }
        } else {
            Sort { key, desc: true }
        }
    }
}

/// A table column over rows of `T`.
struct Col<T> {
    key: &'static str,
    label: &'static str,
    numeric: bool,
    /// A fixed pixel width; `None` is a flexible column.
    width: Option<f32>,
    render: fn(&T) -> String,
    sort: Option<fn(&T) -> SortVal>,
}

/// `rows` ordered by the sort column (stable; a column with no sort key, or an
/// unknown key, keeps the given order).
fn sorted<'a, T>(rows: &'a [T], cols: &[Col<T>], sort: Sort) -> Vec<&'a T> {
    let mut out: Vec<&T> = rows.iter().collect();
    if let Some(f) = cols.iter().find(|c| c.key == sort.key).and_then(|c| c.sort) {
        out.sort_by(|a, b| {
            let (x, y) = (f(a), f(b));
            let o = x.partial_cmp(&y).unwrap_or(std::cmp::Ordering::Equal);
            if sort.desc { o.reverse() } else { o }
        });
    }
    out
}

fn num(n: f64) -> SortVal {
    SortVal::Num(n)
}

fn text(s: &str) -> SortVal {
    SortVal::Text(s.to_string())
}

// ---- KPI cards ----

/// A KPI card: the web's formatted `value`/`sub`, and `raw`, the exact number
/// from the overview that the card's accessibility label carries so a live
/// check can compare it with `naru cc summary`.
pub struct Kpi {
    pub id: &'static str,
    pub label: &'static str,
    pub raw: String,
    pub value: String,
    pub sub: String,
}

pub fn kpis(o: &CcOverview) -> [Kpi; 6] {
    let est_sub = [
        if o.headless_cost_usd > 0.0 {
            format!("incl. {} headless", fmt_usd(o.headless_cost_usd))
        } else {
            "estimated".to_string()
        },
        if o.unpriced_models.is_empty() {
            String::new()
        } else {
            format!("unpriced ($0): {}", o.unpriced_models.join(", "))
        },
    ]
    .into_iter()
    .filter(|s| !s.is_empty())
    .collect::<Vec<_>>()
    .join(" · ");
    [
        Kpi {
            id: "cc-kpi-sessions",
            label: "Sessions",
            raw: o.sessions.to_string(),
            value: fmt_int(o.sessions),
            sub: format!("{} active days", o.active_days),
        },
        Kpi {
            id: "cc-kpi-messages",
            label: "Messages",
            raw: o.messages.to_string(),
            value: fmt_int(o.messages),
            sub: format!(
                "{} tok/session",
                fmt_int(js_round(o.avg_tokens_per_session))
            ),
        },
        Kpi {
            id: "cc-kpi-tokens",
            label: "Tokens",
            raw: o.total_tokens.to_string(),
            value: fmt_tok(o.total_tokens),
            sub: format!(
                "{} in · {} out",
                fmt_tok(o.tokens.input),
                fmt_tok(o.tokens.output)
            ),
        },
        Kpi {
            id: "cc-kpi-cost",
            label: "Est. cost",
            raw: format!("{:.2}", o.est_cost_usd),
            value: fmt_usd(o.est_cost_usd),
            sub: est_sub,
        },
        Kpi {
            id: "cc-kpi-cache-hit",
            label: "Cache hit",
            raw: format!("{:.4}", o.cache_hit_ratio),
            value: fmt_pct(o.cache_hit_ratio),
            sub: format!("{} cached", fmt_tok(o.tokens.cache_read)),
        },
        Kpi {
            id: "cc-kpi-avg-session",
            label: "Avg session",
            raw: format!("{:.2}", o.avg_session_minutes),
            value: fmt_min(o.avg_session_minutes),
            sub: format!("median {}", fmt_min(o.median_session_minutes)),
        },
    ]
}

// ---- state ----

/// What one load brings: the dashboard (sessions capped for display) and the
/// scorecard, which has no window, only the typed `since` / `until` bounds.
pub struct Loaded {
    pub dash: CcDashboard,
    pub score: Vec<CcScorecardRow>,
    pub changes: Vec<CcModelChange>,
    /// Why the scorecard did not load (the dashboard around it did).
    pub score_error: Option<String>,
}

/// The dashboard screen's state.
pub struct Dashboard {
    /// The project the state below is scoped to; `None` is the global
    /// dashboard. Switching scope starts the state over.
    scope: Option<i64>,
    /// Bumped when the scope changes, so the old visit's poller stops.
    poll_gen: u64,
    window: &'static str,
    tab: Tab,
    data: Option<Loaded>,
    error: Option<String>,
    /// Bumped per load started; `applied` is the newest one whose answer was
    /// taken, so a slow older load never replaces a newer one.
    generation: u64,
    applied: u64,
    /// A dashboard load is in flight (the poller skips while it is).
    loading: bool,
    /// Sequence numbers of the live and usage reads, so an out-of-order
    /// answer never replaces a newer one.
    live_seq: u64,
    live_applied: u64,
    usage_seq: u64,
    usage_applied: u64,
    live_minutes: i64,
    live: Option<CcLive>,
    usage: Option<Result<CcUsage, String>>,
    sorts: HashMap<&'static str, Sort>,
    polling: bool,
    /// The scorecard's `since` / `until (exclusive)` bounds as typed (empty:
    /// unbounded); `naru cc scorecard --since/--until`'s values, validated by
    /// core, so a bad one shows as the scorecard's error.
    score_since: String,
    score_until: String,
    since_input: Option<Entity<InputState>>,
    until_input: Option<Entity<InputState>>,
    _bound_subs: Vec<Subscription>,
}

impl Default for Dashboard {
    fn default() -> Self {
        Dashboard {
            scope: None,
            poll_gen: 0,
            window: DEFAULT_WINDOW,
            tab: Tab::Overview,
            data: None,
            error: None,
            generation: 0,
            applied: 0,
            loading: false,
            live_seq: 0,
            live_applied: 0,
            usage_seq: 0,
            usage_applied: 0,
            live_minutes: 15,
            live: None,
            usage: None,
            sorts: HashMap::new(),
            polling: false,
            score_since: String::new(),
            score_until: String::new(),
            since_input: None,
            until_input: None,
            _bound_subs: Vec::new(),
        }
    }
}

impl Dashboard {
    /// The project the dashboard is scoped to (`None`: the global one).
    pub fn scope(&self) -> Option<i64> {
        self.scope
    }

    /// The selected window id.
    pub fn window(&self) -> &str {
        self.window
    }

    pub fn tab(&self) -> Tab {
        self.tab
    }

    /// The loaded dashboard's `(window, generated_at_unix)`.
    pub fn generated(&self) -> Option<(&str, i64)> {
        let d = &self.data.as_ref()?.dash;
        Some((d.window.as_str(), d.generated_at_unix))
    }

    pub fn overview(&self) -> Option<&CcOverview> {
        self.data.as_ref().map(|l| &l.dash.overview)
    }

    pub fn loaded(&self) -> Option<&Loaded> {
        self.data.as_ref()
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// The sort a header click chose for `table`, `None` while it is still on
    /// the table's initial one.
    pub fn sort(&self, table: &str) -> Option<(&'static str, bool)> {
        self.sorts.get(table).map(|s| (s.key, s.desc))
    }

    pub fn live(&self) -> Option<&CcLive> {
        self.live.as_ref()
    }

    pub fn usage(&self) -> Option<&Result<CcUsage, String>> {
        self.usage.as_ref()
    }

    /// The scorecard's `(since, until)` bounds as typed.
    pub fn score_bounds(&self) -> (&str, &str) {
        (&self.score_since, &self.score_until)
    }
}

/// `naru cc summary`'s read, `naru cc scorecard`'s beside it; for a project
/// (`scope`), `GET /api/projects/<id>/cc`'s read and no scorecard (the
/// scoped page shows none).
///
/// `since` is the open subscription window's start for `cc-5h` / `cc-7d`,
/// found beforehand (off the data thread: the usage read is HTTP).
fn load(
    store: &mut naru::core::Store,
    window: &str,
    since: Option<i64>,
    scope: Option<i64>,
    bounds: (&str, &str),
) -> naru::core::Result<Loaded> {
    // As the API handler: the project first (an unknown id is `not_found`
    // before any sync), its sessions are those under its folder or any it
    // had before (`previous_paths`).
    let paths = match scope {
        None => None,
        Some(id) => {
            let project = store.get_project(id)?;
            let mut paths = project.previous_paths;
            paths.extend(project.local_path);
            Some(paths)
        }
    };
    {
        // One sync at a time across the app's loads: each runs on its own
        // connection, so a Refresh or window change during a cold sync would
        // otherwise re-parse every transcript beside it; after the wait its
        // own sync finds the first one's cursors and is nearly free.
        static SYNC: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _one = SYNC.lock().unwrap_or_else(|e| e.into_inner());
        core_cc::sync(store, false)?;
    }
    let mut dash = match (&paths, since) {
        (None, None) => core_cc::collect(store, window)?,
        (None, Some(since)) => core_cc::collect_since(store, window, since)?,
        (Some(paths), since) => {
            let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
            match since {
                None => core_cc::collect_for_project(store, window, &paths)?,
                Some(since) => core_cc::collect_for_project_since(store, window, since, &paths)?,
            }
        }
    };
    // The totals are the overview's; only the displayed rows are capped.
    dash.sessions.truncate(core_cc::MAX_SESSION_ROWS);
    let (score, changes, score_error) = if scope.is_some() {
        (Vec::new(), Vec::new(), None)
    } else {
        // As the web client (scorecardQuery in api.ts): a blank input is no bound.
        fn bound(s: &str) -> Option<&str> {
            (!s.trim().is_empty()).then_some(s)
        }
        match core_cc::scorecard(store, bound(bounds.0), bound(bounds.1), None) {
            Ok(card) => (card.rows, card.model_changes, None),
            Err(e) => (Vec::new(), Vec::new(), Some(e.to_string())),
        }
    };
    Ok(Loaded {
        dash,
        score,
        changes,
        score_error,
    })
}

/// Subscription usage as serve caches it (`GET /api/cc/usage`, the web
/// card's read); blocking, so off the main thread.
fn read_usage() -> Result<CcUsage, String> {
    let value = Serve::from_env().get("/api/cc/usage")?;
    serde_json::from_value(value).map_err(|e| format!("/api/cc/usage: {e}"))
}

impl Main {
    /// Loads the dashboard (and its live and usage cards, and starts the
    /// poller) when it is the open screen.
    pub(crate) fn load_dashboard(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(scope) = scope_of(&self.screen()) else {
            return;
        };
        if self.dashboard.scope != scope {
            // Another project's (or the global) numbers: start over.
            let old = std::mem::take(&mut self.dashboard);
            self.dashboard.scope = scope;
            self.dashboard.poll_gen = old.poll_gen + 1;
            self.dashboard.generation = old.generation;
            self.dashboard.live_seq = old.live_seq;
            self.dashboard.usage_seq = old.usage_seq;
        }
        // Inputs need `&mut Window`; made right after this call returns.
        cx.defer_in(window, |this, window, cx| {
            this.ensure_bound_inputs(window, cx);
            cx.notify();
        });
        self.start_dashboard_poll(window, cx);
        self.refresh_dashboard(window, cx);
        // Live sessions and subscription usage are account-wide: the scoped
        // page has neither (as on the web).
        if scope.is_none() {
            self.refresh_live(window, cx);
            self.refresh_usage(window, cx);
        }
    }

    /// The scorecard's two date inputs, made once. A complete date (or an
    /// emptied box) reloads the scorecard, as the web's date input does on
    /// each pick; a half-typed one waits.
    fn ensure_bound_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dashboard.since_input.is_some() {
            return;
        }
        let mut subs = Vec::new();
        let mut make = |until: bool, window: &mut Window, cx: &mut Context<Self>| {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder("YYYY-MM-DD"));
            subs.push(cx.subscribe_in(
                &input,
                window,
                move |this, input, event: &InputEvent, window, cx| {
                    if !matches!(event, InputEvent::Change) {
                        return;
                    }
                    let value = input.read(cx).value().trim().to_string();
                    if !value.is_empty() && value.len() < 10 {
                        return;
                    }
                    let d = &mut this.dashboard;
                    let slot = if until {
                        &mut d.score_until
                    } else {
                        &mut d.score_since
                    };
                    if *slot != value {
                        *slot = value;
                        this.refresh_dashboard(window, cx);
                    }
                },
            ));
            input
        };
        let since = make(false, window, cx);
        let until = make(true, window, cx);
        self.dashboard.since_input = Some(since);
        self.dashboard.until_input = Some(until);
        self.dashboard._bound_subs = subs;
    }

    /// The screen is open but nothing was ever loaded or started (a saved
    /// project route that turned out gone lands here).
    pub(crate) fn dashboard_unstarted(&self) -> bool {
        scope_of(&self.screen()).is_some()
            && !self.dashboard.polling
            && self.dashboard.data.is_none()
    }

    fn session_open(&self) -> bool {
        self.cc_session.open_session().is_some()
    }

    /// One poller per screen visit: 5 s ticks, each stage on its own multiple.
    fn start_dashboard_poll(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.dashboard.polling {
            return;
        }
        self.dashboard.polling = true;
        let (scope, poll_gen) = (self.dashboard.scope, self.dashboard.poll_gen);
        let executor = cx.background_executor().clone();
        cx.spawn_in(window, async move |this, cx| {
            let mut tick: u64 = 0;
            loop {
                executor.timer(TICK).await;
                tick += 1;
                let keep = this.update_in(cx, |this, window, cx| {
                    if this.dashboard.poll_gen != poll_gen {
                        // The scope changed: that visit has its own poller.
                        return false;
                    }
                    if scope_of(&this.screen()) != Some(scope) {
                        this.dashboard.polling = false;
                        return false;
                    }
                    if this.session_open() {
                        return true;
                    }
                    if scope.is_none() && this.dashboard.tab == Tab::Overview {
                        this.refresh_live(window, cx);
                        if tick.is_multiple_of(USAGE_EVERY) {
                            this.refresh_usage(window, cx);
                        }
                    }
                    if tick.is_multiple_of(DASH_EVERY) && !this.dashboard.loading {
                        this.refresh_dashboard(window, cx);
                    }
                    true
                });
                if !matches!(keep, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    pub(crate) fn refresh_dashboard(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.dashboard.generation += 1;
        self.dashboard.loading = true;
        let generation = self.dashboard.generation;
        let id = self.dashboard.window;
        let scope = self.dashboard.scope;
        let bounds = (
            self.dashboard.score_since.clone(),
            self.dashboard.score_until.clone(),
        );
        let data = self.data.clone();
        let executor = cx.background_executor().clone();
        // A subscription window's start comes from the usage endpoint: fetch
        // it off the data thread (a reasonably fresh card answer is reused).
        let fresh = self
            .dashboard
            .usage
            .as_ref()
            .and_then(|u| u.as_ref().ok())
            .filter(|u| now_unix() - u.fetched_at_unix < 30)
            .cloned();
        let fetch = core_cc::is_usage_window(id).then(|| {
            cx.background_spawn(async move {
                match fresh {
                    Some(u) => Ok(u),
                    None => read_usage(),
                }
            })
        });
        cx.spawn_in(window, async move |this, cx| {
            let since: Result<Option<i64>, Error> = match fetch {
                None => Ok(None),
                Some(task) => match task.await {
                    Err(e) => Err(Error::Unavailable(e)),
                    Ok(usage) => core_cc::usage_window_start(id, &usage)
                        .map(Some)
                        .ok_or_else(|| {
                            Error::Unavailable(format!("no open {id} usage window to report on"))
                        }),
                },
            };
            // On a store of its own (`Data::open_store`), off the data thread:
            // a cold sync indexes every transcript (58 s on a fresh db, task
            // 2959), and on the data thread every other screen's reads, and
            // its outside-commit polling, would wait behind it.
            let loaded = match since {
                Err(e) => Err(e.to_string()),
                Ok(since) => {
                    executor
                        .spawn(async move {
                            let mut store = data
                                .open_store()
                                .map_err(|why| crate::data::Error::Open(why).to_string())?;
                            load(&mut store, id, since, scope, (&bounds.0, &bounds.1))
                                .map_err(|e| e.to_string())
                        })
                        .await
                }
            };
            this.update(cx, |this, cx| {
                let d = &mut this.dashboard;
                if generation == d.generation {
                    d.loading = false;
                }
                if generation <= d.applied || d.window != id || d.scope != scope {
                    return;
                }
                d.applied = generation;
                match loaded {
                    Ok(l) => {
                        d.data = Some(l);
                        d.error = None;
                    }
                    Err(e) => {
                        // A failure keeps what is shown, unless that is
                        // another window's numbers.
                        if d.data
                            .as_ref()
                            .is_some_and(|l| !l.dash.window.eq_ignore_ascii_case(id))
                        {
                            d.data = None;
                        }
                        d.error = Some(e);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn refresh_live(&mut self, window: &Window, cx: &mut Context<Self>) {
        let minutes = self.dashboard.live_minutes;
        self.dashboard.live_seq += 1;
        let seq = self.dashboard.live_seq;
        let task = cx.background_spawn(async move { core_cc::live(minutes) });
        cx.spawn_in(window, async move |this, cx| {
            let view = task.await;
            this.update(cx, |this, cx| {
                if this.dashboard.live_minutes == view.window_minutes
                    && seq > this.dashboard.live_applied
                {
                    this.dashboard.live_applied = seq;
                    this.dashboard.live = Some(view);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn refresh_usage(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.dashboard.usage_seq += 1;
        let seq = self.dashboard.usage_seq;
        let task = cx.background_spawn(async move { read_usage() });
        cx.spawn_in(window, async move |this, cx| {
            let usage = task.await;
            this.update(cx, |this, cx| {
                if seq > this.dashboard.usage_applied {
                    this.dashboard.usage_applied = seq;
                    this.dashboard.usage = Some(usage);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn dashboard_window(&mut self, id: &'static str, window: &Window, cx: &mut Context<Self>) {
        if self.dashboard.window != id {
            self.dashboard.window = id;
            cx.notify();
        }
        self.refresh_dashboard(window, cx);
    }

    fn dashboard_tab(&mut self, tab: Tab, window: &Window, cx: &mut Context<Self>) {
        self.dashboard.tab = tab;
        cx.notify();
        if tab == Tab::Overview {
            self.refresh_live(window, cx);
        }
    }

    fn dashboard_live_minutes(&mut self, minutes: i64, window: &Window, cx: &mut Context<Self>) {
        self.dashboard.live_minutes = minutes;
        cx.notify();
        self.refresh_live(window, cx);
    }

    fn dashboard_sort(
        &mut self,
        table: &'static str,
        initial: Sort,
        key: &'static str,
        cx: &mut Context<Self>,
    ) {
        let cur = self.dashboard.sorts.get(table).copied().unwrap_or(initial);
        self.dashboard.sorts.insert(table, cur.clicked(key));
        cx.notify();
    }

    /// The session whose detail is open over the dashboard, if any.
    pub fn opened_cc_session(&self) -> Option<&str> {
        self.cc_session.open_session()
    }

    /// The dashboard screen's state.
    pub fn dashboard(&self) -> &Dashboard {
        &self.dashboard
    }
}

// ---- render ----

/// A glow: the `box-shadow: 0 0 <blur> <color>` the web's active tab and live
/// dot carry.
fn glow(color: Hsla, blur: f32) -> BoxShadow {
    let mut s = BoxShadow::new(px(0.), px(0.), color);
    s.blur_radius = px(blur);
    s
}

/// A filled box with a transparent 1px border: the `--r-md` corners of the
/// web's `.cc-panel` / `.cc-kpi` / `.cc-live-card`, which never draw outlines.
pub(crate) fn filled<E: Styled>(el: E, fill: Hsla) -> E {
    el.bg(fill)
        .border_1()
        .border_color(Hsla::transparent_black())
        .rounded(theme::tokens::RADIUS_MD)
}

/// A tab (`.tabs button`): muted text on the `--border` edge; the active one is
/// `--cyan` text and edge with an 8px `--cyan-dim` glow.
pub(crate) fn tab(id: String, label: &str, on: bool, cx: &App) -> Stateful<Div> {
    let p = theme::palette(cx);
    let aria = if on {
        format!("{label} (selected)")
    } else {
        label.to_string()
    };
    let (text, edge, glow_on) = if on {
        (p.cyan, p.cyan, vec![glow(p.cyan_dim, 8.)])
    } else {
        (p.muted, p.border, Vec::new())
    };
    theme::button(tagged(id, aria), false, true, cx)
        .text_color(text)
        .border_color(edge)
        .when(on, move |e| e.shadow(glow_on))
        .child(label.to_string())
}

/// A segmented picker button (`.cc-window button`): the active one is filled
/// `--cyan` with `--bg` text and a 10px glow.
pub(crate) fn segment(id: String, label: &str, on: bool, cx: &App) -> Stateful<Div> {
    let p = theme::palette(cx);
    let aria = if on {
        format!("{label} (selected)")
    } else {
        label.to_string()
    };
    let (cyan, bg, dim) = (p.cyan, p.bg, p.cyan_dim);
    theme::button(tagged(id, aria), false, !on, cx)
        .when(on, move |e| {
            e.bg(cyan)
                .text_color(bg)
                .border_color(cyan)
                .shadow(vec![glow(dim, 10.)])
        })
        .child(label.to_string())
}

/// A panel's `h2`.
fn h2(title: &str) -> Div {
    theme::h2_scale(div()).child(title.to_string())
}

/// A panel under a head of the caller's own (the Live Sessions dot and title).
fn panel_with(head: impl IntoElement, cx: &App) -> Div {
    filled(div(), theme::palette(cx).surface)
        .px(px(17.6))
        .pt(px(16.))
        .pb(px(17.6))
        .flex()
        .flex_col()
        .gap_2()
        .child(head)
}

/// `.cc-panel`: `--surface`, a transparent border, `--r-md`.
pub(crate) fn panel(title: &str, cx: &App) -> Div {
    panel_with(h2(title), cx)
}

/// A KPI tile (`.cc-kpi`): the value (1.5rem / 600 `--text-h`), then the
/// `.72rem` `--cyan` label, then the `.75rem` `--muted` sub, on `--surface-raised`.
pub(crate) fn kpi_card(
    el: Stateful<Div>,
    value: String,
    label: String,
    sub: String,
    cx: &App,
) -> Stateful<Div> {
    let p = theme::palette(cx);
    filled(el, p.surface_raised)
        .px(px(14.4))
        .py(px(11.2))
        .flex()
        .flex_col()
        .child(
            div()
                .text_size(theme::tokens::TEXT_H1)
                .font_weight(theme::tokens::WEIGHT_HEADING)
                .text_color(p.text_h)
                .line_height(relative(1.1))
                .child(value),
        )
        .child(
            div()
                .mt(px(4.))
                .text_size(px(11.5))
                .text_color(p.cyan)
                .child(label),
        )
        .child(
            div()
                .mt(px(2.4))
                .text_size(theme::tokens::TEXT_XS)
                .text_color(p.muted)
                .child(sub),
        )
}

/// The 9px round `.live-dot` with its glow.
fn live_dot(color: Hsla) -> Div {
    div()
        .size(px(9.))
        .flex_none()
        .rounded_full()
        .bg(color)
        .shadow(vec![glow(color, 8.)])
}

/// An empty-state line: muted, `.8rem`, centred.
fn empty_line(text: &str, cx: &App) -> Div {
    div()
        .w_full()
        .text_center()
        .text_size(px(12.8))
        .text_color(theme::palette(cx).muted)
        .child(text.to_string())
}

fn palette(cx: &App, slot: usize) -> Hsla {
    let theme = cx.theme();
    match slot {
        0 => theme.cyan,
        1 => theme.magenta,
        2 => theme.green,
        3 => theme.yellow,
        4 => theme.red,
        5 => rgb(0x7a8cff).into(),
        6 => rgb(0x5d7f8f).into(),
        _ => rgb(0x3a4a55).into(),
    }
}

fn swatch(color: Hsla) -> Div {
    div()
        .w(px(11.))
        .h(px(11.))
        .flex_none()
        .rounded(px(2.))
        .bg(color)
}

/// Token kinds in the daily chart: (label, palette slot): input, output,
/// cache read, cache write, the web's `TOK` colours.
const TOK_KINDS: [(&str, usize); 4] = [
    ("input", 0),
    ("output", 1),
    ("cache read", 2),
    ("cache write", 3),
];

/// The screen, or `None` on any other screen (or while a session is open).
pub fn render(main: &WeakEntity<Main>, state: &Main, cx: &App) -> Option<AnyElement> {
    let scope = scope_of(&state.screen())?;
    if state.session_open() {
        return None;
    }
    let d = &state.dashboard;
    let scoped = scope.is_some();
    // State of another scope is never drawn (it starts over on the next load).
    let data = d.data.as_ref().filter(|_| d.scope == scope);
    let theme = cx.theme();
    let (muted, danger) = (theme.muted_foreground, theme.danger);

    let windows = WINDOWS.iter().map(|&(id, label)| {
        let main = main.clone();
        segment(format!("cc-window-{id}"), label, d.window == id, cx).on_click(
            move |_, window, cx| {
                main.update(cx, |m, cx| m.dashboard_window(id, window, cx))
                    .ok();
            },
        )
    });
    let refresh = {
        let main = main.clone();
        button("cc-refresh".to_string(), "Refresh", cx).on_click(move |_, window, cx| {
            main.update(cx, |m, cx| m.refresh_dashboard(window, cx))
                .ok();
        })
    };
    let tabs = TABS.iter().map(|&tab| {
        let main = main.clone();
        self::tab(
            format!("cc-tab-{}", tab.id()),
            tab.label(),
            d.tab == tab,
            cx,
        )
        .on_click(move |_, window, cx| {
            main.update(cx, |m, cx| m.dashboard_tab(tab, window, cx))
                .ok();
        })
    });

    let body: AnyElement = match data {
        None if d.error.is_none() => div().text_color(muted).child("Loading…").into_any_element(),
        None => div().into_any_element(),
        // The scoped page has no tabs: the overview without the account-wide
        // cards, then its sessions (`CCDashboardView`'s scoped mode).
        Some(l) if scoped => div()
            .flex()
            .flex_col()
            .gap_3()
            .child(overview(main, state, l, false, cx))
            .child(sessions(main, state, l, cx))
            .into_any_element(),
        Some(l) => match d.tab {
            Tab::Overview => overview(main, state, l, true, cx),
            Tab::SkillsAgents => skills_agents(main, state, l, cx),
            Tab::Projects => projects(main, state, l, cx),
            Tab::Sessions => sessions(main, state, l, cx),
        },
    };

    Some(
        tagged(
            "cc".to_string(),
            if scoped { "Dashboard" } else { "CC Dashboard" },
        )
        .role(Role::Group)
        .flex_1()
        .min_h(px(0.))
        .flex()
        .flex_col()
        .gap_3()
        .child(
            // `.cc-head`: the timeframe picker on the right (the web has one
            // `<select>`; VISUAL.md cc #3 says why these stay buttons).
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_end()
                .gap(px(6.4))
                .children(windows)
                .child(refresh),
        )
        .when(!scoped, |e| e.child(div().flex().gap_1().children(tabs)))
        .when_some(d.error.clone(), |e, error| {
            e.child(
                tagged("cc-error".to_string(), error.clone())
                    .role(Role::Label)
                    .text_color(danger)
                    .child(error),
            )
        })
        .when_some(data, |e, l| {
            let label = format!("{} {}", l.dash.window, l.dash.generated_at_unix);
            e.child(
                tagged("cc-generated".to_string(), label)
                    .role(Role::Label)
                    .text_xs()
                    .text_color(muted)
                    .child(format!(
                        "{} · updated {}",
                        l.dash.window,
                        fmt_hms(l.dash.generated_at_unix)
                    )),
            )
        })
        .child(
            // An AX group so a live check can scroll a row into the pane's
            // visible part (`reveal_in cc-body`); a dock below hides the rest.
            tagged("cc-body".to_string(), "Dashboard body")
                .role(Role::Group)
                .flex_1()
                .min_h(px(0.))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap_3()
                .child(body),
        )
        .into_any_element(),
    )
}

/// The web's one-line intro over the overview (`CCDashboardView`'s `.muted`).
const INTRO: &str = "Telemetry from Claude Code session transcripts. Costs are estimates from a static price table.";

/// The intro, the live and subscription cards (`account_wide`: the global
/// dashboard only), the KPI strip, the models donut and the daily chart: the
/// web's order (`.cc-top` before `.cc-kpis`).
fn overview(
    main: &WeakEntity<Main>,
    state: &Main,
    l: &Loaded,
    account_wide: bool,
    cx: &App,
) -> AnyElement {
    let muted = theme::palette(cx).muted;
    let cards = kpis(&l.dash.overview).into_iter().map(|k| {
        kpi_card(
            tagged(k.id.to_string(), k.raw.clone()).role(Role::Group),
            k.value,
            k.label.to_string(),
            k.sub,
            cx,
        )
        .flex_1()
        .min_w(px(160.))
    });
    div()
        .flex()
        .flex_col()
        .gap_3()
        .child(div().text_color(muted).child(INTRO))
        .when(account_wide, |e| {
            // `.cc-top`: Live 2fr, Subscription 1fr, one row height.
            e.child(
                div()
                    .flex()
                    .gap_3()
                    .child(div().w(relative(2. / 3.)).child(live_card(main, state, cx)))
                    .child(div().flex_1().child(usage_card(state, cx))),
            )
        })
        .child(div().flex().flex_wrap().gap_3().children(cards))
        .child(
            div()
                .flex()
                .gap_3()
                .items_start()
                .child(models_panel(&l.dash, cx))
                .child(div().flex_1().child(daily_panel(&l.dash, cx))),
        )
        .into_any_element()
}

fn models_panel(dash: &CcDashboard, cx: &App) -> Div {
    let slices = fold_slices(
        &dash
            .models
            .iter()
            .map(|m| (m.model.clone(), m.total_tokens))
            .collect::<Vec<_>>(),
    );
    #[derive(Clone)]
    struct Slice {
        value: i64,
        color: Hsla,
    }
    let items: Vec<Slice> = slices
        .iter()
        .map(|s| Slice {
            value: s.value,
            color: palette(cx, s.slot),
        })
        .collect();
    let legend = slices.iter().map(|s| {
        div()
            .flex()
            .items_center()
            .gap_2()
            .text_size(px(12.8))
            .child(swatch(palette(cx, s.slot)))
            .child(div().flex_1().truncate().child(s.label.clone()))
            .child(fmt_tok(s.value))
    });
    let donut = |items: Vec<Slice>| {
        div().w(px(140.)).h(px(140.)).flex_none().child(
            PieChart::new(items)
                .id("cc-models-pie")
                .value(|s: &Slice| s.value as f32)
                .color(|s: &Slice| s.color)
                .inner_radius_ratio(0.6)
                .outer_radius(62.)
                .appear(false)
                .interactive(false),
        )
    };
    let empty = !items.iter().any(|s| s.value > 0);
    // No usage: the web draws an empty ring, not a bare sentence.
    let ring = vec![Slice {
        value: 1,
        color: theme::palette(cx).hairline,
    }];
    let chart = donut(if empty { ring } else { items });
    panel("Models", cx).w(px(380.)).flex_none().child(
        div()
            .flex()
            .gap_3()
            .items_center()
            .child(chart)
            .child(if empty {
                empty_line("No usage.", cx).flex_1().into_any_element()
            } else {
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .flex()
                    .flex_col()
                    .children(legend)
                    .into_any_element()
            }),
    )
}

/// Half the chart's height: cache stacks up, input/output down.
const HALF: f32 = 60.;

/// Whether no day in the daily chart has any tokens (the chart is then an
/// empty-state line, not a tall empty box).
pub fn daily_is_empty(daily: &[naru::core::CcDayPoint]) -> bool {
    daily_scales(daily) == (0, 0)
}

fn daily_panel(dash: &CcDashboard, cx: &App) -> Div {
    let muted = cx.theme().muted_foreground;
    let (up_max, down_max) = daily_scales(&dash.daily);
    let legend = TOK_KINDS.iter().map(|&(label, slot)| {
        div()
            .flex()
            .items_center()
            .gap_1()
            .child(swatch(palette(cx, slot)))
            .child(label)
    });
    let legend = div().flex().gap_3().text_size(px(12.8)).children(legend);
    if daily_is_empty(&dash.daily) {
        return panel("Daily token usage", cx)
            .child(legend)
            .child(empty_line("No usage.", cx));
    }
    let columns = dash.daily.iter().map(|day| {
        let t = &day.tokens;
        let up = bar_heights(&[t.cache_read, t.cache_creation], up_max, HALF);
        let down = bar_heights(&[t.input, t.output], down_max, HALF);
        let seg = |h: f32, slot: usize| div().w_full().h(px(h)).flex_none().bg(palette(cx, slot));
        div()
            .flex_1()
            .min_w(px(1.))
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(HALF))
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .justify_end()
                    .child(seg(up[1], 3))
                    .child(seg(up[0], 2)),
            )
            .child(
                div()
                    .h(px(HALF))
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .child(seg(down[0], 0))
                    .child(seg(down[1], 1)),
            )
    });
    panel("Daily token usage", cx)
        .child(legend)
        .child(div().text_xs().text_color(muted).child(format!(
            "cache up to {} · in/out up to {}",
            fmt_tok(up_max),
            fmt_tok(down_max)
        )))
        .child(div().flex().gap(px(1.)).h(px(HALF * 2.)).children(columns))
        .child(
            div()
                .flex()
                .justify_between()
                .text_xs()
                .text_color(muted)
                .child(
                    dash.daily
                        .first()
                        .map(|d| d.date.clone())
                        .unwrap_or_default(),
                )
                .child(
                    dash.daily
                        .last()
                        .map(|d| d.date.clone())
                        .unwrap_or_default(),
                ),
        )
}

fn sparkbars(values: &[i64], color: Hsla) -> Div {
    let max = values.iter().copied().max().unwrap_or(0).max(1);
    let heights = bar_heights(values, max, 34.);
    div().h(px(34.)).flex().items_end().gap(px(1.)).children(
        heights
            .into_iter()
            .map(move |h| div().flex_1().h(px(h)).bg(color)),
    )
}

/// A live card's stat: the number as the web's `em` (`--text`, 600), then its
/// unit.
fn stat(n: String, unit: &str, cx: &App) -> Div {
    let p = theme::palette(cx);
    div()
        .flex()
        .gap(px(3.))
        .child(
            div()
                .text_color(p.text)
                .font_weight(theme::tokens::WEIGHT_HEADING)
                .child(n),
        )
        .child(unit.to_string())
}

fn live_card(main: &WeakEntity<Main>, state: &Main, cx: &App) -> Div {
    let p = theme::palette(cx).clone();
    let muted = p.muted;
    let mins = state.dashboard.live_minutes;
    let toggles = [(15, "15m"), (60, "1h")].into_iter().map(|(m, label)| {
        let main = main.clone();
        segment(format!("cc-live-{m}"), label, m == mins, cx).on_click(move |_, window, cx| {
            main.update(cx, |s, cx| s.dashboard_live_minutes(m, window, cx))
                .ok();
        })
    });
    let strong = |v: String, unit: &str| {
        div()
            .flex()
            .gap(px(4.))
            .child(div().text_color(p.text_h).child(v))
            .child(unit.to_string())
    };
    // `.cc-live-head h2`: a green dot before the title.
    let head = div()
        .flex()
        .items_center()
        .gap_2()
        .child(live_dot(p.green))
        .child(h2("Live Sessions"));
    let mut card = panel_with(head, cx).h_full().child(
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(14.4))
            .text_size(px(12.8))
            .text_color(muted)
            .children(toggles)
            .when_some(state.dashboard.live.as_ref(), |d, l| {
                d.child(strong(fmt_int(l.active_count), "active"))
                    .child(strong(fmt_int(l.live_count), "live"))
                    .child(
                        div()
                            .text_color(p.text_h)
                            .child(format!("{}/min", fmt_tok(l.tokens_per_min.round() as i64))),
                    )
                    .child(div().text_color(p.text_h).child(fmt_usd(l.est_cost_usd)))
            }),
    );
    card = card.child(div().text_xs().text_color(muted).child(format!(
        "Sessions active in the last {}. Refreshes every 5s; the bars are tokens per minute.",
        if mins < 60 {
            format!("{mins} minutes")
        } else {
            format!("{} hour", mins / 60)
        }
    )));
    match &state.dashboard.live {
        None => card.child(div().text_color(muted).child("Loading…")),
        Some(l) if l.sessions.is_empty() => {
            card.child(empty_line("No sessions active in this window.", cx))
        }
        // `.cc-live-grid`: auto-fill, 280px minimum.
        Some(l) => card.child(
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .children(l.sessions.iter().map(|s| {
                    let active = s.status == "active";
                    let tint = if active { p.green } else { p.amber };
                    let project = s.project.clone().unwrap_or_else(|| "—".into());
                    let subs = s.subagents.iter().map(|sa| {
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.4))
                            .pl(px(6.4))
                            .text_size(px(11.2))
                            .text_color(muted)
                            .child(live_dot(p.green))
                            .child(
                                div()
                                    .flex_none()
                                    .text_color(p.text)
                                    .font_weight(theme::tokens::WEIGHT_HEADING)
                                    .child(sa.agent.clone().unwrap_or_else(|| "subagent".into())),
                            )
                            .when_some(sa.skill.clone(), |d, skill| {
                                d.child(
                                    div()
                                        .flex_none()
                                        .text_color(p.cyan)
                                        .child(format!("/{skill}")),
                                )
                            })
                            .child(div().flex_1().min_w(px(0.)).truncate().child(
                                if sa.models.is_empty() {
                                    String::new()
                                } else {
                                    models_label(&sa.models)
                                },
                            ))
                            .child(format!("{} tok", fmt_tok(sa.total_tokens)))
                            .child(fmt_ago(sa.idle_seconds))
                    });
                    let has_subs = !s.subagents.is_empty();
                    // `.cc-live-card`: `--surface-raised`, no outline but a 2px left
                    // border (`--green` active, `--amber` idle).
                    tagged(format!("cc-live-session-{}", s.session_id), project.clone())
                        .role(Role::Group)
                        .flex_1()
                        .min_w(px(280.))
                        .bg(p.surface_raised)
                        .border_l_2()
                        .border_color(tint)
                        .rounded(theme::tokens::RADIUS_MD)
                        .px(px(12.))
                        .pt(px(9.6))
                        .pb(px(8.8))
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.4))
                                .mb(px(7.2))
                                .text_size(px(12.5))
                                .child(live_dot(tint))
                                .child(
                                    div()
                                        .flex_none()
                                        .max_w(px(144.))
                                        .truncate()
                                        .font_weight(theme::tokens::WEIGHT_STRONG)
                                        .text_color(p.text_h)
                                        .child(project),
                                )
                                .when_some(s.git_branch.clone(), |d, b| {
                                    d.child(
                                        div()
                                            .min_w(px(0.))
                                            .truncate()
                                            .text_size(px(11.5))
                                            .text_color(p.cyan)
                                            .child(b),
                                    )
                                })
                                .when(s.used_subagent, |d| {
                                    d.child(
                                        div()
                                            .flex_none()
                                            .px(px(4.8))
                                            .rounded(theme::tokens::RADIUS_SM)
                                            .bg(p.surface_raised)
                                            .text_size(px(9.9))
                                            .text_color(p.magenta)
                                            .child("subagent"),
                                    )
                                })
                                .child(
                                    div()
                                        .flex_none()
                                        .max_w(px(112.))
                                        .truncate()
                                        .text_size(px(11.5))
                                        .text_color(muted)
                                        .child(models_label(&s.models)),
                                )
                                .child(
                                    div()
                                        .ml_auto()
                                        .flex_none()
                                        .text_size(px(11.5))
                                        .text_color(muted)
                                        .child(fmt_ago(s.idle_seconds)),
                                ),
                        )
                        .child(sparkbars(&s.spark, tint))
                        .child(
                            div()
                                .flex()
                                .gap(px(14.4))
                                .mt(px(6.4))
                                .text_size(px(11.8))
                                .text_color(muted)
                                .child(stat(fmt_int(s.messages), "msgs", cx))
                                .child(stat(fmt_tok(s.total_tokens), "tok", cx))
                                .child(
                                    div()
                                        .text_color(p.text)
                                        .font_weight(theme::tokens::WEIGHT_HEADING)
                                        .child(fmt_usd(s.est_cost_usd)),
                                ),
                        )
                        .when(has_subs, |d| {
                            d.child(
                                div()
                                    .mt(px(8.))
                                    .pt(px(6.4))
                                    .border_t_1()
                                    .border_dashed()
                                    .border_color(p.border)
                                    .flex()
                                    .flex_col()
                                    .gap(px(3.2))
                                    .children(subs),
                            )
                        })
                })),
        ),
    }
}

/// `key` names the percentage `cc-usage-<key>`, its label the shown text.
fn usage_bar(key: &str, label: &str, w: &CcUsageWindow, now: i64, cx: &App) -> Div {
    let theme = cx.theme();
    let pct = usage_pct(w);
    let fill = match usage_severity(pct) {
        Severity::Ok => theme.success,
        Severity::Warn => theme.warning,
        Severity::Crit => theme.danger,
    };
    let reset = w
        .resets_at
        .as_deref()
        .and_then(parse_iso_unix)
        .map(|r| fmt_reset(r, now));
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .flex()
                .justify_between()
                .child(label.to_string())
                .child({
                    let shown = format!("{}%", to_fixed(pct, 0));
                    tagged(format!("cc-usage-{key}"), shown.clone())
                        .role(Role::Label)
                        .child(shown)
                }),
        )
        .child(
            div()
                .h(px(6.))
                .w_full()
                .rounded(px(3.))
                .bg(theme.border)
                .child(
                    div()
                        .h_full()
                        .w(relative(pct as f32 / 100.0))
                        .rounded(px(3.))
                        .bg(fill),
                ),
        )
        .when_some(reset, |d, r| {
            d.child(div().text_xs().text_color(theme.muted_foreground).child(r))
        })
}

fn usage_card(state: &Main, cx: &App) -> Div {
    let muted = cx.theme().muted_foreground;
    let mut card = panel("Subscription Limits", cx);
    match &state.dashboard.usage {
        None => card.child(div().text_color(muted).child("Loading…")),
        Some(Err(e)) => {
            card = card.child(
                tagged("cc-usage-error".to_string(), e.clone())
                    .role(Role::Label)
                    .text_color(muted)
                    .w_full()
                    .min_w_0()
                    .child(format!("Usage unavailable — {e}")),
            );
            card
        }
        Some(Ok(u)) => {
            let now = now_unix();
            let rows = [
                ("5h", "5-hour session", &u.five_hour),
                ("7d", "Weekly · all models", &u.seven_day),
                ("7d-opus", "Weekly · Opus", &u.seven_day_opus),
                ("7d-sonnet", "Weekly · Sonnet", &u.seven_day_sonnet),
            ];
            card.when_some(u.plan_tier.clone(), |d, t| {
                d.child(div().text_xs().child(t))
            })
            .children(rows.into_iter().filter_map(|(key, label, w)| {
                w.as_ref().map(|w| usage_bar(key, label, w, now, cx))
            }))
            .when_some(u.extra_usage.as_ref().filter(|x| x.is_enabled), |d, x| {
                d.child(div().text_xs().text_color(muted).child(format!(
                    "Extra-usage credits on · {} used",
                    fmt_usd(x.used_credits)
                )))
            })
            .child(
                div()
                    .text_xs()
                    .text_color(muted)
                    .child("live from Anthropic · % of plan limit"),
            )
        }
    }
}

/// A table: sortable header, rows ordered by the table's sort, and (when
/// `meta` is given) a tagged, clickable row. `meta` returns the row's
/// `(element id, aria label, click argument)`; `click` receives the argument.
/// What a table row says about itself: `(element id, aria label, click argument)`.
type RowMeta<'a, T> = &'a dyn Fn(&T) -> (String, String, String);
/// What clicking a row does with its argument.
type RowClick = fn(&mut Main, String, &Window, &mut Context<Main>);

#[allow(clippy::too_many_arguments)]
fn table<T>(
    main: &WeakEntity<Main>,
    state: &Main,
    name: &'static str,
    rows: &[T],
    cols: &[Col<T>],
    initial: Sort,
    empty: &str,
    meta: Option<RowMeta<'_, T>>,
    click: Option<RowClick>,
    cx: &App,
) -> AnyElement {
    let p = theme::palette(cx);
    let (cyan, text_h, border, hot) = (p.cyan, p.text_h, p.hairline, p.grid_line);
    if rows.is_empty() {
        return empty_line(empty, cx).into_any_element();
    }
    let sort = state.dashboard.sorts.get(name).copied().unwrap_or(initial);
    fn sized<E: Styled>(el: E, numeric: bool, width: Option<f32>) -> E {
        let el = match width {
            Some(w) => el.w(px(w)).flex_none(),
            None => el.flex_1().min_w(px(100.)),
        };
        let el = el.px(px(9.6)).truncate();
        if numeric { el.text_right() } else { el }
    }
    let header = cols.iter().map(|c| {
        let arrow = if sort.key == c.key {
            if sort.desc { " ▼" } else { " ▲" }
        } else {
            ""
        };
        let label = format!("{}{arrow}", c.label);
        if c.sort.is_some() {
            let (main, key) = (main.clone(), c.key);
            sized(
                tagged(format!("cc-sort-{name}-{key}"), label.clone()),
                c.numeric,
                c.width,
            )
            .cursor_pointer()
            .hover(move |s| s.text_color(text_h))
            .on_click(move |_, _, cx| {
                main.update(cx, |m, cx| m.dashboard_sort(name, initial, key, cx))
                    .ok();
            })
            .child(label)
            .into_any_element()
        } else {
            sized(div(), c.numeric, c.width)
                .child(label)
                .into_any_element()
        }
    });
    let body = sorted(rows, cols, sort).into_iter().map(|r| {
        let cells = cols
            .iter()
            .map(|c| sized(div(), c.numeric, c.width).child((c.render)(r)));
        let row = div()
            .flex()
            .py(px(5.6))
            .border_b_1()
            .border_color(border)
            .hover(move |s| s.bg(hot));
        match meta {
            Some(meta) => {
                let (id, label, arg) = meta(r);
                let main = main.clone();
                let mut row = tagged(id, label)
                    .role(Role::Row)
                    .flex()
                    .py(px(5.6))
                    .border_b_1()
                    .border_color(border)
                    .hover(move |s| s.bg(hot));
                if let Some(f) = click {
                    row = row.cursor_pointer().on_click(move |_, window, cx| {
                        let arg = arg.clone();
                        main.update(cx, |m, cx| f(m, arg, window, cx)).ok();
                    });
                }
                row.children(cells).into_any_element()
            }
            None => row.children(cells).into_any_element(),
        }
    });
    div()
        .flex()
        .flex_col()
        .text_size(px(13.1))
        .child(
            div()
                .flex()
                .py(px(5.6))
                .border_b_1()
                .border_color(border)
                .text_size(px(11.2))
                .text_color(cyan)
                .children(header),
        )
        .children(body)
        .into_any_element()
}

const DESC: bool = true;

fn skill_cols() -> Vec<Col<naru::core::CcSkillStat>> {
    type S = naru::core::CcSkillStat;
    vec![
        Col::<S> {
            key: "skill",
            label: "Skill",
            numeric: false,
            width: None,
            render: |s| s.skill.clone(),
            sort: Some(|s| text(&s.skill)),
        },
        Col::<S> {
            key: "sessions",
            label: "Sessions",
            numeric: true,
            width: Some(80.),
            render: |s| fmt_int(s.sessions),
            sort: Some(|s| num(s.sessions as f64)),
        },
        Col::<S> {
            key: "messages",
            label: "Msgs",
            numeric: true,
            width: Some(70.),
            render: |s| fmt_int(s.messages),
            sort: Some(|s| num(s.messages as f64)),
        },
        Col::<S> {
            key: "tokens",
            label: "Tokens",
            numeric: true,
            width: Some(80.),
            render: |s| fmt_tok(s.total_tokens),
            sort: Some(|s| num(s.total_tokens as f64)),
        },
        Col::<S> {
            key: "avg",
            label: "Avg/msg",
            numeric: true,
            width: Some(80.),
            render: |s| fmt_tok(js_round(s.total_tokens as f64 / s.messages.max(1) as f64)),
            sort: Some(|s| num(s.total_tokens as f64 / s.messages.max(1) as f64)),
        },
        Col::<S> {
            key: "cost",
            label: "Est. cost",
            numeric: true,
            width: Some(80.),
            render: |s| fmt_usd(s.est_cost_usd),
            sort: Some(|s| num(s.est_cost_usd)),
        },
    ]
}

fn agent_cols() -> Vec<Col<naru::core::CcAgentStat>> {
    type A = naru::core::CcAgentStat;
    vec![
        Col::<A> {
            key: "agent",
            label: "Agent",
            numeric: false,
            width: None,
            render: |a| a.agent.clone(),
            sort: Some(|a| text(&a.agent)),
        },
        Col::<A> {
            key: "sessions",
            label: "Sessions",
            numeric: true,
            width: Some(80.),
            render: |a| fmt_int(a.sessions),
            sort: Some(|a| num(a.sessions as f64)),
        },
        Col::<A> {
            key: "messages",
            label: "Msgs",
            numeric: true,
            width: Some(70.),
            render: |a| fmt_int(a.messages),
            sort: Some(|a| num(a.messages as f64)),
        },
        Col::<A> {
            key: "tokens",
            label: "Tokens",
            numeric: true,
            width: Some(80.),
            render: |a| fmt_tok(a.total_tokens),
            sort: Some(|a| num(a.total_tokens as f64)),
        },
        Col::<A> {
            key: "cost",
            label: "Est. cost",
            numeric: true,
            width: Some(80.),
            render: |a| fmt_usd(a.est_cost_usd),
            sort: Some(|a| num(a.est_cost_usd)),
        },
    ]
}

fn score_cols() -> Vec<Col<CcScorecardRow>> {
    vec![
        Col::<CcScorecardRow> {
            key: "agent",
            label: "Agent",
            numeric: false,
            width: None,
            render: |r| r.agent.clone(),
            sort: Some(|r| text(&r.agent)),
        },
        Col::<CcScorecardRow> {
            key: "model",
            label: "Model",
            numeric: false,
            width: Some(120.),
            render: |r| model_label(&r.model),
            sort: Some(|r| text(&r.model)),
        },
        Col::<CcScorecardRow> {
            key: "runs",
            label: "n",
            numeric: true,
            width: Some(50.),
            render: |r| fmt_int(r.runs),
            sort: Some(|r| num(r.runs as f64)),
        },
        Col::<CcScorecardRow> {
            key: "cost",
            label: "$/run",
            numeric: true,
            width: Some(70.),
            render: |r| fmt_run_cost(r.cost_per_run),
            sort: Some(|r| num(r.cost_per_run)),
        },
        Col::<CcScorecardRow> {
            key: "turns",
            label: "Turns/run",
            numeric: true,
            width: Some(80.),
            render: |r| fmt_turns(r.turns_per_run),
            sort: Some(|r| num(r.turns_per_run)),
        },
        Col::<CcScorecardRow> {
            key: "wall",
            label: "Wall/run (median)",
            numeric: true,
            width: Some(130.),
            render: |r| fmt_wall(r.wall_secs_median),
            sort: Some(|r| num(r.wall_secs_median)),
        },
        Col::<CcScorecardRow> {
            key: "total",
            label: "Total $",
            numeric: true,
            width: Some(80.),
            render: |r| fmt_usd(r.total_cost),
            sort: Some(|r| num(r.total_cost)),
        },
        Col::<CcScorecardRow> {
            key: "outcome",
            label: "Task outcome",
            numeric: false,
            width: Some(190.),
            render: fmt_outcome,
            sort: Some(|r| num(outcome_rate(r))),
        },
    ]
}

fn project_cols() -> Vec<Col<naru::core::CcProjectStat>> {
    type P = naru::core::CcProjectStat;
    vec![
        Col::<P> {
            key: "project",
            label: "Project",
            numeric: false,
            width: None,
            render: |p| p.project.clone(),
            sort: Some(|p| text(&p.project)),
        },
        Col::<P> {
            key: "sessions",
            label: "Sessions",
            numeric: true,
            width: Some(80.),
            render: |p| fmt_int(p.sessions),
            sort: Some(|p| num(p.sessions as f64)),
        },
        Col::<P> {
            key: "messages",
            label: "Msgs",
            numeric: true,
            width: Some(70.),
            render: |p| fmt_int(p.messages),
            sort: Some(|p| num(p.messages as f64)),
        },
        Col::<P> {
            key: "tokens",
            label: "Tokens",
            numeric: true,
            width: Some(80.),
            render: |p| fmt_tok(p.total_tokens),
            sort: Some(|p| num(p.total_tokens as f64)),
        },
        Col::<P> {
            key: "cost",
            label: "Est. cost",
            numeric: true,
            width: Some(80.),
            render: |p| fmt_usd(p.est_cost_usd),
            sort: Some(|p| num(p.est_cost_usd)),
        },
    ]
}

fn session_cols() -> Vec<Col<naru::core::CcSessionRow>> {
    type R = naru::core::CcSessionRow;
    vec![
        Col::<R> {
            key: "start",
            label: "Started",
            numeric: false,
            width: Some(150.),
            render: |s| fmt_start(&s.start),
            sort: Some(|s| text(&s.start)),
        },
        Col::<R> {
            key: "project",
            label: "Project",
            numeric: false,
            width: None,
            // A headless `claude -p` call has no project; its ledger source
            // rides in git_branch as `headless:<source>`.
            render: |s| {
                if s.entrypoint.as_deref() == Some("headless") {
                    let source = s.git_branch.as_deref().unwrap_or("");
                    format!("[headless] {}", source.trim_start_matches("headless:"))
                } else {
                    s.project.clone().unwrap_or_else(|| "—".into())
                }
            },
            sort: Some(|s| text(s.project.as_deref().unwrap_or(""))),
        },
        Col::<R> {
            key: "agent",
            label: "Agent",
            numeric: false,
            width: Some(110.),
            render: |s| s.main_agent.clone().unwrap_or_else(|| "—".into()),
            sort: Some(|s| text(s.main_agent.as_deref().unwrap_or(""))),
        },
        Col::<R> {
            key: "models",
            label: "Model(s)",
            numeric: false,
            width: Some(130.),
            render: |s| models_label(&s.models),
            sort: None,
        },
        Col::<R> {
            key: "dur",
            label: "Duration",
            numeric: true,
            width: Some(70.),
            render: |s| fmt_min(s.duration_minutes),
            sort: Some(|s| num(s.duration_minutes)),
        },
        Col::<R> {
            key: "msgs",
            label: "Msgs",
            numeric: true,
            width: Some(60.),
            render: |s| fmt_int(s.messages),
            sort: Some(|s| num(s.messages as f64)),
        },
        Col::<R> {
            key: "tokens",
            label: "Tokens",
            numeric: true,
            width: Some(80.),
            render: |s| fmt_tok(s.total_tokens),
            sort: Some(|s| num(s.total_tokens as f64)),
        },
        Col::<R> {
            key: "cost",
            label: "Est. cost",
            numeric: true,
            width: Some(80.),
            render: |s| fmt_usd(s.est_cost_usd),
            sort: Some(|s| num(s.est_cost_usd)),
        },
        Col::<R> {
            key: "boards",
            label: "Boards",
            numeric: false,
            width: Some(80.),
            render: |s| board_badge(s.live_board_count).unwrap_or_else(|| "—".into()),
            sort: Some(|s| num(s.live_board_count.unwrap_or(0) as f64)),
        },
    ]
}

fn skills_agents(main: &WeakEntity<Main>, state: &Main, l: &Loaded, cx: &App) -> AnyElement {
    let muted = cx.theme().muted_foreground;
    let by_tokens = Sort {
        key: "tokens",
        desc: DESC,
    };
    let skills = table(
        main,
        state,
        "skills",
        &l.dash.skills,
        &skill_cols(),
        by_tokens,
        "No skill-attributed usage in this window.",
        Some(&|s: &naru::core::CcSkillStat| {
            (
                format!("cc-skill-{}", s.skill),
                s.skill.clone(),
                s.skill.clone(),
            )
        }),
        None,
        cx,
    );
    let agents = table(
        main,
        state,
        "agents",
        &l.dash.agents,
        &agent_cols(),
        by_tokens,
        "No agent-attributed usage in this window.",
        Some(&|a: &naru::core::CcAgentStat| {
            (
                format!("cc-agent-{}", a.agent),
                a.agent.clone(),
                a.agent.clone(),
            )
        }),
        None,
        cx,
    );
    let score_table = table(
        main,
        state,
        "scorecard",
        &l.score,
        &score_cols(),
        Sort {
            key: "agent",
            desc: false,
        },
        "No agent runs in this range.",
        Some(&|r: &CcScorecardRow| {
            (
                format!("cc-score-{}-{}", r.agent, r.model),
                format!("{} {}", r.agent, r.model),
                String::new(),
            )
        }),
        None,
        cx,
    );
    let score = match &l.score_error {
        Some(e) => tagged("cc-scorecard-error".to_string(), e.clone())
            .role(Role::Label)
            .text_color(cx.theme().danger)
            .child(format!("Scorecard unavailable — {e}"))
            .into_any_element(),
        None => score_table,
    };
    let changes = sorted_changes(&l.changes);
    div()
        .flex()
        .flex_col()
        .gap_3()
        .child(
            div()
                .flex()
                .gap_3()
                .items_start()
                .child(
                    panel("Skills", cx)
                        .flex_1()
                        .min_w(px(0.))
                        .child(
                            div()
                                .text_xs()
                                .text_color(muted)
                                .child("Where token spend goes by skill. Click a column to sort."),
                        )
                        .child(skills),
                )
                .child(
                    panel("Agents", cx)
                        .flex_1()
                        .min_w(px(0.))
                        .child(
                            div()
                                .text_xs()
                                .text_color(muted)
                                .child("Usage by subagent (attributionAgent)."),
                        )
                        .child(agents),
                ),
        )
        .child(
            panel("Scorecard", cx)
                .child(div().text_xs().text_color(muted).child(
                    "Subagent runs by agent and model. Judge a row by its n before its mean. \
                     Task outcome counts only runs whose session was started on a task; \
                     requeued counts moves back to queued/backlog since the run started. \
                     Model changes are not date-filtered.",
                ))
                .child(bound_inputs(state, cx))
                .child(score)
                .when(!changes.is_empty(), |d| {
                    d.child(
                        div()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child("Model changes"),
                    )
                    .children(changes.into_iter().map(|c| {
                        div().child(format!(
                            "{} {} {}",
                            c.at.chars().take(10).collect::<String>(),
                            c.agent,
                            fmt_model_change(c)
                        ))
                    }))
                }),
        )
        .into_any_element()
}

/// The scorecard's `since` / `until (exclusive)` inputs (web: two date
/// inputs under the hint).
fn bound_inputs(state: &Main, cx: &App) -> Div {
    let d = &state.dashboard;
    let p = theme::palette(cx);
    let field = |label: &'static str, id: &'static str, input: &Option<Entity<InputState>>| {
        div()
            .flex()
            .items_center()
            .gap_2()
            .text_xs()
            .child(label)
            .children(input.as_ref().map(|i| {
                div().w(px(140.)).debug_selector(|| id.to_string()).child(
                    Input::new(i)
                        .accessibility_id(id)
                        .aria_label(label)
                        .bg(p.surface_field)
                        .text_size(tokens::TEXT_CONTROL),
                )
            }))
    };
    div()
        .flex()
        .gap_4()
        .child(field("since", "cc-score-since", &d.since_input))
        .child(field("until (exclusive)", "cc-score-until", &d.until_input))
}

fn projects(main: &WeakEntity<Main>, state: &Main, l: &Loaded, cx: &App) -> AnyElement {
    panel("Projects", cx)
        .child(table(
            main,
            state,
            "projects",
            &l.dash.projects,
            &project_cols(),
            Sort {
                key: "tokens",
                desc: DESC,
            },
            "No project activity in this window.",
            Some(&|p: &naru::core::CcProjectStat| {
                (
                    format!("cc-project-{}", p.path),
                    p.project.clone(),
                    p.path.clone(),
                )
            }),
            None,
            cx,
        ))
        .into_any_element()
}

/// The hint over the sessions table: "Showing N of M (most recent)." when the
/// display cap cut rows, else "N sessions.".
pub fn sessions_count(shown: usize, total: i64) -> String {
    if (shown as i64) < total {
        format!("Showing {shown} of {} (most recent).", fmt_int(total))
    } else {
        format!("{shown} sessions.")
    }
}

fn sessions(main: &WeakEntity<Main>, state: &Main, l: &Loaded, cx: &App) -> AnyElement {
    let muted = cx.theme().muted_foreground;
    let count = sessions_count(l.dash.sessions.len(), l.dash.overview.sessions);
    panel("Sessions", cx)
        .child(
            tagged("cc-sessions-count".to_string(), count.clone())
                .role(Role::Label)
                .text_xs()
                .text_color(muted)
                .child(count),
        )
        .child(table(
            main,
            state,
            "sessions",
            &l.dash.sessions,
            &session_cols(),
            Sort {
                key: "start",
                desc: DESC,
            },
            "No sessions in this window.",
            Some(&|s: &naru::core::CcSessionRow| {
                let who = match &s.project {
                    Some(p) => format!("{} {p}", s.start),
                    None => s.start.clone(),
                };
                (
                    format!("cc-session-{}", s.session_id),
                    who,
                    s.session_id.clone(),
                )
            }),
            Some(Main::open_cc_session),
            cx,
        ))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn to_fixed_breaks_ties_up_like_js_not_to_even() {
        assert_eq!(to_fixed(1.25, 1), "1.3");
        assert_eq!(to_fixed(0.125, 2), "0.13");
        assert_eq!(to_fixed(2.5, 0), "3");
        assert_eq!(to_fixed(1.24, 1), "1.2");
        assert_eq!(to_fixed(0.0, 2), "0.00");
        assert_eq!(to_fixed(-1.25, 1), "-1.3");
    }

    #[test]
    fn token_money_and_percent_formatters_match_the_web() {
        assert_eq!(fmt_tok(999), "999");
        assert_eq!(fmt_tok(1250), "1.3k");
        assert_eq!(fmt_tok(1_500_000), "1.50M");
        assert_eq!(fmt_tok(2_340_000_000), "2.34B");
        assert_eq!(fmt_usd(12.345), "$12.35");
        assert_eq!(fmt_usd(1234.5), "$1.23k");
        assert_eq!(fmt_pct(0.9123), "91.2%");
        assert_eq!(fmt_int(1234567), "1,234,567");
        assert_eq!(fmt_int(-1000), "-1,000");
        assert_eq!(fmt_int(12), "12");
    }

    #[test]
    fn minutes_and_ago_read_coarsely() {
        assert_eq!(fmt_min(59.4), "59m");
        assert_eq!(fmt_min(0.5), "1m");
        assert_eq!(fmt_min(90.0), "1.5h");
        assert_eq!(fmt_ago(5), "5s ago");
        assert_eq!(fmt_ago(125), "2m ago");
        assert_eq!(fmt_ago(7300), "2h ago");
    }

    #[test]
    fn short_model_drops_prefix_and_date() {
        assert_eq!(
            short_model("claude-opus-5[1m]").as_deref(),
            Some("opus-5[1m]")
        );
        assert_eq!(
            short_model("claude-haiku-4-5-20251001").as_deref(),
            Some("haiku-4-5")
        );
        assert_eq!(short_model("m").as_deref(), Some("m"));
        assert_eq!(short_model(""), None);
        assert_eq!(models_label(&["claude-a-1".into(), "b".into()]), "a-1, b");
    }

    #[test]
    fn scorecard_formatters() {
        assert_eq!(fmt_wall(45.0), "45s");
        assert_eq!(fmt_wall(185.0), "3m 05s");
        assert_eq!(fmt_wall(3720.0), "1h 02m");
        assert_eq!(fmt_run_cost(0.0), "$0.00");
        assert_eq!(fmt_run_cost(0.004), "<$0.01");
        assert_eq!(fmt_run_cost(1.5), "$1.50");
        assert_eq!(fmt_turns(4.0), "4");
        assert_eq!(fmt_turns(4.25), "4.3");
        let c = CcModelChange {
            agent: "a".into(),
            at: "2026-01-02 00:00:00".into(),
            from_model: None,
            to_model: Some("claude-opus-5".into()),
            from_effort: None,
            to_effort: None,
        };
        assert_eq!(fmt_model_change(&c), "set to opus-5");
        let c2 = CcModelChange {
            from_model: Some("claude-opus-5".into()),
            to_model: Some("claude-sonnet-5".into()),
            to_effort: Some("high".into()),
            at: "2026-02-01 00:00:00".into(),
            ..c.clone()
        };
        assert_eq!(fmt_model_change(&c2), "opus-5 → sonnet-5 (high)");
        let all = [c.clone(), c2.clone()];
        let order = sorted_changes(&all);
        assert_eq!(order[0].at, c2.at);
    }

    #[test]
    fn boards_badge_and_start() {
        assert_eq!(board_badge(None), None);
        assert_eq!(board_badge(Some(0)), None);
        assert_eq!(board_badge(Some(1)).as_deref(), Some("1 board"));
        assert_eq!(board_badge(Some(3)).as_deref(), Some("3 boards"));
        assert_eq!(fmt_start("2026-06-15T01:02:03.000Z"), "2026-06-15 01:02");
    }

    #[test]
    fn iso_parse_reset_and_clock() {
        assert_eq!(parse_iso_unix("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(
            parse_iso_unix("2000-01-01T00:00:00.000Z"),
            Some(946_684_800)
        );
        assert_eq!(
            parse_iso_unix("2000-01-01T01:00:00+01:00"),
            Some(946_684_800)
        );
        assert_eq!(parse_iso_unix("nonsense"), None);
        assert_eq!(fmt_reset(100, 200), "resetting…");
        assert_eq!(fmt_reset(1000 + 600, 1000), "resets in 10m");
        assert_eq!(fmt_reset(1000 + 3600 * 2 + 60 * 5, 1000), "resets in 2h 5m");
        assert_eq!(
            fmt_reset(1000 + 86400 * 2 + 3600 * 4, 1000),
            "resets in 2d 4h"
        );
        assert_eq!(fmt_hms(3 * 3600 + 4 * 60 + 5), "03:04:05 UTC");
    }

    #[test]
    fn usage_meter_clamps_and_bands() {
        let w = |u: f64| CcUsageWindow {
            utilization: u,
            resets_at: None,
        };
        assert_eq!(usage_pct(&w(140.0)), 100.0);
        assert_eq!(usage_pct(&w(-3.0)), 0.0);
        assert_eq!(usage_pct(&w(f64::NAN)), 0.0);
        assert_eq!(usage_severity(69.9), Severity::Ok);
        assert_eq!(usage_severity(70.0), Severity::Warn);
        assert_eq!(usage_severity(90.0), Severity::Crit);
    }

    #[test]
    fn donut_folds_past_six_into_other() {
        let m = |n: usize| -> Vec<(String, i64)> {
            (0..n).map(|i| (format!("m{i}"), 10 - i as i64)).collect()
        };
        assert_eq!(fold_slices(&m(3)).len(), 3);
        let six = fold_slices(&m(6));
        assert_eq!(six.len(), 6);
        assert!(six.iter().all(|s| s.slot < OTHER_SLOT));
        let nine = fold_slices(&m(9));
        assert_eq!(nine.len(), 7);
        let other = nine.last().unwrap();
        assert_eq!((other.label.as_str(), other.slot), ("other", OTHER_SLOT));
        assert_eq!(other.value, 4 + 3 + 2);
        // Zero tokens past the sixth leave no `other`.
        let mut zeros = m(6);
        zeros.push(("z".into(), 0));
        assert_eq!(fold_slices(&zeros).len(), 6);
    }

    #[test]
    fn bars_scale_independently_and_floor_to_a_pixel() {
        assert_eq!(bar_heights(&[50, 100], 100, 60.0), vec![30.0, 60.0]);
        assert_eq!(bar_heights(&[0, 1], 1_000_000, 60.0), vec![0.0, 1.0]);
        assert_eq!(bar_heights(&[5], 0, 60.0), vec![0.0]);
        let day = |cr: i64, cc: i64, i: i64, o: i64| naru::core::CcDayPoint {
            date: "d".into(),
            sessions: 0,
            messages: 0,
            tokens: naru::core::CcTokens {
                input: i,
                output: o,
                cache_read: cr,
                cache_creation: cc,
            },
            total_tokens: 0,
            est_cost_usd: 0.0,
            headless_cost_usd: 0.0,
        };
        let daily = [day(100, 50, 1, 2), day(10, 0, 30, 40)];
        assert_eq!(daily_scales(&daily), (150, 70));
        assert_eq!(daily_scales(&[]), (0, 0));
        // An all-zero (or missing) series is an empty state, not a tall box.
        assert!(daily_is_empty(&[]));
        assert!(daily_is_empty(&[day(0, 0, 0, 0)]));
        assert!(!daily_is_empty(&daily));
    }

    struct Row(&'static str, f64);

    fn row_cols() -> Vec<Col<Row>> {
        vec![
            Col::<Row> {
                key: "name",
                label: "Name",
                numeric: false,
                width: None,
                render: |r| r.0.to_string(),
                sort: Some(|r| text(r.0)),
            },
            Col::<Row> {
                key: "n",
                label: "N",
                numeric: true,
                width: None,
                render: |r| r.1.to_string(),
                sort: Some(|r| num(r.1)),
            },
            Col::<Row> {
                key: "plain",
                label: "Plain",
                numeric: false,
                width: None,
                render: |r| r.0.to_string(),
                sort: None,
            },
        ]
    }

    fn names(rows: &[&Row]) -> Vec<&'static str> {
        rows.iter().map(|r| r.0).collect()
    }

    #[test]
    fn sort_orders_by_column_and_keeps_ties_stable() {
        let rows = [Row("b", 2.0), Row("a", 2.0), Row("c", 9.0)];
        let cols = row_cols();
        let desc = |key| Sort { key, desc: true };
        let asc = |key| Sort { key, desc: false };
        assert_eq!(names(&sorted(&rows, &cols, desc("n"))), ["c", "b", "a"]);
        assert_eq!(names(&sorted(&rows, &cols, asc("n"))), ["b", "a", "c"]);
        assert_eq!(names(&sorted(&rows, &cols, asc("name"))), ["a", "b", "c"]);
        assert_eq!(names(&sorted(&rows, &cols, desc("name"))), ["c", "b", "a"]);
        // No sort function, or an unknown key: the order given.
        assert_eq!(names(&sorted(&rows, &cols, desc("plain"))), ["b", "a", "c"]);
        assert_eq!(names(&sorted(&rows, &cols, desc("nope"))), ["b", "a", "c"]);
    }

    #[test]
    fn a_header_click_flips_the_same_key_and_starts_a_new_one_descending() {
        let s = Sort {
            key: "start",
            desc: true,
        };
        let same = s.clicked("start");
        assert_eq!((same.key, same.desc), ("start", false));
        assert!(same.clicked("start").desc);
        let other = same.clicked("tokens");
        assert_eq!((other.key, other.desc), ("tokens", true));
    }

    #[test]
    fn sessions_hint_says_when_the_cap_cut_rows() {
        assert_eq!(
            sessions_count(250, 1200),
            "Showing 250 of 1,200 (most recent)."
        );
        assert_eq!(sessions_count(3, 3), "3 sessions.");
    }

    #[test]
    fn kpi_raw_values_are_the_overview_numbers_exactly() {
        let o = CcOverview {
            sessions: 12,
            active_days: 3,
            messages: 3456,
            tokens: naru::core::CcTokens {
                input: 1000,
                output: 2000,
                cache_read: 90_000,
                cache_creation: 500,
            },
            total_tokens: 93_500,
            est_cost_usd: 12.3456,
            headless_cost_usd: 0.0,
            avg_session_minutes: 61.236,
            median_session_minutes: 5.0,
            avg_tokens_per_session: 7791.6,
            cache_hit_ratio: 0.987654,
            first_activity: None,
            last_activity: None,
            unpriced_models: vec!["x".into()],
        };
        let k = kpis(&o);
        let raw: Vec<(&str, &str)> = k.iter().map(|k| (k.id, k.raw.as_str())).collect();
        assert_eq!(
            raw,
            [
                ("cc-kpi-sessions", "12"),
                ("cc-kpi-messages", "3456"),
                ("cc-kpi-tokens", "93500"),
                ("cc-kpi-cost", "12.35"),
                ("cc-kpi-cache-hit", "0.9877"),
                ("cc-kpi-avg-session", "61.24"),
            ]
        );
        assert_eq!(k[0].value, "12");
        assert_eq!(k[1].value, "3,456");
        assert_eq!(k[1].sub, "7,792 tok/session");
        assert_eq!(k[3].sub, "estimated · unpriced ($0): x");
        assert_eq!(k[5].value, "1.0h");
        assert_eq!(k[5].sub, "median 5m");
    }
}
