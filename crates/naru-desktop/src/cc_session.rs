//! One Claude Code session's detail and timeline (task 2897), opened from the
//! dashboard's Sessions table over the `dashboard` route.
//!
//! Reads are the `core::cc` calls `naru cc session`, `naru cc graph` and
//! `naru cc text` make, each after the `cc::sync` those verbs run first, on
//! the data thread (never HTTP). The project override is `cc::assign_one` /
//! `Store::cc_unassign`, as `naru cc assign` / `unassign` call them. The pure
//! half (formatters, the timeline-by-agent geometry, the timeline rows) is a
//! port of `frontend/src/sessionDetail.ts` and `sessionTimeline.ts`.

use crate::Main;
use crate::board::describe;
use crate::cc::{fmt_int, fmt_pct, fmt_tok, fmt_usd, short_model, to_fixed};
use crate::inbox::button;
use crate::panels::tagged;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Context, Hsla, InteractiveElement, IntoElement, ParentElement, Role,
    StatefulInteractiveElement, Styled, UniformListScrollHandle, WeakEntity, Window, div, hsla, px,
    relative, uniform_list,
};
use gpui_component::ActiveTheme;
use gpui_component::chart::PieChart;
use naru::core::cc;
use naru::core::{
    CcGraphNode, CcGraphNodeKind, CcNodeText, CcSessionDetail, CcSessionGraph, CcSessionThreadStat,
    CcSessionToolStat, CcTokens, Error as CoreError,
};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// How many nodes the timeline asks the graph for (`ROW_LIMIT` in the web
/// timeline: the server's own clamp).
pub const ROW_LIMIT: usize = 5000;

/// Tools listed before the rest fold into `other (n)`.
const TOP_TOOLS: usize = 12;

/// The height of one timeline row, uniform so the list can be virtualized.
const ROW_H: f32 = 24.;

// ---- formatters (sessionDetail.ts, sessionGraph.ts) ----

/// Minutes to the coarsest unit that still reads: `45s` / `12m` / `2.4h`.
pub fn fmt_duration(minutes: f64) -> String {
    if minutes <= 0. || minutes.is_nan() {
        return "0m".into();
    }
    if minutes < 1. {
        return format!("{}s", (minutes * 60.).round());
    }
    if minutes >= 60. {
        format!("{}h", to_fixed(minutes / 60., 1))
    } else {
        format!("{}m", minutes.round())
    }
}

/// `formatTokens`: `231`, `44.7k`, `2.05M`; never negative.
pub fn format_tokens(n: i64) -> String {
    if n < 0 {
        "0".into()
    } else if n < 1_000 {
        n.to_string()
    } else if n < 1_000_000 {
        format!("{}k", to_fixed(n as f64 / 1e3, 1))
    } else {
        format!("{}M", to_fixed(n as f64 / 1e6, 2))
    }
}

/// `2026-06-15T01:02:03Z` -> `2026-06-15 01:02`, `—` when absent.
pub fn stamp(iso: Option<&str>) -> String {
    match iso {
        Some(s) => s.replace('T', " ").chars().take(16).collect(),
        None => "—".into(),
    }
}

/// `cache_read / (cache_read + input)`; 0 when there is neither.
pub fn cache_hit_ratio(t: &CcTokens) -> f64 {
    let denom = (t.cache_read + t.input) as f64;
    if denom > 0. {
        t.cache_read as f64 / denom
    } else {
        0.
    }
}

pub fn tokens_per_minute(total_tokens: i64, minutes: f64) -> f64 {
    if minutes > 0. {
        total_tokens as f64 / minutes
    } else {
        0.
    }
}

/// The token-composition bar: zero-valued types are dropped.
pub fn token_slices(t: &CcTokens) -> Vec<(&'static str, i64, Hsla)> {
    [
        ("input", t.input, hsla(0.52, 0.8, 0.55, 1.)),
        ("output", t.output, hsla(0.86, 0.7, 0.6, 1.)),
        ("cache read", t.cache_read, hsla(0.38, 0.6, 0.5, 1.)),
        ("cache write", t.cache_creation, hsla(0.11, 0.85, 0.55, 1.)),
    ]
    .into_iter()
    .filter(|(_, v, _)| *v > 0)
    .collect()
}

/// Top `n` tools by calls; the rest fold into one `other (k)` row so the list
/// still sums to the tool-call count. Never re-sorts.
pub fn top_tools(tools: &[CcSessionToolStat], n: usize) -> Vec<CcSessionToolStat> {
    if tools.len() <= n {
        return tools.to_vec();
    }
    let (head, rest) = tools.split_at(n);
    let mut out = head.to_vec();
    out.push(CcSessionToolStat {
        name: format!("other ({})", rest.len()),
        calls: rest.iter().map(|t| t.calls).sum(),
        subagent_calls: rest.iter().map(|t| t.subagent_calls).sum(),
    });
    out
}

// ---- timeline by agent (sessionDetail.ts geometry, in the web's viewBox units) ----

pub const TL_WIDTH: f64 = 1000.;
pub const TL_X0: f64 = 170.;
pub const TL_X1: f64 = 980.;
const NOTE_CHAR_W: f64 = 6.4;
const NOTE_GAP: f64 = 6.;
const NOTE_PAD: f64 = 6.;

/// Epoch milliseconds of an ISO-8601 UTC stamp (`2026-06-15T01:02:03.456Z`,
/// the `Z` and the fraction optional); `None` for an absent or unparseable
/// one, so a bad stamp is a missing bar, never a NaN coordinate.
pub fn ts_ms(iso: Option<&str>) -> Option<i64> {
    let s = iso?;
    let (date, time) = s.split_once(['T', ' '])?;
    let mut d = date.split('-');
    let (y, m, day): (i64, i64, i64) = (
        d.next()?.parse().ok()?,
        d.next()?.parse().ok()?,
        d.next()?.parse().ok()?,
    );
    if d.next().is_some()
        || !(0..=9999).contains(&y)
        || !(1..=12).contains(&m)
        || !(1..=31).contains(&day)
    {
        return None;
    }
    let time = time.trim_end_matches('Z');
    let time = time.split(['+', '-']).next()?;
    let (hms, frac) = time.split_once('.').unwrap_or((time, ""));
    let mut t = hms.split(':');
    let (h, mi, sec): (i64, i64, i64) = (
        t.next()?.parse().ok()?,
        t.next()?.parse().ok()?,
        t.next().unwrap_or("0").parse().ok()?,
    );
    if !(0..24).contains(&h) || !(0..60).contains(&mi) || !(0..61).contains(&sec) {
        return None;
    }
    let millis: i64 = if frac.is_empty() {
        0
    } else {
        let f: String = frac.chars().take(3).collect();
        format!("{f:0<3}").parse().ok()?
    };
    // Days since the epoch (Howard Hinnant's civil-from-days, inverted).
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(((days * 24 + h) * 60 + mi) * 60_000 + sec * 1000 + millis)
}

/// Main first, then the subagents in **start** order (a thread with no start
/// last, `agent_id` breaking ties).
pub fn timeline_threads(d: &CcSessionDetail) -> Vec<&CcSessionThreadStat> {
    let mut agents: Vec<&CcSessionThreadStat> = d.agents.iter().collect();
    agents.sort_by(|a, b| {
        let (sa, sb) = (ts_ms(a.start.as_deref()), ts_ms(b.start.as_deref()));
        match (sa, sb) {
            (Some(x), Some(y)) if x != y => x.cmp(&y),
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (Some(_), None) => std::cmp::Ordering::Less,
            _ => a.agent_id.cmp(&b.agent_id),
        }
    });
    let mut out = vec![&d.main];
    out.extend(agents);
    out
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Span {
    pub from: i64,
    pub to: i64,
}

/// The axis the rows share; `None` when no thread has a usable stamp.
pub fn span_of(threads: &[&CcSessionThreadStat]) -> Option<Span> {
    let mut span: Option<Span> = None;
    for t in threads {
        for ms in [ts_ms(t.start.as_deref()), ts_ms(t.end.as_deref())]
            .into_iter()
            .flatten()
        {
            span = Some(match span {
                None => Span { from: ms, to: ms },
                Some(s) => Span {
                    from: s.from.min(ms),
                    to: s.to.max(ms),
                },
            });
        }
    }
    span
}

/// Time -> x, clamped to the plot; a span of no width collapses to the left.
pub fn timeline_x(ms: i64, span: Span) -> f64 {
    let width = (span.to - span.from) as f64;
    if width <= 0. {
        return TL_X0;
    }
    let r = ((ms - span.from) as f64 / width).clamp(0., 1.);
    TL_X0 + r * (TL_X1 - TL_X0)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub w: f64,
}

/// At least 2 units wide, and never spilling past the plot's right edge.
fn rect(start: i64, end: i64, span: Span) -> Rect {
    let x = timeline_x(start, span);
    let w = (timeline_x(end, span) - x).max(2.);
    Rect {
        x: x.min(TL_X1 - w),
        w,
    }
}

/// The thread's whole span; `None` without a start or an end.
pub fn timeline_bar(t: &CcSessionThreadStat, span: Span) -> Option<Rect> {
    let (s, e) = (ts_ms(t.start.as_deref())?, ts_ms(t.end.as_deref())?);
    Some(rect(s, e, span))
}

/// The thread's active stretches, drawn solid over the whole-span background.
pub fn timeline_segments(t: &CcSessionThreadStat, span: Span) -> Vec<Rect> {
    t.active
        .iter()
        .filter_map(|i| Some(rect(ts_ms(Some(&i.start))?, ts_ms(Some(&i.end))?, span)))
        .collect()
}

/// `HH:MM` for an axis tick, in UTC.
pub fn clock_label(ms: i64) -> String {
    let day = ms.rem_euclid(86_400_000);
    format!("{:02}:{:02}", day / 3_600_000, day / 60_000 % 60)
}

/// `count` evenly spaced ticks, both ends inclusive; one tick for no width.
pub fn timeline_ticks(span: Span, count: usize) -> Vec<(f64, String)> {
    let n = count.max(2);
    if span.to <= span.from {
        return vec![(TL_X0, clock_label(span.from))];
    }
    (0..n)
        .map(|i| {
            let ms = span.from + (span.to - span.from) * i as i64 / (n as i64 - 1);
            (timeline_x(ms, span), clock_label(ms))
        })
        .collect()
}

/// Seconds inside the thread's own active stretches.
pub fn active_seconds(t: &CcSessionThreadStat) -> f64 {
    t.active
        .iter()
        .filter_map(|i| Some((ts_ms(Some(&i.end))? - ts_ms(Some(&i.start))?) as f64 / 1000.))
        .sum()
}

/// Seconds of the thread's span in no active stretch; never negative.
pub fn waiting_seconds(t: &CcSessionThreadStat) -> f64 {
    match (ts_ms(t.start.as_deref()), ts_ms(t.end.as_deref())) {
        (Some(s), Some(e)) => ((e - s) as f64 / 1000. - active_seconds(t)).max(0.),
        _ => 0.,
    }
}

/// The thread's whole span in minutes; 0 without usable stamps.
pub fn thread_minutes(t: &CcSessionThreadStat) -> f64 {
    match (ts_ms(t.start.as_deref()), ts_ms(t.end.as_deref())) {
        (Some(s), Some(e)) => ((e - s) as f64 / 60_000.).max(0.),
        _ => 0.,
    }
}

fn note_width(text: &str) -> f64 {
    text.chars().count() as f64 * NOTE_CHAR_W
}

/// `<duration> · <description>` trimmed to `budget`; the duration is never
/// dropped, so a budget that cannot hold it is `None`.
fn fit_note(head: &str, desc: Option<&str>, budget: f64) -> Option<String> {
    if note_width(head) > budget {
        return None;
    }
    let Some(desc) = desc else {
        return Some(head.to_string());
    };
    let full = format!("{head} · {desc}");
    if note_width(&full) <= budget {
        return Some(full);
    }
    let room = (budget / NOTE_CHAR_W).floor() as i64 - head.chars().count() as i64 - 3 - 1;
    Some(if room >= 3 {
        let cut: String = desc.chars().take(room as usize).collect();
        format!("{head} · {cut}…")
    } else {
        head.to_string()
    })
}

#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    pub x: f64,
    /// `true`: the text ends at `x` (it sits left of the bar).
    pub anchor_end: bool,
    pub text: String,
    pub inside: bool,
}

