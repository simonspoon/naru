//! The Agent watcher's geometry (task 2906): a port of the pure half of
//! `frontend/src/agentOrbit.ts`. Where each running job sits on the ring, where
//! its sub-agent dots cluster, how the queue groups by project and what the auto
//! fit shows. The screen (`watcher.rs`) only draws it.
//!
//! The feed's own types (`OrbitJob` and friends) are not nameable outside
//! naru's `core`, so [`Feed`] holds this module's mirror of the fields the map
//! reads, filled by `watcher.rs`. Everything is in the web's 1000 x 1000 map
//! units, Naru at the centre, angle 0 at the top, clockwise.
//!
//! Not ported: the label boost for a small tab (`textBoost`/`safeBoost`), pan and
//! zoom (`zoomView`, `panView`), hover message history and tool bursts.

use std::f64::consts::PI;

/// The map is `VIEW` x `VIEW` with Naru at (`C`, `C`).
pub const VIEW: f64 = 1000.0;
pub const C: f64 = VIEW / 2.0;
pub const NARU_R: f64 = 80.0;
/// Jobs sit between `RING_MIN` (just started) and `RING` (hours old) from Naru.
pub const RING: f64 = 280.0;
pub const RING_MIN: f64 = 170.0;
pub const NODE_R: f64 = 46.0;
/// Where a job's sub-agent dots sit, however close in the job is.
pub const DOT_RING: f64 = 440.0;
/// A job nearer Naru than this carries its label on the outer side.
const LABEL_OUT_BELOW: f64 = 240.0;
pub const DOT_R: f64 = 14.0;
/// Font sizes in map units: a job's title, its `project · stage` line, a dot's label.
pub const TITLE_PX: f64 = 26.0;
pub const SUB_PX: f64 = 21.0;
pub const DOT_PX: f64 = 20.0;
const DOT_STEP: f64 = 14.0 * PI / 180.0;
const NARU_DOT_STEP: f64 = 22.0 * PI / 180.0;
const CLUSTER_GAP: f64 = 30.0 * PI / 180.0;
const MAX_DOTS: usize = 6;
/// Age at which a session reaches the outer edge; anything older stays there.
pub const AGE_FULL_S: f64 = 4.0 * 3600.0;
/// How far the inner edge moves out per relax step.
const RELAX_STEP: f64 = 15.0;
/// Naru's painted disc, glow included, as the overlap test keeps clear of it.
pub const NARU_CLEAR: f64 = NARU_R + 12.0;
/// The smallest square a fit may show, so a near-empty map is not blown up.
pub const FIT_MIN: f64 = 700.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pt {
    pub x: f64,
    pub y: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x0: f64,
    pub y0: f64,
    pub x1: f64,
    pub y1: f64,
}

/// One recent tool call of a node (`OrbitTool`, naru task 2568): what the map
/// bursts out of it. `at` is the `tool_use` time (Unix seconds).
#[derive(Clone, Debug, PartialEq)]
pub struct Tool {
    pub at: i64,
    pub name: String,
    pub summary: String,
    pub error: bool,
}

/// A sub-agent (`OrbitAgent`).
#[derive(Clone, Debug, PartialEq)]
pub struct Agent {
    pub key: String,
    pub role: String,
    pub label: String,
    pub detail: Option<String>,
    /// `working`, `waiting` or `done`.
    pub state: String,
    pub started_at: Option<i64>,
    pub last_event_at: Option<i64>,
    /// Its tool calls of the last `orbit::TOOL_SECS`, oldest first.
    pub tools: Vec<Tool>,
}

/// A running job (`OrbitJob`).
#[derive(Clone, Debug, PartialEq)]
pub struct Job {
    /// `task` or `workflow`.
    pub kind: String,
    pub id: i64,
    pub workflow_id: Option<i64>,
    pub title: String,
    pub project_id: Option<i64>,
    pub project_name: Option<String>,
    pub color: String,
    pub stage: String,
    /// `working`, `waiting`, `stalled` or `idle`.
    pub state: String,
    pub started_at: Option<i64>,
    pub agents: Vec<Agent>,
    /// The Claude Code session working it, when one was matched (the hover
    /// block's transcript).
    pub session_id: Option<String>,
    /// Its sessions' own tool calls of the last `orbit::TOOL_SECS`.
    pub tools: Vec<Tool>,
}

/// A queued task or timed workflow (`OrbitQueued`).
#[derive(Clone, Debug, PartialEq)]
pub struct Queued {
    pub kind: String,
    pub id: i64,
    pub title: String,
    pub project_id: Option<i64>,
    pub project_name: Option<String>,
    pub color: String,
    pub blocked: bool,
}

/// A project the feed names (`OrbitProject`).
#[derive(Clone, Debug, PartialEq)]
pub struct Project {
    pub id: i64,
    pub name: String,
    pub color: String,
}

/// The feed (`AgentOrbit`) as the screen holds it.
#[derive(Clone, Debug, PartialEq)]
pub struct Feed {
    pub now: i64,
    pub naru_active: bool,
    pub naru_state: String,
    pub naru_agents: Vec<Agent>,
    /// Naru's own session's tool calls of the last `orbit::TOOL_SECS`.
    pub naru_tools: Vec<Tool>,
    /// The conversation's newest turns, `(role, text)`, `role` `user` or `naru`.
    pub naru_recent: Vec<(String, String)>,
    pub agents_available: bool,
    pub jobs: Vec<Job>,
    pub queue: Vec<Queued>,
    pub projects: Vec<Project>,
}

/// A point `r` from the centre at angle `a` (radians, 0 = top, clockwise).
pub fn polar(r: f64, a: f64) -> Pt {
    Pt {
        x: C + r * a.sin(),
        y: C - r * a.cos(),
    }
}

/// Job `i` of `n`, evenly spaced clockwise from the top. From seven on the
/// ring turns half a step, so no job sits level with Naru.
pub fn job_angle(i: usize, n: usize) -> f64 {
    2.0 * PI * (i as f64 + if n >= 7 { 0.5 } else { 0.0 }) / n.max(1) as f64
}

/// How many sub-agent dots one cluster can show with `n` clusters on the ring.
pub fn max_dots(n: usize, step: f64) -> usize {
    let room = 2.0 * PI / n.max(1) as f64 - CLUSTER_GAP;
    ((room / step).floor() as i64 + 1).clamp(1, MAX_DOTS as i64) as usize
}

/// Distance from Naru for something `age` seconds old: log-scaled
/// (1 min ~ 13 %, 5 min ~ 33 %, 30 min ~ 63 %, 1 h ~ 75 %, 4 h and up = 100 %).
pub fn age_radius(age: Option<f64>, min: f64, max: f64) -> f64 {
    let a = age.unwrap_or(0.0).max(0.0);
    let t = ((a / 60.0).ln_1p() / (AGE_FULL_S / 60.0).ln_1p()).min(1.0);
    min + t * (max - min)
}

/// `s` cut to `max` characters with an ellipsis.
pub fn clip(s: &str, max: usize) -> String {
    let t = s.trim();
    if t.chars().count() <= max {
        return t.to_string();
    }
    let cut: String = t.chars().take(max.saturating_sub(1)).collect();
    format!("{}…", cut.trim_end())
}

/// Title length budget: fewer characters as the ring gets crowded.
pub fn title_chars(n: usize) -> usize {
    match n {
        0..=5 => 16,
        6 => 14,
        _ => 11,
    }
}

/// A job's second line: what it is doing, in one or two words.
pub fn stage_text(job: &Job) -> String {
    match job.state.as_str() {
        "waiting" => "needs you".into(),
        "stalled" => "stalled".into(),
        "idle" => "idle".into(),
        _ => match job.stage.as_str() {
            "recon" => "looking".into(),
            "plan" => "planning".into(),
            "build" => "building".into(),
            "review" => "reviewing".into(),
            "verify" => "testing".into(),
            "working" => "working".into(),
            other => other.to_lowercase(),
        },
    }
}

/// A dot's label: its role (a workflow step: its node title), ticked when done.
pub fn dot_text(job: &Job, agent: &Agent) -> String {
    let word = if job.kind == "workflow" {
        clip(&agent.label, 8)
    } else {
        agent.role.clone()
    };
    if agent.state == "done" {
        format!("{word} ✓")
    } else {
        word
    }
}

/// The `k` agents a job shows: everything unfinished first, then the newest
/// done, in feed order.
pub fn visible_agents(agents: &[Agent], k: usize) -> Vec<&Agent> {
    if agents.len() <= k {
        return agents.iter().collect();
    }
    let rank = |a: &Agent| usize::from(a.state == "done");
    let mut picked: Vec<(usize, &Agent)> = agents.iter().enumerate().collect();
    picked.sort_by(|(i, a), (j, b)| {
        rank(a)
            .cmp(&rank(b))
            .then(
                b.last_event_at
                    .unwrap_or(0)
                    .cmp(&a.last_event_at.unwrap_or(0)),
            )
            .then(j.cmp(i))
    });
    picked.truncate(k);
    picked.sort_by_key(|(i, _)| *i);
    picked.into_iter().map(|(_, a)| a).collect()
}