/// Where a subagent row's note goes and what it says; it never enters the
/// label gutter (left of `TL_X0`).
pub fn note_placement(t: &CcSessionThreadStat, bar: Rect) -> Option<Note> {
    let head = fmt_duration(thread_minutes(t));
    let desc = t
        .description
        .as_deref()
        .map(str::trim)
        .filter(|d| !d.is_empty());
    let full = match desc {
        Some(d) => format!("{head} · {d}"),
        None => head.clone(),
    };
    // (x, anchor_end, inside, budget)
    let right = (
        bar.x + bar.w + NOTE_GAP,
        false,
        false,
        TL_X1 - (bar.x + bar.w + NOTE_GAP),
    );
    let left = (bar.x - NOTE_GAP, true, false, bar.x - NOTE_GAP - TL_X0);
    let inside = (bar.x + NOTE_PAD, false, true, bar.w - NOTE_PAD * 2.);
    for slot in [right, left] {
        if note_width(&full) <= slot.3 {
            return Some(Note {
                x: slot.0,
                anchor_end: slot.1,
                text: full,
                inside: slot.2,
            });
        }
    }
    let widest = [right, left, inside]
        .into_iter()
        .reduce(|a, b| if b.3 > a.3 { b } else { a })?;
    let text = fit_note(&head, desc, widest.3)?;
    Some(Note {
        x: widest.0,
        anchor_end: widest.1,
        text,
        inside: widest.2,
    })
}

/// The widest stretch of a thread's bar no active segment covers.
pub fn largest_waiting_gap(t: &CcSessionThreadStat, span: Span) -> Option<Rect> {
    let bar = timeline_bar(t, span)?;
    let mut segs = timeline_segments(t, span);
    segs.push(Rect {
        x: bar.x + bar.w,
        w: 0.,
    });
    let mut best: Option<Rect> = None;
    let mut cursor = bar.x;
    for s in segs {
        let w = s.x - cursor;
        if w >= 1. && best.is_none_or(|b| w > b.w) {
            best = Some(Rect { x: cursor, w });
        }
        cursor = cursor.max(s.x + s.w);
    }
    best
}

/// The `waiting on subagents, …` label, centred in the largest gap and only
/// when it fits there.
pub fn waiting_label(t: &CcSessionThreadStat, span: Span) -> Option<(f64, String)> {
    let waiting = waiting_seconds(t) / 60.;
    if waiting < 1. {
        return None;
    }
    let gap = largest_waiting_gap(t, span)?;
    let text = format!("waiting on subagents, {}", fmt_duration(waiting));
    (note_width(&text) + NOTE_PAD * 2. <= gap.w).then(|| (gap.x + gap.w / 2., text))
}

/// The sentence above the chart.
pub fn timeline_hint(threads: &[&CcSessionThreadStat], duration_minutes: f64) -> String {
    let n = threads.len();
    let head = format!(
        "{n} thread{} over {}.",
        if n == 1 { "" } else { "s" },
        fmt_duration(duration_minutes)
    );
    let Some(main) = threads.first() else {
        return head;
    };
    let waiting = waiting_seconds(main) / 60.;
    let active = active_seconds(main) / 60.;
    if waiting >= 1. {
        format!(
            "{head} Main was active for {} and waited {} on its subagents.",
            fmt_duration(active),
            fmt_duration(waiting)
        )
    } else {
        format!("{head} Main was working throughout.")
    }
}

/// The model's family (`claude-opus-5[1m]` -> `opus`).
pub fn model_family(model: Option<&str>) -> Option<String> {
    let short = model.and_then(short_model)?;
    Some(short.split('-').next().unwrap_or(&short).to_string())
}

/// Bar colour keyed on the model family: fixed slots for the shipping ones, a
/// hash over a reserved tail for the next, grey for none.
pub fn model_color(model: Option<&str>) -> Hsla {
    const PALETTE: [(f32, f32, f32); 8] = [
        (0.52, 0.8, 0.55),  // opus
        (0.11, 0.85, 0.55), // sonnet
        (0.38, 0.6, 0.5),   // haiku
        (0.74, 0.6, 0.65),  // fable
        (206. / 360., 0.8, 0.62),
        (340. / 360., 0.75, 0.62),
        (170. / 360., 0.58, 0.48),
        (276. / 360., 0.65, 0.68),
    ];
    let Some(family) = model_family(model) else {
        return hsla(0., 0., 0.5, 1.);
    };
    let slot = match family.as_str() {
        "opus" => 0,
        "sonnet" => 1,
        "haiku" => 2,
        "fable" => 3,
        _ => {
            // FNV-1a, 32-bit, over the family's UTF-16 units as the web does.
            let mut h: u32 = 0x811c_9dc5;
            for u in family.encode_utf16() {
                h ^= u as u32;
                h = h.wrapping_mul(0x0100_0193);
            }
            4 + (h as usize) % (PALETTE.len() - 4)
        }
    };
    let (h, s, l) = PALETTE[slot];
    hsla(h, s, l, 1.)
}

// ---- timeline rows (sessionTimeline.ts) ----

/// One rendered line: the node, its owning subagent's node id (`None` = main)
/// and its indent (0 main, 1 inside a subagent).
#[derive(Clone, Debug)]
pub struct TimelineRow {
    pub node: CcGraphNode,
    pub thread_id: Option<String>,
    pub indent: u8,
}

/// Node id -> id of the nearest `agent` **ancestor** (`None` = main thread).
/// An edge naming an unknown node is ignored and a cycle cannot hang it.
pub fn thread_of(graph: &CcSessionGraph) -> HashMap<String, Option<String>> {
    let by_id: HashMap<&str, &CcGraphNode> =
        graph.nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    let mut parent: HashMap<&str, &str> = HashMap::new();
    for e in &graph.edges {
        if by_id.contains_key(e.from.as_str()) && by_id.contains_key(e.to.as_str()) {
            parent.entry(e.to.as_str()).or_insert(e.from.as_str());
        }
    }
    let mut out = HashMap::new();
    for n in &graph.nodes {
        let mut seen: HashSet<&str> = HashSet::from([n.id.as_str()]);
        let mut cur = parent.get(n.id.as_str()).copied();
        let mut thread = None;
        while let Some(c) = cur {
            if !seen.insert(c) {
                break;
            }
            if by_id
                .get(c)
                .is_some_and(|n| n.kind == CcGraphNodeKind::Agent)
            {
                thread = Some(c.to_string());
                break;
            }
            cur = parent.get(c).copied();
        }
        out.insert(n.id.clone(), thread);
    }
    out
}

/// Every node but the `session` root, tagged with thread and indent, in
/// payload order. An `agent` node is emitted as a header immediately before
/// the first row of its own thread (ancestors' headers first); one whose
/// thread has no rows still appears, at the end.
pub fn timeline_rows(graph: &CcSessionGraph) -> Vec<TimelineRow> {
    let threads = thread_of(graph);
    let by_id: HashMap<&str, &CcGraphNode> =
        graph.nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    let mut rows = Vec::new();
    let mut emitted: HashSet<String> = HashSet::new();
    let row = |node: &CcGraphNode| {
        let thread_id = threads.get(&node.id).cloned().flatten();
        let indent = u8::from(thread_id.is_some());
        TimelineRow {
            node: node.clone(),
            thread_id,
            indent,
        }
    };
    let emit_headers =
        |thread: Option<&String>, rows: &mut Vec<TimelineRow>, emitted: &mut HashSet<String>| {
            let mut chain: Vec<&CcGraphNode> = Vec::new();
            let mut cur = thread.cloned();
            let mut seen: HashSet<String> = HashSet::new();
            while let Some(c) = cur {
                if emitted.contains(&c) || !seen.insert(c.clone()) {
                    break;
                }
                let Some(agent) = by_id.get(c.as_str()) else {
                    break;
                };
                chain.push(agent);
                cur = threads.get(&c).cloned().flatten();
            }
            for agent in chain.into_iter().rev() {
                emitted.insert(agent.id.clone());
                rows.push(row(agent));
            }
        };
    for node in &graph.nodes {
        if matches!(node.kind, CcGraphNodeKind::Session | CcGraphNodeKind::Agent) {
            continue;
        }
        let thread = threads.get(&node.id).cloned().flatten();
        emit_headers(thread.as_ref(), &mut rows, &mut emitted);
        rows.push(row(node));
    }
    for node in &graph.nodes {
        if node.kind == CcGraphNodeKind::Agent && !emitted.contains(&node.id) {
            emit_headers(Some(&node.id), &mut rows, &mut emitted);
        }
    }
    rows
}

/// Whether a row has a full body to fetch (`nodeTextTarget`): not the
/// `session` root, and only ids in a namespace `cc::node_text` resolves.
pub fn node_text_target(node: &CcGraphNode) -> bool {
    node.kind != CcGraphNodeKind::Session
        && ["prompt:", "msg:", "tool:", "agent:"]
            .iter()
            .any(|p| node.id.starts_with(p))
}

/// The row's visible text: clock, name, body (an agent's description, else the
/// target), model, tokens (a prompt has none of its own, a tool or response
/// row's are the issuing message's, marked `≈`).
pub fn row_label(row: &TimelineRow) -> String {
    let n = &row.node;
    let clock =
        n.ts.as_deref()
            .and_then(|t| t.get(11..19))
            .unwrap_or_default()
            .to_string();
    let body = n.description.clone().or_else(|| n.target.clone());
    let tokens = if n.kind == CcGraphNodeKind::Prompt {
        String::new()
    } else {
        format!(
            "{}{}",
            if n.tokens_are_rollup { "" } else { "≈" },
            format_tokens(n.total_tokens)
        )
    };
    [
        clock,
        n.name.clone(),
        body.unwrap_or_default(),
        n.model.as_deref().and_then(short_model).unwrap_or_default(),
        tokens,
    ]
    .into_iter()
    .filter(|s| !s.is_empty())
    .collect::<Vec<_>>()
    .join(" ")
}

/// The `Truncated` sentence(s) above the list, one per counter that fired.
pub fn truncation_note(g: &CcSessionGraph) -> Option<String> {
    if !g.truncated {
        return None;
    }
    let shown = |k| g.nodes.iter().filter(|n| n.kind == k).count();
    let mut parts = Vec::new();
    if g.omitted_prompts > 0 {
        parts.push(format!(
            "Showing the first {} prompts — {} omitted.",
            shown(CcGraphNodeKind::Prompt),
            fmt_int(g.omitted_prompts)
        ));
    }
    if g.omitted_tool_calls > 0 {
        parts.push(format!(
            "Showing the first {} tool calls — {} omitted. Every subagent is shown.",
            shown(CcGraphNodeKind::Tool),
            fmt_int(g.omitted_tool_calls)
        ));
    }
    if g.omitted_responses > 0 {
        parts.push(format!(
            "Showing the first {} responses — {} omitted.",
            shown(CcGraphNodeKind::Response),
            fmt_int(g.omitted_responses)
        ));
    }
    Some(parts.join(" "))
}

/// A KPI card: its id suffix, the raw value its accessibility label carries,
/// the title, the formatted value shown and a sub line.
#[derive(Clone, Debug, PartialEq)]
pub struct Kpi {
    pub name: &'static str,
    pub label: String,
    pub title: &'static str,
    pub value: String,
    pub sub: String,
}

pub fn kpis(d: &CcSessionDetail) -> Vec<Kpi> {
    let sub_tokens: i64 = d.agents.iter().map(|a| a.total_tokens).sum();
    let k = |name, label: String, title, value: String, sub: String| Kpi {
        name,
        label,
        title,
        value,
        sub,
    };
    vec![
        k(
            "tokens",
            d.total_tokens.to_string(),
            "Tokens",
            fmt_tok(d.total_tokens),
            format!(
                "{} in · {} out",
                fmt_tok(d.tokens.input),
                fmt_tok(d.tokens.output)
            ),
        ),
        k(
            "cost",
            format!("{:.2}", d.est_cost_usd),
            "Est. cost",
            fmt_usd(d.est_cost_usd),
            "estimated".into(),
        ),
        k(
            "duration",
            format!("{:.1}", d.duration_minutes),
            "Duration",
            fmt_duration(d.duration_minutes),
            stamp(d.start.as_deref()),
        ),
        k(
            "messages",
            d.messages.to_string(),
            "Messages",
            fmt_int(d.messages),
            String::new(),
        ),
        k(
            "tool-calls",
            d.tool_calls.to_string(),
            "Tool calls",
            fmt_int(d.tool_calls),
            format!("{} distinct tools", d.tools.len()),
        ),
        k(
            "agent-runs",
            d.agent_runs.to_string(),
            "Subagents",
            fmt_int(d.agent_runs),
            if d.agent_runs > 0 {
                format!("{} tok", fmt_tok(sub_tokens))
            } else {
                "none".into()
            },
        ),
        k(
            "cache-hit",
            fmt_pct(cache_hit_ratio(&d.tokens)),
            "Cache hit",
            fmt_pct(cache_hit_ratio(&d.tokens)),
            format!("{} cached", fmt_tok(d.tokens.cache_read)),
        ),
        k(
            "tokens-per-min",
            format!(
                "{}",
                tokens_per_minute(d.total_tokens, d.duration_minutes).round()
            ),
            "Tokens/min",
            fmt_tok(tokens_per_minute(d.total_tokens, d.duration_minutes).round() as i64),
            "over the span".into(),
        ),
    ]
}

// ---- state ----

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Detail,
    Timeline,
}

/// A row opened to its full text.
struct OpenNode {
    node: CcGraphNode,
    /// `None` while loading.
    text: Option<Result<CcNodeText, TextError>>,
}

struct TextError {
    unavailable: bool,
    message: String,
}

/// The open session, if any, and what has been read for it.
pub struct SessionView {
    open: Option<String>,
    mode: Mode,
    detail: Option<CcSessionDetail>,
    graph: Option<CcSessionGraph>,
    rows: Arc<Vec<TimelineRow>>,
    node: Option<OpenNode>,
    /// The Details project select is showing its choices.
    assigning: bool,
    error: Option<String>,
    /// A project was assigned or cleared since this session was opened: the
    /// dashboard's Sessions table is stale until it reloads.
    assigned: bool,
    /// Bumped on every open and close, so an answer for an earlier session or
    /// node never lands.
    generation: u64,
    scroll: UniformListScrollHandle,
}

impl Default for SessionView {
    fn default() -> Self {
        SessionView {
            open: None,
            mode: Mode::Detail,
            detail: None,
            graph: None,
            rows: Arc::new(Vec::new()),
            node: None,
            assigning: false,
            error: None,
            assigned: false,
            generation: 0,
            scroll: UniformListScrollHandle::new(),
        }
    }
}

impl SessionView {
    /// Closes the open session (leaving the dashboard does).
    pub(crate) fn close(&mut self) {
        *self = SessionView {
            generation: self.generation + 1,
            ..SessionView::default()
        };
    }