/// A rough text box (width is estimated per glyph; the middle anchor).
pub fn text_box(x: f64, baseline: f64, text: &str, px: f64) -> Rect {
    let w = text.chars().count() as f64 * px * 0.58;
    let x0 = x - w / 2.0;
    Rect {
        x0,
        y0: baseline - px * 0.8,
        x1: x0 + w,
        y1: baseline + px * 0.25,
    }
}

pub fn circle_box(p: Pt, r: f64) -> Rect {
    Rect {
        x0: p.x - r,
        y0: p.y - r,
        x1: p.x + r,
        y1: p.y + r,
    }
}

pub fn overlaps(a: &Rect, b: &Rect) -> bool {
    a.x0 < b.x1 && b.x0 < a.x1 && a.y0 < b.y1 && b.y0 < a.y1
}

/// Whether the disc of radius `r` at `p` meets box `b`.
pub fn disc_overlaps(p: Pt, r: f64, b: &Rect) -> bool {
    let dx = p.x - b.x0.max(p.x.min(b.x1));
    let dy = p.y - b.y0.max(p.y.min(b.y1));
    dx * dx + dy * dy < r * r
}

#[derive(Clone, Debug, PartialEq)]
pub struct DotLayout {
    pub agent: Agent,
    pub at: Pt,
    pub text: String,
    pub text_y: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct JobLayout {
    pub job: Job,
    pub at: Pt,
    pub title: String,
    pub sub: String,
    /// Baselines of the title and the `project · stage` line.
    pub title_y: f64,
    pub sub_y: f64,
    pub dots: Vec<DotLayout>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct OrbitLayout {
    pub jobs: Vec<JobLayout>,
    pub naru: Vec<DotLayout>,
}

/// Places every job, and Naru's own sub-agents. A job's distance from Naru is
/// its age at `now`; its dots stay on `DOT_RING`, on its outer side; Naru's
/// agents take one more slot after the jobs, each dot at its own age. When the
/// full age range would paint two things over each other the range is narrowed
/// towards the ring step by step.
pub fn layout_orbit(jobs: &[Job], naru_agents: &[Agent], now: i64) -> OrbitLayout {
    let mut min = RING_MIN;
    let mut layout = place_all(jobs, naru_agents, now, min);
    while clashes(&layout) && min < RING {
        min = RING.min(min + RELAX_STEP);
        layout = place_all(jobs, naru_agents, now, min);
    }
    layout
}

fn is_fixed(part: &str) -> bool {
    part == "naru" || part.starts_with("dot")
}

/// Whether anything that moves with age meets another painted box or leaves
/// the map. Naru's disc and the jobs' dots on `DOT_RING` never move, so a
/// clash between two of them is one narrowing cannot fix, and is ignored.
pub fn clashes(layout: &OrbitLayout) -> bool {
    let boxes = layout_boxes(layout);
    boxes.iter().enumerate().any(|(i, p)| {
        let b = &p.box_;
        if !is_fixed(&p.part) && (b.x0 < 0.0 || b.y0 < 0.0 || b.x1 > VIEW || b.y1 > VIEW) {
            return true;
        }
        boxes[i + 1..].iter().any(|q| {
            if is_fixed(&p.part) && is_fixed(&q.part) {
                false
            } else if p.part == "naru" {
                disc_overlaps(Pt { x: C, y: C }, NARU_CLEAR, &q.box_)
            } else {
                overlaps(b, &q.box_)
            }
        })
    })
}

fn place_all(jobs: &[Job], naru_agents: &[Agent], now: i64, min: f64) -> OrbitLayout {
    let n = jobs.len() + usize::from(!naru_agents.is_empty());
    let k = max_dots(n, DOT_STEP);
    let chars = title_chars(n);
    let age = |started: Option<i64>| started.map(|s| (now - s) as f64);
    let placed = jobs
        .iter()
        .enumerate()
        .map(|(i, job)| {
            let a = job_angle(i, n);
            let r = age_radius(age(job.started_at), min, RING);
            let at = polar(r, a);
            // Inner side normally; a node close in has no room there, so its
            // label goes to the outer side.
            let inner = r >= LABEL_OUT_BELOW;
            let below = (at.y <= C + 1.0) == inner;
            let title_y = if below {
                at.y + NODE_R + 30.0
            } else {
                at.y - NODE_R - 36.0
            };
            let shown = visible_agents(&job.agents, k);
            let count = shown.len();
            let dots = shown
                .into_iter()
                .enumerate()
                .map(|(j, agent)| {
                    let da = a + (j as f64 - (count as f64 - 1.0) / 2.0) * DOT_STEP;
                    let p = polar(DOT_RING, da);
                    DotLayout {
                        agent: agent.clone(),
                        at: p,
                        text: dot_text(job, agent),
                        text_y: p.y + DOT_R + 24.0,
                    }
                })
                .collect();
            let sub = [
                job.project_name.clone().unwrap_or_default(),
                stage_text(job),
            ]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
            JobLayout {
                job: job.clone(),
                at,
                title: clip(&job.title, chars),
                sub: clip(&sub, chars + if n <= 5 { 6 } else { 4 }),
                title_y,
                sub_y: title_y + 26.0,
                dots,
            }
        })
        .collect();
    let a = job_angle(jobs.len(), n);
    let shown = visible_agents(naru_agents, max_dots(n, NARU_DOT_STEP));
    let count = shown.len();
    let naru = shown
        .into_iter()
        .enumerate()
        .map(|(j, agent)| {
            let r = age_radius(age(agent.started_at), min, RING);
            let p = polar(
                r,
                a + (j as f64 - (count as f64 - 1.0) / 2.0) * NARU_DOT_STEP,
            );
            let text = if agent.state == "done" {
                format!("{} ✓", agent.role)
            } else {
                agent.role.clone()
            };
            DotLayout {
                agent: agent.clone(),
                at: p,
                text,
                text_y: p.y + DOT_R + 24.0,
            }
        })
        .collect();
    OrbitLayout { jobs: placed, naru }
}

/// One painted box of a layout, tagged with its owner (a job index, or -1 for
/// Naru and its agents) and part name.
pub struct Part {
    pub owner: i64,
    pub part: String,
    pub box_: Rect,
}

/// Every box a layout paints, for the overlap test and the fit.
pub fn layout_boxes(layout: &OrbitLayout) -> Vec<Part> {
    let part = |owner: i64, part: String, box_: Rect| Part { owner, part, box_ };
    let mut out = vec![part(
        -1,
        "naru".into(),
        circle_box(Pt { x: C, y: C }, NARU_R + 12.0),
    )];
    for (j, d) in layout.naru.iter().enumerate() {
        out.push(part(
            -1,
            format!("naru-dot{j}"),
            circle_box(d.at, DOT_R + 4.0),
        ));
        out.push(part(
            -1,
            format!("naru-dot{j}-text"),
            text_box(d.at.x, d.text_y, &d.text, DOT_PX),
        ));
    }
    for (i, l) in layout.jobs.iter().enumerate() {
        let i = i as i64;
        out.push(part(i, "node".into(), circle_box(l.at, NODE_R + 4.0)));
        out.push(part(
            i,
            "title".into(),
            text_box(l.at.x, l.title_y, &l.title, TITLE_PX),
        ));
        out.push(part(
            i,
            "sub".into(),
            text_box(l.at.x, l.sub_y, &l.sub, SUB_PX),
        ));
        for (j, d) in l.dots.iter().enumerate() {
            out.push(part(i, format!("dot{j}"), circle_box(d.at, DOT_R + 4.0)));
            out.push(part(
                i,
                format!("dot{j}-text"),
                text_box(d.at.x, d.text_y, &d.text, DOT_PX),
            ));
        }
    }
    out
}

#[derive(Clone, Debug, PartialEq)]
pub struct QueueGroup {
    pub key: String,
    pub name: String,
    pub color: String,
    pub workflow: bool,
    pub items: Vec<Queued>,
}

/// Queued tasks under one heading per project (project-list order), then every
/// workflow under one grey "Workflows" heading. Empty groups are dropped.
pub fn group_queue(queue: &[Queued], projects: &[Project]) -> Vec<QueueGroup> {
    let mut groups: Vec<QueueGroup> = projects
        .iter()
        .map(|p| QueueGroup {
            key: format!("p{}", p.id),
            name: p.name.clone(),
            color: p.color.clone(),
            workflow: false,
            items: Vec::new(),
        })
        .collect();
    let mut flows = QueueGroup {
        key: "workflows".into(),
        name: "Workflows".into(),
        color: String::new(),
        workflow: true,
        items: Vec::new(),
    };
    for q in queue {
        if q.kind == "workflow" {
            flows.items.push(q.clone());
            continue;
        }
        let key = format!(
            "p{}",
            q.project_id
                .map_or_else(|| "none".to_string(), |id| id.to_string())
        );
        let at = match groups.iter().position(|g| g.key == key) {
            Some(at) => at,
            None => {
                groups.push(QueueGroup {
                    key,
                    name: q
                        .project_name
                        .clone()
                        .unwrap_or_else(|| "No project".into()),
                    color: q.color.clone(),
                    workflow: false,
                    items: Vec::new(),
                });
                groups.len() - 1
            }
        };
        groups[at].items.push(q.clone());
    }
    if !flows.items.is_empty() {
        groups.push(flows);
    }
    groups.retain(|g| !g.items.is_empty());
    groups
}

/// Percent of `used` over `total`, `None` when either is unknown or total is 0.
pub fn pct(used: Option<f64>, total: Option<f64>) -> Option<f64> {
    match (used, total) {
        (Some(u), Some(t)) if t > 0.0 => Some(u / t * 100.0),
        _ => None,
    }
}

/// The centre's state word: `naru.state` while a live session runs, else `idle`.
pub fn naru_indicator(active: bool, state: &str) -> &'static str {
    if !active {
        return "idle";
    }
    match state {
        "speaking" => "speaking",
        "working" => "working",
        "resting" => "resting",
        "listening" => "listening",
        _ => "idle",
    }
}

/// The visible region of the map, in map units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewBox {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// A view showing every box with `pad` around it, centred, at least `FIT_MIN` across.
pub fn fit_view(boxes: &[Rect], pad: f64) -> ViewBox {
    if boxes.is_empty() {
        return ViewBox {
            x: 0.0,
            y: 0.0,
            w: VIEW,
            h: VIEW,
        };
    }
    let x0 = boxes.iter().map(|b| b.x0).fold(f64::INFINITY, f64::min) - pad;
    let y0 = boxes.iter().map(|b| b.y0).fold(f64::INFINITY, f64::min) - pad;
    let x1 = boxes.iter().map(|b| b.x1).fold(f64::NEG_INFINITY, f64::max) + pad;
    let y1 = boxes.iter().map(|b| b.y1).fold(f64::NEG_INFINITY, f64::max) + pad;
    let w = (x1 - x0).max(FIT_MIN);
    let h = (y1 - y0).max(FIT_MIN);
    ViewBox {
        x: (x0 + x1 - w) / 2.0,
        y: (y0 + y1 - h) / 2.0,
        w,
        h,
    }
}

/// Zoom limits, as the narrowest and widest view (map units), as the web's
/// `VIEW_MIN` / `VIEW_MAX`.
pub const VIEW_MIN: f64 = 200.0;
pub const VIEW_MAX: f64 = 4.0 * VIEW;

/// `v` zoomed by `factor` (>1 in) about `at`, which stays put on screen; the
/// factor is cut so the view stays within `VIEW_MIN`..`VIEW_MAX` across.
pub fn zoom_view(v: ViewBox, factor: f64, at: Pt) -> ViewBox {
    let big = v.w.max(v.h);
    let small = v.w.min(v.h);
    let f = factor.max(big / VIEW_MAX).min(small / VIEW_MIN);
    ViewBox {
        x: at.x - (at.x - v.x) / f,
        y: at.y - (at.y - v.y) / f,
        w: v.w / f,
        h: v.h / f,
    }
}

/// `v` dragged by `dx`, `dy` map units (the content moves with the pointer).
pub fn pan_view(v: ViewBox, dx: f64, dy: f64) -> ViewBox {
    ViewBox {
        x: v.x - dx,
        y: v.y - dy,
        ..v
    }
}

/// The zoom factor of a wheel step of `dy` pixels (the web's `exp(-px * k)`,
/// with the finer `0.002` for a plain wheel and `0.01` for a ctrl-wheel pinch).
pub fn wheel_factor(dy: f64, pinch: bool) -> f64 {
    (-dy * if pinch { 0.01 } else { 0.002 }).exp()
}

/// Everything the orbit paints, the ring included, for a fit.
pub fn orbit_boxes(layout: &OrbitLayout) -> Vec<Rect> {
    let mut out = vec![circle_box(Pt { x: C, y: C }, RING)];
    out.extend(layout_boxes(layout).into_iter().map(|p| p.box_));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 100_000;

    fn agent(role: &str, state: &str, at: i64) -> Agent {
        Agent {
            key: format!("{role}-{at}"),
            role: role.into(),
            label: role.into(),
            detail: None,
            state: state.into(),
            started_at: Some(at),
            last_event_at: Some(at),
            tools: Vec::new(),
        }
    }

    fn job(id: i64, started: Option<i64>) -> Job {
        Job {
            kind: "task".into(),
            id,
            workflow_id: None,
            title: "A fairly long task title that will be clipped".into(),
            project_id: Some(2),
            project_name: Some("naru-audio".into()),
            color: "#3fb950".into(),
            stage: "build".into(),
            state: "working".into(),
            started_at: started,
            session_id: None,
            tools: Vec::new(),
            agents: vec![
                agent("recon", "done", 1),
                agent("build", "done", 2),
                agent("review", "done", 3),
                agent("test", "working", 4),
                agent("check", "waiting", 5),
                agent("build", "done", 6),
            ],
        }
    }

    fn queued(id: i64, project: i64, name: &str) -> Queued {
        Queued {
            kind: "task".into(),
            id,
            title: format!("T{id}"),
            project_id: Some(project),
            project_name: Some(name.into()),
            color: "#3fb950".into(),
            blocked: false,
        }
    }

    fn naru_agents() -> Vec<Agent> {
        vec![
            agent("agent", "working", NOW - 30),
            agent("agent", "done", NOW - 4000),
            agent("review", "waiting", NOW - 600),
        ]
    }

    fn dist(p: Pt) -> f64 {
        (p.x - C).hypot(p.y - C)
    }

    fn age_of(kind: &str, i: usize) -> i64 {
        let full = AGE_FULL_S as i64;
        match kind {
            "new" => 0,
            "old" => full * 2,
            "alternating" => {
                if i % 2 == 1 {
                    full
                } else {
                    5
                }
            }
            _ => [10, 300, 1800, 3600, 7200, 20, 900, 14400][i % 8],
        }
    }

    #[test]
    fn nothing_is_painted_over_anything_else_for_1_to_8_slots_and_every_age_mix() {
        for ages in ["new", "old", "alternating", "spread"] {
            for n in 0..=8usize {
                for naru in [true, false] {
                    if (n == 0 && !naru) || n + usize::from(naru) > 8 {
                        continue;
                    }
                    let jobs: Vec<Job> = (0..n)
                        .map(|i| job(i as i64, Some(NOW - age_of(ages, i))))
                        .collect();
                    let agents = if naru { naru_agents() } else { Vec::new() };
                    let layout = layout_orbit(&jobs, &agents, NOW);
                    let boxes = layout_boxes(&layout);
                    for (i, p) in boxes.iter().enumerate() {
                        let b = &p.box_;
                        assert!(
                            b.x0 >= 0.0 && b.y0 >= 0.0 && b.x1 <= VIEW && b.y1 <= VIEW,
                            "{n} jobs {ages}: {} leaves the map",
                            p.part
                        );
                        for q in &boxes[i + 1..] {
                            let hit = if p.part == "naru" {
                                disc_overlaps(Pt { x: C, y: C }, NARU_CLEAR, &q.box_)
                            } else {
                                overlaps(b, &q.box_)
                            };
                            assert!(
                                !hit,
                                "{n} jobs {ages} naru {naru}: {}/{} overlaps {}/{}",
                                p.owner, p.part, q.owner, q.part
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn fewer_dots_as_the_ring_fills_never_none_and_titles_clip() {
        assert_eq!(max_dots(1, DOT_STEP), 6);
        assert!(max_dots(5, DOT_STEP) >= 3);
        assert!(max_dots(8, DOT_STEP) >= 1);
        let l = layout_orbit(&[job(1, None)], &[], 0);
        assert_eq!(l.jobs[0].dots.len(), 6);
        assert_eq!(l.jobs[0].title, "A fairly long t…");
    }

    #[test]
    fn older_jobs_sit_farther_out_and_move_out_as_they_age() {
        let l = layout_orbit(
            &[job(1, Some(NOW - 3600)), job(2, Some(NOW - 30))],
            &[],
            NOW,
        );
        assert!(dist(l.jobs[0].at) > dist(l.jobs[1].at) + 30.0);
        let j = [job(2, Some(NOW - 30))];
        let later = layout_orbit(&j, &[], NOW + 600);
        assert!(dist(later.jobs[0].at) > dist(layout_orbit(&j, &[], NOW).jobs[0].at));
    }

    #[test]
    fn ages_stay_apart_when_two_dots_clash() {
        let step = |k: &str| Agent {
            key: k.into(),
            label: "Summarise the inbox".into(),
            ..agent("cli", "done", 1)
        };
        let flows: Vec<Job> = [180, 1500, 4500]
            .iter()
            .enumerate()
            .map(|(i, age)| Job {
                kind: "workflow".into(),
                agents: vec![
                    step(&format!("a{i}")),
                    step(&format!("b{i}")),
                    step(&format!("c{i}")),
                ],
                ..job(i as i64, Some(NOW - age))
            })
            .collect();
        let r: Vec<f64> = layout_orbit(&flows, &[], NOW)
            .jobs
            .iter()
            .map(|l| dist(l.at))
            .collect();
        assert!(r[1] > r[0] + 15.0);
        assert!(r[2] > r[1] + 10.0);
    }

    #[test]
    fn narus_agents_take_a_slot_of_their_own_each_by_its_age() {
        let l = layout_orbit(&[job(1, None)], &naru_agents(), NOW);
        let text: Vec<&str> = l.naru.iter().map(|d| d.text.as_str()).collect();
        assert_eq!(text, ["agent", "agent ✓", "review"]);
        let r: Vec<f64> = l.naru.iter().map(|d| dist(d.at)).collect();
        assert!(r[1] > r[2] && r[2] > r[0]);
        assert!(layout_orbit(&[job(1, None)], &[], NOW).naru.is_empty());
    }

    #[test]
    fn age_radius_runs_from_the_inner_edge_to_the_outer_on_a_log_scale() {
        let r = |a| age_radius(a, RING_MIN, RING);
        assert_eq!(r(Some(0.0)), RING_MIN);
        assert_eq!(r(None), RING_MIN);
        assert_eq!(r(Some(-50.0)), RING_MIN);
        assert!((r(Some(AGE_FULL_S)) - RING).abs() < 1e-9);
        assert_eq!(r(Some(AGE_FULL_S * 10.0)), RING);
        assert!(r(Some(300.0)) - r(Some(60.0)) > 10.0);
        assert!(r(Some(4.0 * 3600.0)) - r(Some(3600.0)) > 10.0);
    }

    #[test]
    fn unfinished_agents_come_first_then_the_newest_done_in_feed_order() {
        let list = vec![
            agent("recon", "done", 1),
            agent("build", "done", 5),
            agent("test", "working", 3),
            agent("review", "done", 4),
        ];
        let roles: Vec<&str> = visible_agents(&list, 2)
            .iter()
            .map(|a| a.role.as_str())
            .collect();
        assert_eq!(roles, ["build", "test"]);
        assert_eq!(visible_agents(&list, 9).len(), 4);
    }

    #[test]
    fn words_name_the_stage_or_the_state_and_tick_a_done_dot() {
        let j = job(1, None);
        assert_eq!(stage_text(&j), "building");
        let verify = Job {
            stage: "verify".into(),
            ..j.clone()
        };
        assert_eq!(stage_text(&verify), "testing");
        let waiting = Job {
            state: "waiting".into(),
            ..j.clone()
        };
        assert_eq!(stage_text(&waiting), "needs you");
        let flow = Job {
            kind: "workflow".into(),
            stage: "Send Brief".into(),
            ..j.clone()
        };
        assert_eq!(stage_text(&flow), "send brief");
        assert_eq!(dot_text(&j, &agent("review", "done", 0)), "review ✓");
        assert_eq!(dot_text(&j, &agent("test", "waiting", 0)), "test");
        let step = Agent {
            label: "Summarise inbox".into(),
            ..agent("agent", "working", 0)
        };
        assert_eq!(dot_text(&flow, &step), "Summari…");
        assert_eq!(clip("short", 10), "short");
        assert_eq!(clip("exactly ten", 11), "exactly ten");
        assert_eq!(clip("much too long", 5), "much…");
    }

    #[test]
    fn the_queue_groups_by_project_in_order_workflows_last_empty_dropped() {
        let projects = vec![
            Project {
                id: 7,
                name: "uriel".into(),
                color: "#d29922".into(),
            },
            Project {
                id: 2,
                name: "naru".into(),
                color: "#3fb950".into(),
            },
            Project {
                id: 9,
                name: "empty".into(),
                color: "#000000".into(),
            },
        ];
        let flow = Queued {
            kind: "workflow".into(),
            ..queued(3, 2, "naru")
        };
        let q = vec![
            queued(1, 2, "naru"),
            queued(2, 7, "uriel"),
            flow,
            queued(4, 2, "naru"),
        ];
        let g = group_queue(&q, &projects);
        let names: Vec<&str> = g.iter().map(|x| x.name.as_str()).collect();
        assert_eq!(names, ["uriel", "naru", "Workflows"]);
        let ids: Vec<i64> = g[1].items.iter().map(|x| x.id).collect();
        assert_eq!(ids, [1, 4]);
        assert_eq!(g[1].color, "#3fb950");
        assert!(g[2].workflow);
        // A task whose project is not in the list still shows.
        let lone = group_queue(&[queued(1, 40, "loom")], &[]);
        assert_eq!(lone.len(), 1);
        assert_eq!(lone[0].key, "p40");
        assert_eq!(lone[0].name, "loom");
    }

    #[test]
    fn pct_is_none_when_a_figure_is_missing() {
        assert_eq!(pct(Some(50.0), Some(200.0)), Some(25.0));
        assert_eq!(pct(None, Some(1.0)), None);
        assert_eq!(pct(Some(1.0), Some(0.0)), None);
    }

    #[test]
    fn the_centre_wears_the_servers_state_and_no_session_is_idle() {
        assert_eq!(naru_indicator(true, "working"), "working");
        assert_eq!(naru_indicator(true, "listening"), "listening");
        assert_eq!(naru_indicator(true, "off"), "idle");
        assert_eq!(naru_indicator(false, "speaking"), "idle");
    }

    #[test]
    fn the_fit_shows_every_box_centred_never_smaller_than_fit_min() {
        let layout = layout_orbit(&[job(1, None), job(2, None), job(3, None)], &[], 0);
        let boxes = orbit_boxes(&layout);
        let v = fit_view(&boxes, 30.0);
        for b in &boxes {
            assert!(b.x0 >= v.x && b.x1 <= v.x + v.w && b.y0 >= v.y && b.y1 <= v.y + v.h);
        }
        assert!(v.w >= FIT_MIN && v.h >= FIT_MIN);
        let tiny = fit_view(&[circle_box(Pt { x: C, y: C }, 10.0)], 30.0);
        assert_eq!((tiny.w, tiny.h), (FIT_MIN, FIT_MIN));
        assert_eq!(tiny.x + tiny.w / 2.0, C);
        let none = fit_view(&[], 30.0);
        assert_eq!((none.w, none.h), (VIEW, VIEW));
    }

    #[test]
    fn zoom_keeps_the_point_still_and_clamps() {
        let v = ViewBox {
            x: 0.0,
            y: 0.0,
            w: 1000.0,
            h: 1000.0,
        };
        let at = Pt { x: 250.0, y: 750.0 };
        let z = zoom_view(v, 2.0, at);
        assert_eq!((z.w, z.h), (500.0, 500.0));
        // `at` sits at the same fraction of the view before and after.
        assert_eq!((at.x - z.x) / z.w, (at.x - v.x) / v.w);
        assert_eq!((at.y - z.y) / z.h, (at.y - v.y) / v.h);
        let max_in = zoom_view(v, 1000.0, at);
        assert_eq!(max_in.w, VIEW_MIN);
        let max_out = zoom_view(v, 0.0001, at);
        assert_eq!(max_out.w, VIEW_MAX);
        // At a limit a further push changes nothing.
        assert_eq!(zoom_view(max_in, 2.0, at), max_in);
    }

    #[test]
    fn pan_moves_the_content_with_the_pointer_and_wheel_factor_is_signed() {
        let v = ViewBox {
            x: 10.0,
            y: 20.0,
            w: 300.0,
            h: 400.0,
        };
        let p = pan_view(v, 5.0, -7.0);
        assert_eq!((p.x, p.y, p.w, p.h), (5.0, 27.0, 300.0, 400.0));
        assert!(wheel_factor(-100.0, false) > 1.0);
        assert!(wheel_factor(100.0, false) < 1.0);
        assert!(wheel_factor(-10.0, true) > wheel_factor(-10.0, false));
        assert_eq!(wheel_factor(0.0, false), 1.0);
    }
}