    /// The open session's id.
    pub fn open_session(&self) -> Option<&str> {
        self.open.as_deref()
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn detail(&self) -> Option<&CcSessionDetail> {
        self.detail.as_ref()
    }

    pub fn graph(&self) -> Option<&CcSessionGraph> {
        self.graph.as_ref()
    }

    /// The timeline's rows, as built from the loaded graph.
    pub fn rows(&self) -> &[TimelineRow] {
        &self.rows
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// The node whose text panel is open.
    pub fn open_node(&self) -> Option<&str> {
        self.node.as_ref().map(|n| n.node.id.as_str())
    }

    /// The open node's loaded text.
    pub fn node_text(&self) -> Option<&CcNodeText> {
        match &self.node.as_ref()?.text {
            Some(Ok(t)) => Some(t),
            _ => None,
        }
    }
}

impl Main {
    /// Opens `session_id`'s detail over the dashboard.
    pub fn open_cc_session(&mut self, session_id: String, window: &Window, cx: &mut Context<Self>) {
        self.cc_session.close();
        self.cc_session.open = Some(session_id);
        self.load_cc_session(window, cx);
        cx.notify();
    }

    /// Back to the dashboard.
    pub fn close_cc_session(&mut self, window: &Window, cx: &mut Context<Self>) {
        let stale = self.cc_session.assigned;
        self.cc_session.close();
        if stale {
            self.load_dashboard(window, cx);
        }
        cx.notify();
    }

    /// The session view's state.
    pub fn cc_session(&self) -> &SessionView {
        &self.cc_session
    }

    /// Reads what the current mode shows: `naru cc session` or `naru cc graph`,
    /// each after the sync those verbs run. A failure keeps what was loaded.
    pub fn load_cc_session(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(id) = self.cc_session.open.clone() else {
            return;
        };
        let generation = self.cc_session.generation;
        let mode = self.cc_session.mode;
        match mode {
            Mode::Detail => {
                let sid = id.clone();
                let read = self.data.call(move |store| {
                    cc::sync(store, false)?;
                    cc::session_detail(store, &sid)?
                        .ok_or_else(|| CoreError::NotFound(format!("no ingested session {sid}")))
                });
                cx.spawn_in(window, async move |this, cx| {
                    let read = read.await;
                    this.update(cx, |this, cx| {
                        if this.cc_session.generation != generation || this.cc_session.mode != mode
                        {
                            return;
                        }
                        match read {
                            Ok(d) => {
                                this.cc_session.detail = Some(d);
                                this.cc_session.error = None;
                            }
                            Err(e) => this.cc_session.error = Some(describe(&e)),
                        }
                        cx.notify();
                    })
                    .ok();
                })
                .detach();
            }
            Mode::Timeline => {
                let sid = id.clone();
                let read = self.data.call(move |store| {
                    cc::sync(store, false)?;
                    cc::session_graph(store, &sid, ROW_LIMIT)?
                        .ok_or_else(|| CoreError::NotFound(format!("no ingested session {sid}")))
                });
                cx.spawn_in(window, async move |this, cx| {
                    let read = read.await;
                    this.update(cx, |this, cx| {
                        if this.cc_session.generation != generation || this.cc_session.mode != mode
                        {
                            return;
                        }
                        match read {
                            Ok(g) => {
                                this.cc_session.rows = Arc::new(timeline_rows(&g));
                                this.cc_session.graph = Some(g);
                                this.cc_session.error = None;
                            }
                            Err(e) => this.cc_session.error = Some(describe(&e)),
                        }
                        cx.notify();
                    })
                    .ok();
                })
                .detach();
            }
        }
    }

    fn set_cc_mode(&mut self, mode: Mode, window: &Window, cx: &mut Context<Self>) {
        if self.cc_session.mode == mode {
            return;
        }
        self.cc_session.mode = mode;
        self.cc_session.node = None;
        self.cc_session.assigning = false;
        self.load_cc_session(window, cx);
        cx.notify();
    }

    /// Opens a row's full text (`naru cc text`).
    fn open_cc_node(&mut self, node: CcGraphNode, window: &Window, cx: &mut Context<Self>) {
        let Some(sid) = self.cc_session.open.clone() else {
            return;
        };
        let generation = self.cc_session.generation;
        let node_id = node.id.clone();
        let wanted = node_id.clone();
        self.cc_session.node = Some(OpenNode { node, text: None });
        cx.notify();
        let read = self.data.call(move |store| {
            cc::sync(store, false)?;
            cc::node_text(store, &sid, &node_id)
        });
        cx.spawn_in(window, async move |this, cx| {
            let read = read.await;
            this.update(cx, |this, cx| {
                if this.cc_session.generation != generation {
                    return;
                }
                // Only the node still open takes the answer.
                if let Some(open) = this
                    .cc_session
                    .node
                    .as_mut()
                    .filter(|o| o.node.id == wanted)
                {
                    open.text = Some(read.map_err(|e| TextError {
                        unavailable: matches!(
                            &e,
                            crate::data::Error::Store(CoreError::Unavailable(_))
                        ),
                        message: describe(&e),
                    }));
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn close_cc_node(&mut self, cx: &mut Context<Self>) {
        self.cc_session.node = None;
        cx.notify();
    }

    fn toggle_cc_assigning(&mut self, cx: &mut Context<Self>) {
        self.cc_session.assigning = !self.cc_session.assigning;
        cx.notify();
    }

    /// `naru cc assign --session` (`Some`) or `naru cc unassign --session`
    /// (`None`) for the whole session, then a reload of the detail.
    fn assign_cc_session(&mut self, project: Option<i64>, window: &Window, cx: &mut Context<Self>) {
        let Some(sid) = self.cc_session.open.clone() else {
            return;
        };
        let generation = self.cc_session.generation;
        self.cc_session.assigning = false;
        let written = self.data.call(move |store| match project {
            Some(p) => {
                cc::sync(store, false)?;
                cc::assign_one(store, p, &sid, "").map(drop)
            }
            // Nothing assigned is already "auto": not an error here.
            None => store.cc_unassign(Some(&sid), Some(""), None).map(drop),
        });
        cx.spawn_in(window, async move |this, cx| {
            let written = written.await;
            this.update_in(cx, |this, window, cx| {
                if this.cc_session.generation != generation {
                    return;
                }
                if let Err(e) = written {
                    this.cc_session.error = Some(describe(&e));
                    cx.notify();
                    return;
                }
                this.cc_session.assigned = true;
                this.load_cc_session(window, cx);
            })
            .ok();
        })
        .detach();
    }
}

// ---- rendering ----

fn panel(title: &str, cx: &App) -> gpui::Div {
    crate::cc::panel(title, cx)
}

/// A table cell: its text and its share of the row.
fn cell(text: impl Into<String>, weight: f32) -> (String, f32) {
    (text.into(), weight)
}

fn table_row(cells: Vec<(String, f32)>, muted: Option<Hsla>) -> gpui::Div {
    let total: f32 = cells.iter().map(|c| c.1).sum();
    div()
        .flex()
        .when_some(muted, |d, c| d.text_color(c))
        .children(cells.into_iter().map(move |(text, w)| {
            div()
                .w(relative(w / total))
                .flex_none()
                .min_w(px(0.))
                .px_1()
                .truncate()
                .child(text)
        }))
}

/// The open session, or `None` when none is open (or off the dashboard).
pub fn render(main: &WeakEntity<Main>, state: &Main, cx: &App) -> Option<AnyElement> {
    crate::cc::scope_of(&state.screen())?;
    let view = &state.cc_session;
    let id = view.open.as_deref()?;
    let theme = cx.theme();
    let p = crate::theme::palette(cx).clone();
    let short = id.split('-').next().unwrap_or(id);
    let project = view
        .detail
        .as_ref()
        .and_then(|d| d.project.clone())
        .or_else(|| view.graph.as_ref().and_then(|g| g.project.clone()));
    let title = match &project {
        Some(p) => format!("Session {short} · {p}"),
        None => format!("Session {short}"),
    };
    let back = main.clone();
    let refresh = main.clone();
    let toggle = |mode: Mode, name: &str, label: &str| {
        let main = main.clone();
        crate::cc::tab(
            format!("cc-session-view-{name}"),
            label,
            view.mode == mode,
            cx,
        )
        .on_click(move |_, window, cx| {
            main.update(cx, |m, cx| m.set_cc_mode(mode, window, cx))
                .ok();
        })
    };
    // `.cc-graph-meta`: the project as a magenta badge, the branch in mono
    // green, the clock span.
    let detail = view.detail.as_ref();
    let span = detail.and_then(|d| {
        let clock = |t: &Option<String>| ts_ms(t.as_deref()).map(clock_label);
        Some(format!("{} → {}", clock(&d.start)?, clock(&d.end)?))
    });
    let meta = div()
        .flex()
        .flex_wrap()
        .items_baseline()
        .gap_x(px(12.8))
        .text_size(px(12.5))
        .text_color(p.muted)
        .when_some(project.clone(), |d, name| {
            d.child(
                div()
                    .px(px(4.8))
                    .rounded(crate::theme::tokens::RADIUS_SM)
                    .bg(p.surface_raised)
                    .text_size(px(9.9))
                    .text_color(p.magenta)
                    .child(name),
            )
        })
        .when_some(detail.and_then(|d| d.git_branch.clone()), |d, b| {
            d.child(
                div()
                    .font_family(crate::theme::tokens::FONT_MONO)
                    .text_color(p.green)
                    .child(b),
            )
        })
        .when_some(span, |d, span| d.child(span));
    let header = div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    tagged("cc-session-back".to_string(), "← Sessions")
                        .cursor_pointer()
                        .text_size(px(12.8))
                        .text_color(p.cyan)
                        .hover(|s| s.underline())
                        .on_click(move |_, window, cx| {
                            back.update(cx, |m, cx| m.close_cc_session(window, cx)).ok();
                        })
                        .child("← Sessions"),
                )
                .child(div().flex().gap(px(6.4)).children([
                    toggle(Mode::Detail, "detail", "Detail"),
                    toggle(Mode::Timeline, "timeline", "Timeline"),
                ]))
                .child(
                    button("cc-session-refresh".to_string(), "Refresh", cx).on_click(
                        move |_, window, cx| {
                            refresh
                                .update(cx, |m, cx| m.load_cc_session(window, cx))
                                .ok();
                        },
                    ),
                ),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_baseline()
                .gap_x(px(12.8))
                .child(
                    tagged("cc-session-title".to_string(), title.clone())
                        .role(Role::Label)
                        .text_size(px(17.6))
                        .font_weight(crate::theme::tokens::WEIGHT_HEADING)
                        .text_color(p.text_h)
                        .child(format!("Session {short}")),
                )
                .child(meta),
        );
    let body = match view.mode {
        Mode::Detail => match &view.detail {
            Some(d) => detail_body(main, state, d, cx),
            None if view.error.is_none() => div().child("Loading…").into_any_element(),
            None => div().into_any_element(),
        },
        Mode::Timeline => timeline_body(main, state, cx),
    };
    Some(
        tagged("cc-session".to_string(), "Session")
            .role(Role::Group)
            .flex_1()
            .min_h(px(0.))
            .flex()
            .flex_col()
            .gap_2()
            .child(header)
            .when_some(view.error.clone(), |d, error| {
                d.child(
                    tagged("cc-session-error".to_string(), error.clone())
                        .role(Role::Label)
                        .text_color(theme.danger)
                        .child(error),
                )
            })
            .child(body)
            .into_any_element(),
    )
}

fn detail_body(main: &WeakEntity<Main>, state: &Main, d: &CcSessionDetail, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let muted = theme.muted_foreground;

    let kpi_cards = kpis(d).into_iter().map(|k| {
        crate::cc::kpi_card(
            tagged(format!("cc-session-kpi-{}", k.name), k.label.clone()).role(Role::Label),
            k.value,
            k.title.to_string(),
            k.sub,
            cx,
        )
        .min_w(px(120.))
    });

    // Token composition: a donut beside its legend, in the web's `TOK` colours.
    let pal = crate::theme::palette(cx).clone();
    let slices: Vec<(&'static str, i64, Hsla)> = token_slices(&d.tokens)
        .into_iter()
        .map(|(label, v, _)| {
            let color = match label {
                "input" => pal.cyan,
                "output" => pal.magenta,
                "cache read" => pal.green,
                _ => pal.amber,
            };
            (label, v, color)
        })
        .collect();
    let composition = panel("Token composition", cx).map(|p| {
        if slices.is_empty() {
            return p.child(
                div()
                    .text_color(muted)
                    .child("This session recorded no token usage."),
            );
        }
        let donut = div().size(px(120.)).flex_none().child(
            PieChart::new(slices.clone())
                .id("cc-session-token-pie")
                .value(|s: &(&'static str, i64, Hsla)| s.1 as f32)
                .color(|s: &(&'static str, i64, Hsla)| s.2)
                .inner_radius_ratio(0.6)
                .outer_radius(54.)
                .appear(false)
                .interactive(false),
        );
        let legend = slices.iter().map(|(label, v, c)| {
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().size(px(11.)).flex_none().rounded(px(2.)).bg(*c))
                .child(div().w(px(90.)).child(label.to_string()))
                .child(div().child(fmt_tok(*v)))
        });
        p.child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_4()
                .child(donut)
                .child(
                    div()
                        .flex_1()
                        .min_w(px(180.))
                        .text_size(px(12.8))
                        .flex()
                        .flex_col()
                        .children(legend),
                ),
        )
    });

    // Activity: two series, never one shared scale.
    let spark = |label: &str, values: Vec<i64>, color: Hsla| {
        let max = values.iter().copied().max().unwrap_or(0).max(1) as f32;
        div()
            .flex()
            .items_end()
            .gap_2()
            .child(div().w(px(70.)).text_color(muted).child(label.to_string()))
            .child(div().flex().items_end().gap(px(1.)).h(px(32.)).children(
                values.into_iter().map(move |v| {
                    div()
                        .w(px(6.))
                        .h(px((v as f32 / max * 32.).max(1.)))
                        .bg(color)
                }),
            ))
    };
    let activity = panel("Activity", cx)
        .child(div().text_color(muted).child(if d.activity.len() == 1 {
            "The session has no measurable span — one bucket holds everything.".to_string()
        } else {
            format!("{} equal buckets across the session.", d.activity.len())
        }))
        .child(spark(
            "tokens",
            d.activity.iter().map(|b| b.total_tokens).collect(),
            hsla(0.52, 0.8, 0.55, 1.),
        ))
        .child(spark(
            "tool calls",
            d.activity.iter().map(|b| b.tool_calls).collect(),
            hsla(0.86, 0.7, 0.6, 1.),
        ))
        .child(
            div()
                .flex()
                .justify_between()
                .text_color(muted)
                .child(stamp(d.start.as_deref()))
                .child(stamp(d.end.as_deref())),
        );

    let tools = top_tools(&d.tools, TOP_TOOLS);
    let max_calls = tools.iter().map(|t| t.calls).max().unwrap_or(0).max(1) as f32;
    let tools_panel = panel("Top tools", cx).map(|p| {
        if tools.is_empty() {
            return p.child(
                div()
                    .text_color(muted)
                    .child("This session made no tool calls."),
            );
        }
        p.children(tools.iter().map(|t| {
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().w(px(160.)).truncate().child(t.name.clone()))
                .child(
                    div().flex_1().h(px(8.)).child(
                        div()
                            .h_full()
                            .w(relative(t.calls as f32 / max_calls))
                            .bg(theme.primary),
                    ),
                )
                .child(div().w(px(60.)).child(fmt_int(t.calls)))
                .child(
                    div()
                        .w(px(120.))
                        .text_color(muted)
                        .child(if t.subagent_calls > 0 {
                            format!("{} by subagents", fmt_int(t.subagent_calls))
                        } else {
                            String::new()
                        }),
                )
        }))
    });

    let skills = (!d.skills.is_empty()).then(|| {
        panel("Skills", cx)
            .child(table_row(
                vec![cell("Skill", 1.), cell("Calls", 1.)],
                Some(muted),
            ))
            .children(d.skills.iter().map(|s| {
                table_row(
                    vec![cell(s.name.clone(), 1.), cell(fmt_int(s.calls), 1.)],
                    None,
                )
            }))
    });

    let models = panel("Models", cx)
        .child(table_row(
            vec![
                cell("Model", 2.),
                cell("Msgs", 1.),
                cell("Tokens", 1.),
                cell("Est. cost", 1.),
            ],
            Some(muted),
        ))
        .children(d.models.iter().map(|m| {
            table_row(
                vec![
                    cell(short_model(&m.model).unwrap_or(m.model.clone()), 2.),
                    cell(fmt_int(m.messages), 1.),
                    cell(fmt_tok(m.total_tokens), 1.),
                    cell(fmt_usd(m.est_cost_usd), 1.),
                ],
                None,
            )
        }))
        .when(d.models.is_empty(), |p| {
            p.child(
                div()
                    .text_color(muted)
                    .child("This session recorded no model usage."),
            )
        });

    let mut threads: Vec<&CcSessionThreadStat> = vec![&d.main];
    threads.extend(d.agents.iter());
    let threads_panel = panel("Threads", cx)
        .child(div().text_color(muted).child(if d.agents.is_empty() {
            "This session ran no subagents — everything below is the main thread."
        } else {
            "The main thread and each subagent, so their spend is directly comparable."
        }))
        .child(table_row(
            vec![
                cell("Thread", 2.),
                cell("Skill", 2.),
                cell("Description", 3.),
                cell("Model", 2.),
                cell("Msgs", 1.),
                cell("Tools", 1.),
                cell("Tokens", 1.),
                cell("Est. cost", 1.),
            ],
            Some(muted),
        ))
        .children(threads.iter().map(|t| {
            let name = match &t.agent_id {
                None => "main".to_string(),
                Some(_) => t.agent.clone().unwrap_or_else(|| "subagent".into()),
            };
            table_row(
                vec![
                    cell(name, 2.),
                    cell(t.skill.clone().unwrap_or("—".into()), 2.),
                    cell(t.description.clone().unwrap_or("—".into()), 3.),
                    cell(
                        t.model
                            .as_deref()
                            .map(|m| short_model(m).unwrap_or(m.to_string()))
                            .unwrap_or("—".into()),
                        2.,
                    ),
                    cell(fmt_int(t.messages), 1.),
                    cell(fmt_int(t.tool_calls), 1.),
                    cell(fmt_tok(t.total_tokens), 1.),
                    cell(fmt_usd(t.est_cost_usd), 1.),
                ],
                None,
            )
        }));

    let details = details_panel(main, state, d, cx);

    div()
        .id("cc-session-detail")
        .flex_1()
        .min_h(px(0.))
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap_2()
        .child(div().flex().flex_wrap().gap_2().children(kpi_cards))
        // Details (the project select) sits under the KPIs, not at the end as
        // on the web: a desktop window should not need a scroll to re-assign.
        .child(details)
        .child(div().flex().gap_2().children([
            composition.flex_1().into_any_element(),
            activity.flex_1().into_any_element(),
        ]))
        .child(timeline_by_agent(d, cx))
        .when(d.live_session_id.is_some(), |c| {
            c.child(panel("Whiteboards", cx).child(div().text_color(muted).child(format!(
                "Live session #{} drove this session; its whiteboard history is not shown in the desktop app (the Live screen shows the current board).",
                d.live_session_id.unwrap_or_default()
            ))))
        })
        .child(tools_panel)
        .children(skills)
        .child(models)
        .child(threads_panel)
        .into_any_element()
}

fn details_panel(
    main: &WeakEntity<Main>,
    state: &Main,
    d: &CcSessionDetail,
    cx: &App,
) -> gpui::Div {
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    let line = |k: &str, v: String| {
        div()
            .flex()
            .gap_2()
            .child(
                div()
                    .w(px(110.))
                    .text_size(px(11.5))
                    .text_color(muted)
                    .child(k.to_string()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .text_size(px(13.1))
                    .text_color(crate::theme::palette(cx).text_h)
                    .child(v),
            )
    };
    let current = match d.assigned_project_id {
        None => "auto (cwd)".to_string(),
        Some(id) => state
            .project_list()
            .iter()
            .find(|p| p.id == id)
            .map(|p| p.name.clone())
            .unwrap_or_else(|| format!("project #{id}")),
    };
    // Only a project with a local path can receive telemetry; the one already
    // assigned stays listed (`assignableProjects`).
    let mut choices: Vec<_> = state
        .project_list()
        .iter()
        .filter(|p| Some(p.id) == d.assigned_project_id || (p.local_path.is_some() && !p.archived))
        .collect();
    choices.sort_by_key(|p| p.name.to_lowercase());
    let toggle = main.clone();
    let select = div()
        .flex()
        .flex_col()
        .gap_1()
        .child(div().flex().items_center().gap_2().child(
            button("cc-session-assign".to_string(), &current, cx).on_click(move |_, _, cx| {
                toggle.update(cx, |m, cx| m.toggle_cc_assigning(cx)).ok();
            }),
        ))
        .when(state.cc_session.assigning, |s| {
            let unassign = main.clone();
            let auto = button("cc-session-unassign".to_string(), "auto (cwd)", cx).on_click(
                move |_, window, cx| {
                    unassign
                        .update(cx, |m, cx| m.assign_cc_session(None, window, cx))
                        .ok();
                },
            );
            s.child(
                div()
                    .id("cc-session-assign-list")
                    .max_h(px(160.))
                    .overflow_y_scroll()
                    .flex()
                    .flex_wrap()
                    .gap_1()
                    .child(auto)
                    .children(choices.iter().map(|p| {
                        let (main, pid) = (main.clone(), p.id);
                        button(format!("cc-session-assign-{pid}"), &p.name, cx).on_click(
                            move |_, window, cx| {
                                main.update(cx, |m, cx| m.assign_cc_session(Some(pid), window, cx))
                                    .ok();
                            },
                        )
                    })),
            )
        });
    panel("Details", cx)
        .child(line("Session id", d.session_id.clone()))
        .child(line("Working dir", d.cwd.clone().unwrap_or("—".into())))
        .child(
            div()
                .flex()
                .gap_2()
                .child(
                    div()
                        .w(px(110.))
                        .text_size(px(11.5))
                        .text_color(muted)
                        .child("Project"),
                )
                .child(select),
        )
        .child(line("Branch", d.git_branch.clone().unwrap_or("—".into())))
        .child(line(
            "Entrypoint",
            d.entrypoint.clone().unwrap_or("—".into()),
        ))
        .child(line("Start", stamp(d.start.as_deref())))
        .child(line("End", stamp(d.end.as_deref())))
        .child(
            div()
                .text_color(muted)
                .child("Costs are estimates from a static price table."),
        )
}

/// A plot-fraction (0..1 of the plot width) of a viewBox x.
fn plot_frac(x: f64) -> f32 {
    ((x - TL_X0) / (TL_X1 - TL_X0)) as f32
}

fn timeline_by_agent(d: &CcSessionDetail, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    let threads = timeline_threads(d);
    let span = span_of(&threads);
    let mut p = panel("Timeline by agent", cx).child(
        tagged(
            "cc-session-gantt-hint".to_string(),
            timeline_hint(&threads, d.duration_minutes),
        )
        .role(Role::Label)
        .text_color(muted)
        .child(timeline_hint(&threads, d.duration_minutes)),
    );
    let Some(span) = span else {
        return p
            .child(
                div()
                    .text_color(muted)
                    .child("No thread in this session carries a timestamp."),
            )
            .into_any_element();
    };
    // The plot's width is fractions of one relative box, so every x is a
    // percentage of it; the label gutter is a fixed column left of it.
    let gutter = px(150.);
    let axis = div().flex().child(div().w(gutter)).child(
        div()
            .flex_1()
            .relative()
            .h(px(16.))
            .text_color(muted)
            .children(
                timeline_ticks(span, 6)
                    .into_iter()
                    .map(|(x, label)| div().absolute().left(relative(plot_frac(x))).child(label)),
            ),
    );
    for (i, t) in threads.iter().enumerate() {
        let is_main = t.agent_id.is_none();
        let name = if is_main {
            "main".to_string()
        } else {
            t.agent.clone().unwrap_or_else(|| "subagent".into())
        };
        let color = model_color(t.model.as_deref());
        let sub = format!(
            "{}, {}",
            t.model
                .as_deref()
                .and_then(short_model)
                .unwrap_or("no model".into()),
            fmt_usd(t.est_cost_usd)
        );
        let plot = div().flex_1().relative().h(px(24.));
        let plot = match timeline_bar(t, span) {
            None => plot.child(div().text_color(muted).child("—")),
            Some(bar) if is_main => {
                let mut plot = plot.child(
                    div()
                        .absolute()
                        .top(px(0.))
                        .h(px(22.))
                        .left(relative(plot_frac(bar.x)))
                        .w(relative(plot_frac(bar.x + bar.w) - plot_frac(bar.x)))
                        .rounded(px(4.))
                        .bg(color.opacity(0.18)),
                );
                for s in timeline_segments(t, span) {
                    plot = plot.child(
                        div()
                            .absolute()
                            .top(px(0.))
                            .h(px(22.))
                            .left(relative(plot_frac(s.x)))
                            .w(relative(plot_frac(s.x + s.w) - plot_frac(s.x)))
                            .rounded(px(3.))
                            .bg(color),
                    );
                }
                match waiting_label(t, span) {
                    Some((x, text)) => plot.child(
                        div()
                            .absolute()
                            .top(px(2.))
                            .left(relative(plot_frac(x)))
                            .text_color(muted)
                            .child(text),
                    ),
                    None => plot,
                }
            }
            Some(bar) => {
                let plot = plot.child(
                    div()
                        .absolute()
                        .top(px(0.))
                        .h(px(22.))
                        .left(relative(plot_frac(bar.x)))
                        .w(relative(plot_frac(bar.x + bar.w) - plot_frac(bar.x)))
                        .rounded(px(4.))
                        .bg(color),
                );
                match note_placement(t, bar) {
                    Some(n) => {
                        let at = plot_frac(n.x);
                        plot.child(
                            div()
                                .absolute()
                                .top(px(2.))
                                .when(n.anchor_end, |d| d.right(relative(1. - at)))
                                .when(!n.anchor_end, |d| d.left(relative(at)))
                                .when(!n.inside, |d| d.text_color(muted))
                                .when(n.inside, |d| d.text_color(crate::theme::palette(cx).bg))
                                .child(n.text),
                        )
                    }
                    None => plot,
                }
            }
        };
        let tip = format!("{name}, {sub}");
        p = p.child(
            tagged(format!("cc-session-gantt-{i}"), tip)
                .role(Role::Label)
                .flex()
                .items_center()
                .child(
                    div()
                        .w(gutter)
                        .flex_none()
                        .pr_2()
                        .truncate()
                        .child(format!("{name} · {sub}")),
                )
                .child(plot),
        );
    }
    p.child(axis).into_any_element()
}

fn timeline_body(main: &WeakEntity<Main>, state: &Main, cx: &App) -> AnyElement {
    let view = &state.cc_session;
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    if let Some(open) = &view.node {
        return node_panel(main, open, cx);
    }
    let Some(graph) = &view.graph else {
        return if view.error.is_none() {
            div().child("Loading…").into_any_element()
        } else {
            div().into_any_element()
        };
    };
    let note = truncation_note(graph);
    let rows = view.rows.clone();
    let head = div()
        .flex()
        .flex_col()
        .gap_1()
        .child(div().text_color(muted).child(format!(
            "{} tokens · ${} est.",
            format_tokens(graph.total_tokens),
            to_fixed(graph.est_cost_usd, 2)
        )))
        .when_some(note, |d, note| d.child(div().text_color(muted).child(note)));
    if rows.is_empty() {
        return div()
            .child(head)
            .child(
                div()
                    .text_color(muted)
                    .child("This session recorded no prompts, tool calls or subagent runs."),
            )
            .into_any_element();
    }
    let (weak, border, hot) = (main.clone(), theme.border, theme.list_active);
    let tints = (theme.primary, theme.foreground, theme.muted_foreground);
    let list = uniform_list("cc-timeline-rows", rows.len(), move |range, _, _| {
        range
            .map(|i| {
                let row = &rows[i];
                let n = &row.node;
                let tint = match n.kind {
                    CcGraphNodeKind::Prompt => tints.0,
                    CcGraphNodeKind::Agent => tints.1,
                    _ => tints.2,
                };
                let label = row_label(row);
                let openable = node_text_target(n);
                let id = format!("cc-timeline-row-{i}");
                let el = tagged(id, label.clone())
                    .h(px(ROW_H))
                    .flex_none()
                    .flex()
                    .items_center()
                    .truncate()
                    .pl(px(8. + 16. * row.indent as f32))
                    .border_l_2()
                    .border_color(tint.opacity(if openable { 1. } else { 0.4 }))
                    .child(label);
                if openable {
                    let (weak, node) = (weak.clone(), n.clone());
                    el.hover(move |s| s.bg(hot).border_color(border))
                        .on_click(move |_, window, cx| {
                            let node = node.clone();
                            weak.update(cx, |m, cx| m.open_cc_node(node, window, cx))
                                .ok();
                        })
                        .into_any_element()
                } else {
                    el.role(Role::Label).into_any_element()
                }
            })
            .collect::<Vec<_>>()
    })
    .size_full()
    .track_scroll(&view.scroll);
    div()
        .flex_1()
        .min_h(px(0.))
        .flex()
        .flex_col()
        .gap_2()
        .child(head)
        .child(div().flex_1().min_h(px(0.)).child(list))
        .into_any_element()
}

/// The open row's full text (`naru cc text`): title, meta, the body verbatim as
/// text; when the transcript is gone, what Naru stored.
fn node_panel(main: &WeakEntity<Main>, open: &OpenNode, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    let node = &open.node;
    let data = match &open.text {
        Some(Ok(t)) => Some(t),
        _ => None,
    };
    let title = data
        .map(|t| t.name.clone())
        .unwrap_or_else(|| node.name.clone());
    let preview = node.description.clone().or_else(|| node.target.clone());
    let model = data
        .and_then(|t| t.model.as_deref())
        .or(node.model.as_deref())
        .and_then(short_model);
    let ts = data
        .and_then(|t| t.ts.clone())
        .or_else(|| node.ts.clone())
        .map(|t| t.replace('T', " ").chars().take(19).collect::<String>());
    let mut meta = vec![format!("{:?}", data.map(|t| t.kind).unwrap_or(node.kind)).to_lowercase()];
    meta.extend(ts);
    meta.extend(model);
    if node.kind != CcGraphNodeKind::Prompt {
        meta.push(format!(
            "{}{} tokens",
            if node.tokens_are_rollup { "" } else { "≈" },
            format_tokens(node.total_tokens)
        ));
    }
    let close = main.clone();
    let body: AnyElement = match &open.text {
        None => div().text_color(muted).child("Loading…").into_any_element(),
        Some(Ok(t)) => div().child(t.text.clone()).into_any_element(),
        Some(Err(e)) if e.unavailable => div()
            .flex()
            .flex_col()
            .gap_1()
            .child(div().text_color(muted).child(
                "The transcript this came from is no longer on disk, so the full text can’t be read. What Naru stored is below.",
            ))
            .child(div().child(preview.unwrap_or_else(|| "No stored preview either.".into())))
            .into_any_element(),
        Some(Err(e)) => div()
            .text_color(theme.danger)
            .child(e.message.clone())
            .into_any_element(),
    };
    tagged("cc-node-text".to_string(), title.clone())
        .role(Role::Group)
        .flex_1()
        .min_h(px(0.))
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    crate::theme::button(
                        tagged("cc-node-text-close".to_string(), "✕ Close"),
                        false,
                        true,
                        cx,
                    )
                    .child("✕")
                    .on_click(move |_, _, cx| {
                        close.update(cx, |m, cx| m.close_cc_node(cx)).ok();
                    }),
                )
                .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(title)),
        )
        .child(div().text_color(muted).child(meta.join(" · ")))
        .child(
            div()
                .id("cc-node-text-body")
                .flex_1()
                .min_h(px(0.))
                .overflow_y_scroll()
                .child(body),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use naru::core::{CcGraphEdge, CcInterval};

    fn tokens(input: i64, output: i64, cache_read: i64, cache_creation: i64) -> CcTokens {
        CcTokens {
            input,
            output,
            cache_read,
            cache_creation,
        }
    }

    fn thread(start: Option<&str>, end: Option<&str>) -> CcSessionThreadStat {
        CcSessionThreadStat {
            agent_id: None,
            agent: None,
            skill: None,
            description: None,
            spawn_depth: None,
            assigned_project_id: None,
            model: None,
            messages: 0,
            tool_calls: 0,
            tokens: tokens(0, 0, 0, 0),
            total_tokens: 0,
            est_cost_usd: 0.,
            start: start.map(Into::into),
            end: end.map(Into::into),
            active: vec![],
        }
    }

    fn node(id: &str, kind: CcGraphNodeKind) -> CcGraphNode {
        CcGraphNode {
            id: id.into(),
            kind,
            name: id.into(),
            target: None,
            model: None,
            tokens: tokens(0, 0, 0, 0),
            total_tokens: 0,
            tokens_are_rollup: false,
            est_cost_usd: 0.,
            ts: None,
            skill: None,
            description: None,
            spawn_depth: None,
            messages: 0,
            tool_calls: 0,
            caller: None,
        }
    }

    fn graph(nodes: Vec<CcGraphNode>, edges: &[(&str, &str)]) -> CcSessionGraph {
        CcSessionGraph {
            session_id: "s".into(),
            cwd: None,
            project: None,
            git_branch: None,
            start: None,
            end: None,
            tokens: tokens(0, 0, 0, 0),
            total_tokens: 0,
            est_cost_usd: 0.,
            nodes,
            edges: edges
                .iter()
                .map(|(f, t)| CcGraphEdge {
                    from: f.to_string(),
                    to: t.to_string(),
                })
                .collect(),
            truncated: false,
            omitted_tool_calls: 0,
            omitted_responses: 0,
            omitted_prompts: 0,
        }
    }

    #[test]
    fn formatters_match_the_web() {
        assert_eq!(fmt_duration(0.), "0m");
        assert_eq!(fmt_duration(0.75), "45s");
        assert_eq!(fmt_duration(12.4), "12m");
        assert_eq!(fmt_duration(144.), "2.4h");
        assert_eq!(format_tokens(231), "231");
        assert_eq!(format_tokens(44_700), "44.7k");
        assert_eq!(format_tokens(-5), "0");
        assert_eq!(format_tokens(1250), "1.3k");
        assert_eq!(fmt_duration(75.), "1.3h");
        assert_eq!(stamp(Some("2026-06-15T01:02:03.000Z")), "2026-06-15 01:02");
        assert_eq!(stamp(None), "—");
    }

    #[test]
    fn ratios_never_divide_by_zero() {
        assert_eq!(cache_hit_ratio(&tokens(0, 5, 0, 0)), 0.);
        assert_eq!(cache_hit_ratio(&tokens(25, 0, 75, 0)), 0.75);
        assert_eq!(tokens_per_minute(600, 0.), 0.);
        assert_eq!(tokens_per_minute(600, 10.), 60.);
    }

    #[test]
    fn token_slices_drop_zero_types() {
        let s = token_slices(&tokens(1, 0, 3, 0));
        assert_eq!(
            s.iter().map(|s| s.0).collect::<Vec<_>>(),
            ["input", "cache read"]
        );
        assert!(token_slices(&tokens(0, 0, 0, 0)).is_empty());
    }

    #[test]
    fn top_tools_folds_the_tail_into_other() {
        let t = |n: &str, c: i64, s: i64| CcSessionToolStat {
            name: n.into(),
            calls: c,
            subagent_calls: s,
        };
        let tools = vec![t("a", 5, 1), t("b", 4, 0), t("c", 3, 2), t("d", 1, 1)];
        assert_eq!(top_tools(&tools, 4).len(), 4);
        let out = top_tools(&tools, 2);
        assert_eq!(out.len(), 3);
        assert_eq!(out[2].name, "other (2)");
        assert_eq!((out[2].calls, out[2].subagent_calls), (4, 3));
    }

    #[test]
    fn ts_ms_parses_utc_stamps_and_rejects_junk() {
        assert_eq!(ts_ms(Some("1970-01-01T00:00:00Z")), Some(0));
        assert_eq!(ts_ms(Some("1970-01-02T00:00:01.5Z")), Some(86_401_500));
        assert_eq!(
            ts_ms(Some("2026-06-15T01:00:00.000Z")),
            Some(1_781_485_200_000)
        );
        // Leap day, and a stamp without a zone or fraction.
        assert_eq!(
            ts_ms(Some("2024-03-01T00:00:00")).unwrap()
                - ts_ms(Some("2024-02-28T00:00:00")).unwrap(),
            2 * 86_400_000
        );
        assert_eq!(ts_ms(None), None);
        assert_eq!(ts_ms(Some("soon")), None);
        assert_eq!(ts_ms(Some("2026-13-01T00:00:00Z")), None);
        assert_eq!(ts_ms(Some("99999999999-01-01T00:00:00Z")), None);
        assert_eq!(ts_ms(Some("10000-01-01T00:00:00Z")), None);
    }

    fn at(min: i64) -> String {
        format!("2026-06-15T01:{min:02}:00.000Z")
    }

    #[test]
    fn timeline_threads_order_by_start_with_unstamped_last() {
        let mut d = detail_with(&[]);
        let mut a = thread(Some(&at(5)), Some(&at(6)));
        a.agent_id = Some("late".into());
        let mut b = thread(Some(&at(1)), Some(&at(2)));
        b.agent_id = Some("early".into());
        let mut c = thread(None, None);
        c.agent_id = Some("none".into());
        d.agents = vec![c, a, b];
        let ids: Vec<_> = timeline_threads(&d)
            .iter()
            .map(|t| t.agent_id.clone())
            .collect();
        assert_eq!(
            ids,
            [
                None,
                Some("early".into()),
                Some("late".into()),
                Some("none".into())
            ]
        );
    }

    fn detail_with(agents: &[CcSessionThreadStat]) -> CcSessionDetail {
        CcSessionDetail {
            session_id: "s".into(),
            cwd: None,
            project: None,
            git_branch: None,
            entrypoint: None,
            assigned_project_id: None,
            start: None,
            end: None,
            duration_minutes: 10.,
            used_subagent: false,
            live_session_id: None,
            live_board_count: None,
            tokens: tokens(0, 0, 0, 0),
            total_tokens: 0,
            est_cost_usd: 0.,
            messages: 0,
            tool_calls: 0,
            agent_runs: 0,
            main: thread(None, None),
            agents: agents.to_vec(),
            models: vec![],
            tools: vec![],
            skills: vec![],
            activity: vec![],
        }
    }

    #[test]
    fn span_and_x_clamp_to_the_plot() {
        let a = thread(Some(&at(0)), Some(&at(10)));
        let b = thread(None, Some(&at(20)));
        let none = thread(None, None);
        assert_eq!(span_of(&[&none]), None);
        let span = span_of(&[&a, &b, &none]).unwrap();
        assert_eq!(span.to - span.from, 20 * 60_000);
        assert_eq!(timeline_x(span.from - 5, span), TL_X0);
        assert_eq!(timeline_x(span.to + 5, span), TL_X1);
        assert_eq!(
            timeline_x(span.from + 10 * 60_000, span),
            (TL_X0 + TL_X1) / 2.
        );
        // A span of no width collapses to the left edge.
        let flat = Span { from: 5, to: 5 };
        assert_eq!(timeline_x(5, flat), TL_X0);
        assert_eq!(timeline_ticks(flat, 6).len(), 1);
        assert_eq!(timeline_ticks(span, 6).len(), 6);
        assert_eq!(timeline_ticks(span, 6)[0].1, "01:00");
        assert_eq!(timeline_ticks(span, 6)[5].1, "01:20");
    }

    #[test]
    fn bars_are_at_least_two_wide_and_stay_inside_the_plot() {
        let span = Span {
            from: 0,
            to: 1_000_000,
        };
        let mut t = thread(Some("1970-01-01T00:16:40Z"), Some("1970-01-01T00:16:40Z"));
        // An instant at the very end of the span is nudged left, not shrunk.
        let bar = timeline_bar(&t, span).unwrap();
        assert_eq!(bar.w, 2.);
        assert_eq!(bar.x, TL_X1 - 2.);
        t.end = None;
        assert_eq!(timeline_bar(&t, span), None);
    }

    #[test]
    fn active_and_waiting_seconds_split_the_span() {
        let mut t = thread(Some(&at(0)), Some(&at(10)));
        t.active = vec![
            CcInterval {
                start: at(0),
                end: at(2),
            },
            CcInterval {
                start: at(8),
                end: at(10),
            },
        ];
        assert_eq!(active_seconds(&t), 240.);
        assert_eq!(waiting_seconds(&t), 360.);
        assert_eq!(thread_minutes(&t), 10.);
        let span = span_of(&[&t]).unwrap();
        assert_eq!(timeline_segments(&t, span).len(), 2);
        let gap = largest_waiting_gap(&t, span).unwrap();
        assert!(gap.w > 400. && gap.w < 500., "{gap:?}");
        let (x, text) = waiting_label(&t, span).unwrap();
        assert_eq!(text, "waiting on subagents, 6m");
        assert!(x > TL_X0 && x < TL_X1);
        // Covered bar: no gap, no label.
        t.active = vec![CcInterval {
            start: at(0),
            end: at(10),
        }];
        assert_eq!(largest_waiting_gap(&t, span), None);
        assert_eq!(waiting_label(&t, span), None);
        // No stamps: nothing is waiting.
        assert_eq!(waiting_seconds(&thread(None, None)), 0.);
    }

    #[test]
    fn hint_says_what_main_did() {
        let mut main = thread(Some(&at(0)), Some(&at(10)));
        main.active = vec![CcInterval {
            start: at(0),
            end: at(10),
        }];
        let hint = timeline_hint(&[&main], 10.);
        assert_eq!(hint, "1 thread over 10m. Main was working throughout.");
        main.active = vec![CcInterval {
            start: at(0),
            end: at(4),
        }];
        let sub = thread(None, None);
        assert_eq!(
            timeline_hint(&[&main, &sub], 10.),
            "2 threads over 10m. Main was active for 4m and waited 6m on its subagents."
        );
    }

    #[test]
    fn a_note_never_enters_the_label_gutter_and_is_trimmed_to_fit() {
        let mut t = thread(Some(&at(0)), Some(&at(10)));
        t.description = Some("look around the repository for the thing".into());
        // A short bar at the left: the note goes to its right, in full.
        let n = note_placement(&t, Rect { x: 180., w: 20. }).unwrap();
        assert!(!n.inside && !n.anchor_end);
        assert_eq!(n.text, "10m · look around the repository for the thing");
        // A bar filling the plot: only inside is wide enough, and it is cut.
        let n = note_placement(
            &t,
            Rect {
                x: TL_X0,
                w: TL_X1 - TL_X0,
            },
        )
        .unwrap();
        assert!(n.inside);
        assert!(n.x >= TL_X0);
        // A bar at the right edge puts a note that fits to its left, ending at x.
        let n = note_placement(&t, Rect { x: 900., w: 80. }).unwrap();
        assert!(n.anchor_end && n.x >= TL_X0 && n.x < 900.);
        // Too narrow even for the duration: nothing.
        t.description = None;
        let tiny = Rect { x: TL_X0, w: 2. };
        // Right slot still has room here, so the note is beside the bar.
        assert!(!note_placement(&t, tiny).unwrap().inside);
    }

    #[test]
    fn model_colors_key_on_the_family() {
        let opus = model_color(Some("claude-opus-5[1m]"));
        assert_eq!(opus, model_color(Some("claude-opus-4-8")));
        assert_ne!(opus, model_color(Some("claude-sonnet-5-5")));
        assert_eq!(model_color(None), hsla(0., 0., 0.5, 1.));
        // An unknown family is stable and never lands on a shipping colour.
        let x = model_color(Some("claude-zeta-1"));
        assert_eq!(x, model_color(Some("zeta-2")));
        for known in ["opus", "sonnet", "haiku", "fable"] {
            assert_ne!(x, model_color(Some(known)));
        }
        assert_eq!(model_family(Some("claude-opus-5[1m]")).unwrap(), "opus");
    }

    #[test]
    fn rows_put_each_agent_header_before_its_own_thread() {
        // root -> tool:a (main) ; root -> tool:t -> agent:x -> tool:b (in x).
        let nodes = vec![
            node("session", CcGraphNodeKind::Session),
            node("prompt:p", CcGraphNodeKind::Prompt),
            node("tool:a", CcGraphNodeKind::Tool),
            node("tool:t", CcGraphNodeKind::Tool),
            node("tool:b", CcGraphNodeKind::Tool),
            node("tool:c", CcGraphNodeKind::Tool),
            node("agent:x", CcGraphNodeKind::Agent),
            node("agent:empty", CcGraphNodeKind::Agent),
        ];
        let g = graph(
            nodes,
            &[
                ("session", "prompt:p"),
                ("session", "tool:a"),
                ("session", "tool:t"),
                ("tool:t", "agent:x"),
                ("agent:x", "tool:b"),
                ("agent:x", "tool:c"),
                ("tool:t", "agent:empty"),
                // An edge to an unknown node is ignored.
                ("ghost", "tool:a"),
            ],
        );
        let threads = thread_of(&g);
        assert_eq!(threads["tool:b"].as_deref(), Some("agent:x"));
        assert_eq!(threads["agent:x"], None);
        assert_eq!(threads["tool:a"], None);
        let rows = timeline_rows(&g);
        let ids: Vec<_> = rows.iter().map(|r| r.node.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "prompt:p",
                "tool:a",
                "tool:t",
                "agent:x",
                "tool:b",
                "tool:c",
                "agent:empty"
            ]
        );
        let indents: Vec<_> = rows.iter().map(|r| r.indent).collect();
        assert_eq!(indents, [0, 0, 0, 0, 1, 1, 0]);
    }

    #[test]
    fn a_cyclic_graph_does_not_hang() {
        let g = graph(
            vec![
                node("agent:a", CcGraphNodeKind::Agent),
                node("agent:b", CcGraphNodeKind::Agent),
            ],
            &[("agent:a", "agent:b"), ("agent:b", "agent:a")],
        );
        assert_eq!(timeline_rows(&g).len(), 2);
    }

    #[test]
    fn only_resolvable_rows_open_their_text() {
        assert!(!node_text_target(&node(
            "session",
            CcGraphNodeKind::Session
        )));
        assert!(node_text_target(&node("msg:1", CcGraphNodeKind::Response)));
        assert!(node_text_target(&node("tool:1", CcGraphNodeKind::Skill)));
        assert!(node_text_target(&node("agent:1", CcGraphNodeKind::Agent)));
        assert!(node_text_target(&node("prompt:1", CcGraphNodeKind::Prompt)));
        assert!(!node_text_target(&node("weird:1", CcGraphNodeKind::Tool)));
    }

    #[test]
    fn a_row_reads_clock_name_body_model_tokens() {
        let mut n = node("tool:1", CcGraphNodeKind::Tool);
        n.name = "Bash".into();
        n.ts = Some("2026-06-15T01:02:03.000Z".into());
        n.target = Some("ls".into());
        n.model = Some("claude-opus-4-8".into());
        n.total_tokens = 1500;
        let row = TimelineRow {
            node: n.clone(),
            thread_id: None,
            indent: 0,
        };
        assert_eq!(row_label(&row), "01:02:03 Bash ls opus-4-8 ≈1.5k");
        // An agent's description takes the target's place; a rollup has no ≈.
        n.kind = CcGraphNodeKind::Agent;
        n.description = Some("look".into());
        n.tokens_are_rollup = true;
        let row = TimelineRow {
            node: n.clone(),
            thread_id: None,
            indent: 0,
        };
        assert_eq!(row_label(&row), "01:02:03 Bash look opus-4-8 1.5k");
        // A prompt carries no tokens of its own.
        n.kind = CcGraphNodeKind::Prompt;
        let row = TimelineRow {
            node: n,
            thread_id: None,
            indent: 0,
        };
        assert!(row_label(&row).ends_with("opus-4-8"));
    }

    #[test]
    fn truncation_names_only_the_counters_that_fired() {
        let mut g = graph(vec![node("tool:1", CcGraphNodeKind::Tool)], &[]);
        assert_eq!(truncation_note(&g), None);
        g.truncated = true;
        g.omitted_tool_calls = 1200;
        assert_eq!(
            truncation_note(&g).unwrap(),
            "Showing the first 1 tool calls — 1,200 omitted. Every subagent is shown."
        );
        g.omitted_responses = 3;
        let note = truncation_note(&g).unwrap();
        assert!(note.contains("0 responses — 3 omitted."));
        assert!(!note.contains("prompts"));
    }

    #[test]
    fn kpis_carry_the_raw_values() {
        let mut d = detail_with(&[]);
        d.total_tokens = 1_234_567;
        d.est_cost_usd = 1.5;
        d.messages = 12;
        d.tool_calls = 7;
        d.agent_runs = 2;
        d.duration_minutes = 12.34;
        d.tokens = tokens(25, 0, 75, 0);
        let by = |n: &str| kpis(&d).into_iter().find(|k| k.name == n).unwrap();
        assert_eq!(by("tokens").label, "1234567");
        assert_eq!(by("tokens").value, "1.23M");
        assert_eq!(by("cost").label, "1.50");
        assert_eq!(by("messages").label, "12");
        assert_eq!(by("tool-calls").label, "7");
        assert_eq!(by("agent-runs").label, "2");
        assert_eq!(by("duration").label, "12.3");
        assert_eq!(by("cache-hit").label, "75.0%");
    }
}
