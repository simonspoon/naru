//! The Agent watcher screen (task 2906): the `agent-watcher` route, a port of
//! `frontend/src/pages/AgentWatcherView.tsx` (`docs/agent-watcher.md`). Naru at
//! the centre of a ring with its own sub-agents, the running jobs placed by age
//! with their sub-agent dots on the outer side, the queue grouped by project,
//! and the host's CPU / MEM / GPU / disk strip.
//!
//! The feed is exactly what `GET /api/agents/orbit` assembles, with the same
//! `core` calls and no HTTP: `agents::list_panel` and `agents::watch` (a
//! `claude agents` call and transcript reads, so off the main thread and off the
//! data thread, via `background_spawn`), then `agents::attach_tasks` and
//! `orbit::from_store` on the data thread. A failed `list_panel` is the
//! `agentsAvailable: false` path (jobs still listed, no sub-agents). Serve's own
//! `mark_stalled` (its in-memory queue-watcher watchdog) is not available to the
//! app, so a job is never `stalled` here. Stats are `core::system::stats()`, off
//! the main thread.
//!
//! The geometry is `orbit_layout.rs` (pure, unit tested); this file loads and
//! draws it.

use crate::agent_cards::Bucket;
use crate::orbit_layout::{
    self as geo, Agent, C, DOT_PX, DOT_R, Feed, Job, NARU_R, NODE_R, OrbitLayout, Pt, Queued, RING,
    SUB_PX, TITLE_PX, Tool, ViewBox,
};
use crate::panels::tagged;
use crate::panes::Pane;
use crate::prefs::mark;
use crate::theme::{self, tokens};
use crate::tool_burst::{self as burst, Chip, ToolKind};
use crate::{Main, route};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, BorderStyle, BoxShadow, Corners, Div, FontWeight, Hsla,
    InteractiveElement, IntoElement, ParentElement, PathBuilder, Role, Stateful,
    StatefulInteractiveElement, Styled, WeakEntity, Window, canvas, div, point, px, quad,
    transparent_black,
};
use gpui::{MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PinchEvent, ScrollEvent};
use gpui_component::ActiveTheme;
use gpui_component::theme::try_parse_color;
use naru::core::agents;
use naru::core::{AgentSession, CcChatTurnKind, Store, SystemStats, cc};
use std::cell::Cell;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const ROUTE: &str = "agent-watcher";

/// How often the feed and the stats are read while the screen is open (the web
/// page's `pollMs`).
pub const TICK: Duration = Duration::from_secs(5);

/// How often the feed is read while only the Agents pane shows it (the web's
/// Agents panel polls `/api/agents` every 3 s).
pub const AGENTS_TICK: Duration = Duration::from_secs(3);

/// How far back the orbit reads sub-agent transcripts (`ORBIT_WATCH_MINUTES` in
/// `src/api.rs`).
const WATCH_MINUTES: i64 = 60;

/// The map's size before the first paint reports the real one.
const DEFAULT_MAP: (f32, f32) = (800., 500.);

/// Smallest label on screen, in pixels (the map is scaled to fit, so a crowded
/// ring in a small window would otherwise be unreadable).
const MIN_LABEL_PX: f32 = 9.;

const QUEUE_WIDTH: f32 = 288.;
/// `.orbit-hover`: `min(26rem, 100vw - 16px)`.
const HOVER_WIDTH: f32 = 416.;
/// How many turns a hover block's transcript read asks for (the web's `40`).
const CHAT_LIMIT: usize = 40;

/// How far a chip flies out sideways from its node's edge, in map units.
const CHIP_FLIGHT: f64 = 40.;
/// A chip's text against a dot label's.
const CHIP_SCALE: f64 = 1.15;
/// Delay between the chips of one burst, and one chip's whole life.
const CHIP_STAGGER: f32 = 0.2;
const CHIP_LIFE: f32 = 2.4;
/// How long a burst is kept: the last chip's life, and a margin.
const BURST_SPAN: Duration = Duration::from_millis(
    (CHIP_LIFE * 1000.) as u64
        + (burst::BURST_MAX as u64 - 1) * (CHIP_STAGGER * 1000.) as u64
        + 200,
);
/// How often a burst in flight repaints.
const FRAME: Duration = Duration::from_millis(33);

/// The centre mark's box, in map units (web `MARK_PX`).
const CENTRE_MARK: f64 = 116.0;

/// One feed read: the store half on the data thread over the process half
/// (sessions and transcript rows) that was captured when it was made. Keeping
/// it as a closure lets a `Changes` rebuild the feed without spawning `claude`
/// again, and keeps `AgentWatchRow` (not nameable outside `core`) out of the
/// signatures.
type Build = Arc<dyn Fn(&mut Store) -> naru::core::Result<(Feed, Vec<AgentSession>)> + Send + Sync>;

/// A node the pointer is over: its block (name, detail, state and newest
/// messages), placed beside it in map-area pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct Hover {
    pub key: String,
    pub title: String,
    pub detail: String,
    pub state: String,
    pub src: HoverSrc,
    x: f32,
    y: f32,
    r: f32,
}

/// Where a hover block's messages come from (the web's `HoverSrc`).
#[derive(Clone, Debug, PartialEq)]
pub enum HoverSrc {
    /// A job's Claude Code session: `cc::session_chat`.
    Session(String),
    /// A sub-agent's transcript under its session: `cc::subagent_chat`.
    Subagent { session: String, agent: String },
    /// The live conversation's `recent` turns, from the feed.
    Naru,
    /// A workflow job or step, or a job with no matched session.
    None,
}

/// One message of a hover block: `who` is `asked` / `agent` (a transcript)
/// or `you` / `naru` (the conversation).
#[derive(Clone, Debug, PartialEq)]
pub struct Turn {
    pub who: &'static str,
    pub text: String,
}

/// A hover block's transcript, as last read.
#[derive(Clone, Debug, PartialEq)]
pub enum Chat {
    Reading,
    Failed,
    Turns(Vec<Turn>),
}

/// A burst in flight: one node's chips, sent out at `born`.
struct LiveBurst {
    id: u64,
    node: String,
    chips: Vec<Chip>,
    born: Instant,
}

/// What a click on a job or a queued item opens.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    /// A task, on its project's board.
    Task { project: i64, id: i64 },
    /// A workflow (job or queued): the `workflows` screen.
    Workflows,
}

struct Loaded {
    feed: Feed,
    /// The Claude Code session list the feed was built from (what the web's
    /// Agents panel lists; the Agents dock pane shows its running ones).
    sessions: Vec<AgentSession>,
    layout: OrbitLayout,
    view: ViewBox,
}

/// The screen's state.
pub struct Watcher {
    data: Option<Loaded>,
    error: Option<String>,
    stats: Option<SystemStats>,
    /// The last feed read's builder, reused by a `Changes`.
    build: Option<Build>,
    /// Bumped per feed read started; `applied` is the newest taken, so a slow
    /// older read never replaces a newer one. Same for the stats.
    seq: u64,
    applied: u64,
    stats_seq: u64,
    stats_applied: u64,
    /// A full read (the `claude` call) is in flight; the poller skips while it is.
    proc_loading: bool,
    polling: bool,
    queue_collapsed: bool,
    stats_collapsed: bool,
    /// The Agents pane's sections folded shut (in memory only, like the web's).
    agents_collapsed: Vec<Bucket>,
    /// Session ids whose recent-steps trail is open (in memory only, like
    /// the web's `trailOpen`).
    trail_open: Vec<String>,
    /// A one-second repaint runs while an alarm countdown shows.
    alarm_ticking: bool,
    hover: Option<Hover>,
    /// The hovered node's transcript (its key, what was read); re-read every
    /// [`TICK`] while shown.
    chat: Option<(String, Chat)>,
    chat_seq: u64,
    /// A transcript read is in flight: the tick's re-read of the same node
    /// waits for it rather than replace it.
    chat_loading: bool,
    /// The previous feed's tool calls (`None` until the first feed after
    /// opening, which only records), and the bursts in flight.
    seen: Option<HashSet<String>>,
    bursts: Vec<LiveBurst>,
    burst_seq: u64,
    /// A repaint loop runs while a burst is in flight.
    animating: bool,
    /// The map area's size, written by its canvas on every layout.
    map_size: Rc<Cell<(f32, f32)>>,
    /// The map area's window position, written with the size.
    map_origin: Rc<Cell<(f32, f32)>>,
    /// The person's view (pan / zoom), `None` while the map auto-fits the
    /// content on every update; held across live updates until Fit.
    user_view: Option<ViewBox>,
    /// The press a pan is following: the last pointer position (map-area px)
    /// and where it began.
    drag: Option<Drag>,
    /// The press moved far enough to be a drag: its click is dropped.
    dragged: bool,
}

#[derive(Clone, Copy, Debug)]
struct Drag {
    last: (f32, f32),
    start: (f32, f32),
}

/// How far a press must move to be a drag, not a click (px).
const DRAG_SLOP: f32 = 4.;

impl Default for Watcher {
    fn default() -> Self {
        Watcher {
            data: None,
            error: None,
            stats: None,
            build: None,
            seq: 0,
            applied: 0,
            stats_seq: 0,
            stats_applied: 0,
            proc_loading: false,
            polling: false,
            queue_collapsed: false,
            stats_collapsed: false,
            agents_collapsed: Vec::new(),
            trail_open: Vec::new(),
            alarm_ticking: false,
            hover: None,
            chat: None,
            chat_seq: 0,
            chat_loading: false,
            seen: None,
            bursts: Vec::new(),
            burst_seq: 0,
            animating: false,
            map_size: Rc::new(Cell::new(DEFAULT_MAP)),
            map_origin: Rc::new(Cell::new((0., 0.))),
            user_view: None,
            drag: None,
            dragged: false,
        }
    }
}

impl Watcher {
    /// The loaded feed's `now` (Unix seconds).
    pub fn generated(&self) -> Option<i64> {
        self.data.as_ref().map(|l| l.feed.now)
    }

    pub fn feed(&self) -> Option<&Feed> {
        self.data.as_ref().map(|l| &l.feed)
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn has_stats(&self) -> bool {
        self.stats.is_some()
    }

    /// The session list the Agents pane draws; `None` until the first read.
    pub(crate) fn sessions(&self) -> Option<&[AgentSession]> {
        self.data.as_ref().map(|l| l.sessions.as_slice())
    }

    pub(crate) fn agents_section_collapsed(&self, bucket: Bucket) -> bool {
        self.agents_collapsed.contains(&bucket)
    }

    pub(crate) fn toggle_agents_section(&mut self, bucket: Bucket) {
        match self.agents_collapsed.iter().position(|b| *b == bucket) {
            Some(i) => {
                self.agents_collapsed.remove(i);
            }
            None => self.agents_collapsed.push(bucket),
        }
    }

    pub(crate) fn trail_open(&self, session_id: &str) -> bool {
        self.trail_open.iter().any(|s| s == session_id)
    }

    pub(crate) fn toggle_trail(&mut self, session_id: &str) {
        match self.trail_open.iter().position(|s| s == session_id) {
            Some(i) => {
                self.trail_open.remove(i);
            }
            None => self.trail_open.push(session_id.to_string()),
        }
    }

    /// Any subagent countdown still running (`AlarmBadge`'s own 1s tick).
    fn alarm_left(&self) -> bool {
        let now = crate::agents_panel::now_ms();
        self.sessions().is_some_and(|sessions| {
            sessions
                .iter()
                .any(|s| crate::agent_cards::attribute_alarms(&s.children).any_left(now))
        })
    }

    pub fn queue_collapsed(&self) -> bool {
        self.queue_collapsed
    }

    pub fn stats_collapsed(&self) -> bool {
        self.stats_collapsed
    }

    /// The view on screen: the person's, else the fit of the content.
    pub fn view(&self) -> Option<ViewBox> {
        self.user_view.or(self.data.as_ref().map(|l| l.view))
    }

    /// Whether the map is auto-fitted (no pan or zoom since the last Fit).
    pub fn fitted(&self) -> bool {
        self.user_view.is_none()
    }

    /// The map area's size in px, as the last paint reported it.
    pub fn map_size(&self) -> (f32, f32) {
        self.map_size.get()
    }

    /// Zooms by `factor` about `at` (map-area px; the centre when `None`).
    pub fn zoom(&mut self, factor: f64, at: Option<(f32, f32)>) {
        let Some(view) = self.view() else { return };
        let scale = Scale::new(view, self.map_size.get());
        let at = at.map_or(
            Pt {
                x: view.x + view.w / 2.0,
                y: view.y + view.h / 2.0,
            },
            |p| scale.to_map(p),
        );
        self.user_view = Some(geo::zoom_view(view, factor, at));
        self.hover = None;
    }

    /// Pans by a pointer move of `dx`, `dy` px.
    pub fn pan(&mut self, dx: f32, dy: f32) {
        let Some(view) = self.view() else { return };
        let k = Scale::new(view, self.map_size.get()).k;
        self.user_view = Some(geo::pan_view(view, f64::from(dx) / k, f64::from(dy) / k));
    }

    /// Back to the auto-fit.
    pub fn fit(&mut self) {
        self.user_view = None;
    }

    /// The hover block's node, if one is shown.
    pub fn hover(&self) -> Option<&Hover> {
        self.hover.as_ref()
    }

    /// The hovered node's transcript, as last read.
    pub fn chat(&self) -> Option<&Chat> {
        self.chat
            .as_ref()
            .filter(|(k, _)| self.hover.as_ref().is_some_and(|h| &h.key == k))
            .map(|(_, c)| c)
    }

    /// Takes a landed feed's tool calls not seen in the previous one as
    /// bursts (`tool_burst::new_bursts`; the first feed after opening only
    /// records). Whether any began.
    pub fn note_bursts(&mut self, feed: &Feed) -> bool {
        let (bursts, seen) = burst::new_bursts(&feed_nodes(feed), self.seen.as_ref());
        self.seen = Some(seen);
        let born = Instant::now();
        let any = !bursts.is_empty();
        for b in bursts {
            self.burst_seq += 1;
            self.bursts.push(LiveBurst {
                id: self.burst_seq,
                node: b.node,
                chips: b.chips,
                born,
            });
        }
        any
    }

    /// The bursts in flight: each one's node and chip texts.
    pub fn bursts(&self) -> Vec<(String, Vec<String>)> {
        self.bursts
            .iter()
            .map(|b| {
                (
                    b.node.clone(),
                    b.chips.iter().map(burst::chip_text).collect(),
                )
            })
            .collect()
    }

    /// Drops the bursts whose chips have all faded by `now`.
    pub fn expire_bursts(&mut self, now: Instant) {
        self.bursts
            .retain(|b| now.saturating_duration_since(b.born) < BURST_SPAN);
    }

    /// The press ended. Runs after the click it ends (the node's click handler
    /// is deeper), so that click saw `dragged`.
    fn release(&mut self) {
        self.drag = None;
        self.dragged = false;
    }
}

/// `AgentOrbit` as the screen holds it. (A macro because the feed's agent type
/// cannot be named here, so no function or closure can take one.)
macro_rules! agent {
    ($a:expr) => {
        Agent {
            key: $a.key.clone(),
            role: $a.role.clone(),
            label: $a.label.clone(),
            detail: $a.detail.clone(),
            state: $a.state.clone(),
            started_at: $a.started_at,
            last_event_at: $a.last_event_at,
            tools: tools!($a.tools),
        }
    };
}

/// A node's `OrbitTool`s as the screen holds them.
macro_rules! tools {
    ($t:expr) => {
        $t.iter()
            .map(|t| Tool {
                at: t.at,
                name: t.name.clone(),
                summary: t.summary.clone(),
                error: t.error,
            })
            .collect()
    };
}

fn feed_of(o: &naru::core::AgentOrbit) -> Feed {
    Feed {
        now: o.now,
        naru_active: o.naru.active,
        naru_state: o.naru.state.clone(),
        naru_agents: o.naru.agents.iter().map(|a| agent!(a)).collect(),
        naru_tools: tools!(o.naru.tools),
        naru_recent: o
            .naru
            .recent
            .iter()
            .map(|t| (t.role.clone(), t.text.clone()))
            .collect(),
        agents_available: o.agents_available,
        jobs: o
            .jobs
            .iter()
            .map(|j| Job {
                kind: j.kind.clone(),
                id: j.id,
                workflow_id: j.workflow_id,
                title: j.title.clone(),
                project_id: j.project_id,
                project_name: j.project_name.clone(),
                color: j.color.clone(),
                stage: j.stage.clone(),
                state: j.state.clone(),
                started_at: j.started_at,
                agents: j.agents.iter().map(|a| agent!(a)).collect(),
                session_id: j.session_id.clone(),
                tools: tools!(j.tools),
            })
            .collect(),
        queue: o
            .queue
            .iter()
            .map(|q| Queued {
                kind: q.kind.clone(),
                id: q.id,
                title: q.title.clone(),
                project_id: q.project_id,
                project_name: q.project_name.clone(),
                color: q.color.clone(),
                blocked: q.blocked,
            })
            .collect(),
        projects: o
            .projects
            .iter()
            .map(|p| geo::Project {
                id: p.id,
                name: p.name.clone(),
                color: p.color.clone(),
            })
            .collect(),
    }
}

/// The process half of a feed read, run off every UI and data thread: the
/// Claude Code session list and the transcript rows (`get_agent_orbit`'s first
/// two steps). An unreadable list is `None`: jobs without sub-agents.
fn make_build() -> Build {
    let watched = agents::list_panel().ok().map(|sessions| {
        let rows = agents::watch(sessions.clone(), WATCH_MINUTES).rows;
        (sessions, rows)
    });
    Arc::new(move |store: &mut Store| {
        let (sessions, rows) = match &watched {
            Some((sessions, rows)) => {
                let mut sessions = sessions.clone();
                agents::attach_tasks(&mut sessions, store);
                (Some(sessions), rows.clone())
            }
            None => (None, Vec::new()),
        };
        let listed = sessions.clone().unwrap_or_default();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
        naru::core::orbit::from_store(store, now, sessions, rows).map(|o| (feed_of(&o), listed))
    })
}

/// The feed's nodes and their tool calls, keyed as [`anchors`] keys them (the
/// web's `feedNodes`): Naru, its agents, each job (a task job with its
/// sub-agents, whose launches burst as `Agent`) and each job's agents.
fn feed_nodes(feed: &Feed) -> Vec<burst::NodeTools> {
    let keys = |agents: &[Agent]| {
        agents
            .iter()
            .map(|a| (a.key.clone(), a.role.clone()))
            .collect()
    };
    let own = |a: &Agent| burst::NodeTools {
        node: a.key.clone(),
        tools: a.tools.clone(),
        agents: Vec::new(),
    };
    let mut nodes = vec![burst::NodeTools {
        node: "naru".into(),
        tools: feed.naru_tools.clone(),
        agents: keys(&feed.naru_agents),
    }];
    nodes.extend(feed.naru_agents.iter().map(own));
    for j in &feed.jobs {
        nodes.push(burst::NodeTools {
            node: format!("{}-{}", j.kind, j.id),
            tools: j.tools.clone(),
            agents: if j.kind == "task" {
                keys(&j.agents)
            } else {
                Vec::new()
            },
        });
        nodes.extend(j.agents.iter().map(own));
    }
    nodes
}

/// A transcript's newest prompts and replies (tool calls left out), oldest
/// first, each squashed to one line (the web's `chatTurns`).
fn read_chat(src: &HoverSrc) -> Chat {
    let chat = match src {
        HoverSrc::Session(id) => cc::session_chat(id, CHAT_LIMIT),
        HoverSrc::Subagent { session, agent } => cc::subagent_chat(session, agent, CHAT_LIMIT),
        HoverSrc::Naru | HoverSrc::None => return Chat::Turns(Vec::new()),
    };
    let Ok(chat) = chat else { return Chat::Failed };
    let turns: Vec<Turn> = chat
        .turns
        .iter()
        .filter(|t| !matches!(t.kind, CcChatTurnKind::Tool) && !t.text.trim().is_empty())
        .map(|t| Turn {
            who: if matches!(t.kind, CcChatTurnKind::Prompt) {
                "asked"
            } else {
                "agent"
            },
            text: burst::squash(&t.text, burst::HOVER_CHARS),
        })
        .collect();
    let skip = turns.len().saturating_sub(burst::HOVER_TURNS);
    Chat::Turns(turns.into_iter().skip(skip).collect())
}

/// A sub-agent's hover source: its transcript when the key names one (a
/// workflow step's does not).
fn agent_src(agent: &Agent, transcript: bool) -> HoverSrc {
    match transcript
        .then(|| burst::subagent_ref(&agent.key))
        .flatten()
    {
        Some((session, agent)) => HoverSrc::Subagent { session, agent },
        None => HoverSrc::None,
    }
}

/// Whether the feed still draws the node a hover block names (`naru`,
/// `<kind>-<id>` for a job, an agent's key).
fn has_node(feed: &Feed, key: &str) -> bool {
    key == "naru"
        || feed.naru_agents.iter().any(|a| a.key == key)
        || feed
            .jobs
            .iter()
            .any(|j| format!("{}-{}", j.kind, j.id) == key || j.agents.iter().any(|a| a.key == key))
}

impl Main {
    /// Whether the feed has been read at least once.
    pub fn watcher_loaded(&self) -> bool {
        self.watcher.data.is_some()
    }

    /// Whether anything shows the feed: the route, or the Agent watcher or
    /// Agents dock panel (task 2977).
    fn watcher_wanted(&self) -> bool {
        self.screen() == ROUTE || self.pane_shown(Pane::Watcher) || self.pane_shown(Pane::Agents)
    }

    /// The poller's period: the orbit's [`TICK`] while the route or the Agent
    /// watcher panel shows, the Agents pane's faster [`AGENTS_TICK`] alone.
    fn watcher_tick(&self) -> Duration {
        if self.screen() == ROUTE || self.pane_shown(Pane::Watcher) {
            TICK
        } else {
            AGENTS_TICK
        }
    }

    /// Loads the feed and the stats (and starts the poller) when
    /// `watcher_wanted`. `full` re-reads the sessions; a `Changes` passes
    /// `false` and reuses the last read's sessions.
    pub(crate) fn load_watcher(
        &mut self,
        full: bool,
        window: &Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if !self.watcher_wanted() {
            return;
        }
        if full {
            // Opening the screen: a hover from an earlier visit is stale, and
            // the view is the auto-fit (the web's non-docked page remounts per visit; its docked
            // view keeps pan/zoom across tabs, which a route here does not).
            self.watcher.hover = None;
            self.watcher.chat = None;
            self.watcher.user_view = None;
            self.watcher.drag = None;
            // As the web page's remount: no replay of the last half minute.
            self.watcher.seen = None;
            self.watcher.bursts.clear();
        }
        self.start_watcher_poll(window, cx);
        if self.orbit_visible() {
            self.animate_bursts(cx);
        }
        self.refresh_watcher(full, window, cx);
        // The poller reads the stats; a `Changes` only until the first lands
        // (a launch onto this screen opens it through a `Changes`).
        if full || self.watcher.stats.is_none() {
            self.refresh_stats(window, cx);
        }
    }

    /// One poller at a time: every [`TICK`] a full read and a stats read, until
    /// nothing shows the feed (`watcher_wanted`: the route left and neither
    /// panel in the dock).
    fn start_watcher_poll(&mut self, window: &Window, cx: &mut gpui::Context<Self>) {
        if self.watcher.polling {
            return;
        }
        self.watcher.polling = true;
        let executor = cx.background_executor().clone();
        cx.spawn_in(window, async move |this, cx| {
            // The stats and the hovered chat keep the orbit's [`TICK`] cadence;
            // the Agents pane's extra ticks only re-read the sessions.
            let mut last_slow = Instant::now();
            loop {
                let tick = this
                    .update(cx, |this, _| this.watcher_tick())
                    .unwrap_or(TICK);
                executor.timer(tick).await;
                let slow = tick >= TICK || last_slow.elapsed() >= TICK;
                if slow {
                    last_slow = Instant::now();
                }
                let keep = this.update_in(cx, |this, window, cx| {
                    if !this.watcher_wanted() {
                        this.watcher.polling = false;
                        return false;
                    }
                    if !this.watcher.proc_loading {
                        this.refresh_watcher(true, window, cx);
                    }
                    if this.orbit_visible() {
                        this.animate_bursts(cx);
                    }
                    if slow {
                        this.refresh_stats(window, cx);
                        this.refresh_chat(cx);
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

    fn refresh_watcher(&mut self, full: bool, window: &Window, cx: &mut gpui::Context<Self>) {
        // At most one full read (one `claude` call) in flight: while one is,
        // a request for another reuses the cached build, or waits for the
        // in-flight read when there is none yet.
        let full = full || self.watcher.build.is_none();
        let full = if full && self.watcher.proc_loading {
            if self.watcher.build.is_none() {
                return;
            }
            false
        } else {
            full
        };
        self.watcher.seq += 1;
        let seq = self.watcher.seq;
        let data = self.data.clone();
        let fresh = full.then(|| {
            self.watcher.proc_loading = true;
            cx.background_spawn(async move { make_build() })
        });
        let cached = self.watcher.build.clone();
        cx.spawn_in(window, async move |this, cx| {
            let build = match fresh {
                Some(task) => task.await,
                None => match cached {
                    Some(build) => build,
                    None => return,
                },
            };
            let run = build.clone();
            let feed = data
                .call(move |store| run(store))
                .await
                .map_err(|e| e.to_string());
            this.update(cx, |this, cx| {
                let w = &mut this.watcher;
                if full {
                    // The only full read in flight, so the newest build:
                    // kept even when a newer cached read already landed.
                    w.proc_loading = false;
                    w.build = Some(build);
                }
                if seq <= w.applied {
                    return;
                }
                w.applied = seq;
                match feed {
                    Ok((feed, sessions)) => {
                        let layout = geo::layout_orbit(&feed.jobs, &feed.naru_agents, feed.now);
                        let view = geo::fit_view(&geo::orbit_boxes(&layout), 30.0);
                        if w.hover.as_ref().is_some_and(|h| !has_node(&feed, &h.key)) {
                            w.hover = None;
                        }
                        let started = w.note_bursts(&feed);
                        w.data = Some(Loaded {
                            feed,
                            sessions,
                            layout,
                            view,
                        });
                        w.error = None;
                        if started {
                            this.animate_bursts(cx);
                        }
                        if this.watcher.alarm_left() {
                            this.tick_alarms(cx);
                        }
                    }
                    // A failed load keeps the last data on screen.
                    Err(e) => w.error = Some(e),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Repaints every second while an alarm countdown shows and something
    /// shows the feed.
    fn tick_alarms(&mut self, cx: &mut gpui::Context<Self>) {
        if self.watcher.alarm_ticking {
            return;
        }
        self.watcher.alarm_ticking = true;
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            loop {
                executor.timer(Duration::from_secs(1)).await;
                let keep = this.update(cx, |this, cx| {
                    cx.notify();
                    let keep = this.watcher_wanted() && this.watcher.alarm_left();
                    this.watcher.alarm_ticking = keep;
                    keep
                });
                if !matches!(keep, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    /// The orbit map is on screen: the route, or the Agent watcher panel
    /// docked, in an open dock and its group's shown tab.
    fn orbit_visible(&self) -> bool {
        self.screen() == ROUTE || self.pane_visible(Pane::Watcher)
    }

    /// Repaints every [`FRAME`] while a burst is in flight, dropping each once
    /// it has faded, or while the orbit is on screen (its centre mark
    /// animates). Started by a burst, `load_watcher`, the panel's tab being
    /// selected and, for any other way back on screen, the poller's tick.
    pub(crate) fn animate_bursts(&mut self, cx: &mut gpui::Context<Self>) {
        if self.watcher.animating {
            return;
        }
        self.watcher.animating = true;
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            loop {
                executor.timer(FRAME).await;
                let keep = this.update(cx, |this, cx| {
                    let orbit = this.orbit_visible();
                    let w = &mut this.watcher;
                    w.expire_bursts(Instant::now());
                    cx.notify();
                    w.animating = !w.bursts.is_empty() || orbit;
                    w.animating
                });
                if !matches!(keep, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    /// (Re-)reads the hovered node's transcript off the main thread. A read
    /// for a node no longer hovered, or older than a newer one, is dropped; a
    /// re-read keeps the turns shown until it lands.
    pub(crate) fn refresh_chat(&mut self, cx: &mut gpui::Context<Self>) {
        let w = &mut self.watcher;
        let Some(h) = w.hover.as_ref() else { return };
        if !matches!(h.src, HoverSrc::Session(_) | HoverSrc::Subagent { .. }) {
            return;
        }
        let (key, src) = (h.key.clone(), h.src.clone());
        if w.chat.as_ref().is_none_or(|(k, _)| *k != key) {
            w.chat = Some((key.clone(), Chat::Reading));
        } else if w.chat_loading {
            return;
        }
        w.chat_loading = true;
        w.chat_seq += 1;
        let seq = w.chat_seq;
        let task = cx.background_spawn(async move { read_chat(&src) });
        cx.spawn(async move |this, cx| {
            let chat = task.await;
            this.update(cx, |this, cx| {
                let w = &mut this.watcher;
                if seq == w.chat_seq {
                    w.chat_loading = false;
                }
                if seq == w.chat_seq && w.hover.as_ref().is_some_and(|h| h.key == key) {
                    w.chat = Some((key, chat));
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn refresh_stats(&mut self, window: &Window, cx: &mut gpui::Context<Self>) {
        self.watcher.stats_seq += 1;
        let seq = self.watcher.stats_seq;
        let task = cx.background_spawn(async move { naru::core::system::stats() });
        cx.spawn_in(window, async move |this, cx| {
            let stats = task.await;
            this.update(cx, |this, cx| {
                if seq > this.watcher.stats_applied {
                    this.watcher.stats_applied = seq;
                    this.watcher.stats = Some(stats);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Opens what a click on a job or a queued item names: a task on its
    /// project's board with the task panel on it, or the workflows screen.
    pub(crate) fn open_target(
        &mut self,
        target: Target,
        window: &Window,
        cx: &mut gpui::Context<Self>,
    ) {
        match target {
            Target::Task { project, id } => {
                self.board.open_task_on_load(id);
                self.open(route::project_route(project), window, cx);
            }
            Target::Workflows => self.open("workflows".to_string(), window, cx),
        }
    }

    /// The Agent watcher's state.
    pub fn watcher(&self) -> &Watcher {
        &self.watcher
    }

    /// The Agent watcher's state, to change (the headless tests feed it).
    pub fn watcher_mut(&mut self) -> &mut Watcher {
        &mut self.watcher
    }
}

fn colour(hex: &str, fallback: Hsla) -> Hsla {
    try_parse_color(hex).unwrap_or(fallback)
}

/// The map's scale and offset: the fitted view, centred in the area, aspect kept.
struct Scale {
    k: f64,
    ox: f64,
    oy: f64,
    view: ViewBox,
}

impl Scale {
    fn new(view: ViewBox, (w, h): (f32, f32)) -> Scale {
        let (w, h) = (f64::from(w.max(1.)), f64::from(h.max(1.)));
        let k = (w / view.w).min(h / view.h);
        Scale {
            k,
            ox: (w - view.w * k) / 2.0,
            oy: (h - view.h * k) / 2.0,
            view,
        }
    }

    /// Map-area pixels to map units (the inverse of `at`).
    fn to_map(&self, (x, y): (f32, f32)) -> Pt {
        Pt {
            x: self.view.x + (f64::from(x) - self.ox) / self.k,
            y: self.view.y + (f64::from(y) - self.oy) / self.k,
        }
    }

    fn at(&self, p: Pt) -> (f32, f32) {
        (
            (self.ox + (p.x - self.view.x) * self.k) as f32,
            (self.oy + (p.y - self.view.y) * self.k) as f32,
        )
    }

    fn len(&self, d: f64) -> f32 {
        (d * self.k) as f32
    }

    /// A label's pixel size for a font size in map units.
    fn font(&self, units: f64) -> f32 {
        self.len(units).max(MIN_LABEL_PX)
    }
}

/// Text centred on `x` with its baseline at `baseline` (pixels), `size` px tall.
fn label(x: f32, baseline: f32, text: &str, size: f32, color: Hsla, weight: FontWeight) -> Div {
    let w = (text.chars().count() as f32 * size * 0.62 + 16.).max(40.);
    div()
        .absolute()
        .left(px(x - w / 2.))
        .top(px(baseline - size * 0.8))
        .w(px(w))
        .flex()
        .justify_center()
        .whitespace_nowrap()
        .text_size(px(size))
        .text_color(color)
        .font_weight(weight)
        .child(text.to_string())
}

fn hoverable(el: Stateful<Div>, main: &WeakEntity<Main>, h: Hover) -> Stateful<Div> {
    let main = main.clone();
    el.on_hover(move |on, _, cx| {
        let (h, on) = (h.clone(), *on);
        main.update(cx, move |m, cx| {
            if on {
                if m.watcher.drag.is_some() {
                    return;
                }
                m.watcher.hover = Some(h);
                m.refresh_chat(cx);
            } else if m.watcher.hover.as_ref().is_some_and(|x| x.key == h.key) {
                m.watcher.hover = None;
            }
            cx.notify();
        })
        .ok();
    })
}

fn clickable(el: Stateful<Div>, main: &WeakEntity<Main>, target: Option<Target>) -> Stateful<Div> {
    let Some(target) = target else { return el };
    let main = main.clone();
    el.cursor_pointer().on_click(move |_, window, cx| {
        let target = target.clone();
        main.update(cx, |m, cx| {
            // A drag that ends over a job is a pan, not a click on it.
            if !m.watcher.dragged {
                m.open_target(target, window, cx);
            }
        })
        .ok();
    })
}

fn job_target(job: &Job) -> Option<Target> {
    if job.kind == "workflow" {
        return Some(Target::Workflows);
    }
    Some(Target::Task {
        project: job.project_id?,
        id: job.id,
    })
}

fn queued_target(q: &Queued) -> Option<Target> {
    if q.kind == "workflow" {
        return Some(Target::Workflows);
    }
    Some(Target::Task {
        project: q.project_id?,
        id: q.id,
    })
}

/// A segment drawn on the map canvas, in canvas-local pixels.
struct Seg {
    a: (f32, f32),
    b: (f32, f32),
    color: Hsla,
    dashed: bool,
}

fn paint_segments(origin: gpui::Point<gpui::Pixels>, segs: &[Seg], window: &mut Window) {
    for s in segs {
        let mut path = PathBuilder::stroke(px(1.5));
        if s.dashed {
            path = path.dash_array(&[px(5.), px(4.)]);
        }
        path.move_to(point(origin.x + px(s.a.0), origin.y + px(s.a.1)));
        path.line_to(point(origin.x + px(s.b.0), origin.y + px(s.b.1)));
        if let Ok(path) = path.build() {
            window.paint_path(path, s.color);
        }
    }
}

/// The Agent watcher, or `None` on any other screen.
pub fn render(main: &WeakEntity<Main>, state: &Main, cx: &App) -> Option<AnyElement> {
    (state.screen() == ROUTE).then(|| view(main, state, cx))
}

/// The sessions the web's Agents panel counts as live: everything but DONE
/// (`bucketOf` in `agentRow.ts`: blocked, or not done, or done with a shell or
/// sub-agent still in flight). Idle `task #N` jobs of the orbit are not here.
pub fn running_sessions(sessions: &[AgentSession]) -> Vec<&AgentSession> {
    sessions
        .iter()
        .filter(|s| s.state.as_deref() != Some("done") || s.live_shells + s.live_subagents > 0)
        .collect()
}

/// One running session's line: its name, state and model.
pub fn session_line(s: &AgentSession) -> String {
    let name = s
        .name
        .as_deref()
        .filter(|n| !n.trim().is_empty())
        .or(s.id.as_deref())
        .unwrap_or(&s.session_id);
    let mut line = format!("{name} · {}", s.state.as_deref().unwrap_or("running"));
    if let Some(model) = &s.model {
        line.push_str(" · ");
        line.push_str(model);
    }
    if s.live_subagents + s.live_shells > 0 {
        line.push_str(&format!(
            " · {} sub-agents, {} shells",
            s.live_subagents, s.live_shells
        ));
    }
    line
}

/// The Agents dock panel: the web's live agent cards (`agents_panel.rs`).
pub fn agents_view(main: &WeakEntity<Main>, state: &Main, cx: &App) -> AnyElement {
    crate::agents_panel::view(main, state, cx)
}

/// The Agent watcher's body: the route's screen and the dock panel.
pub fn view(main: &WeakEntity<Main>, state: &Main, cx: &App) -> AnyElement {
    let w = &state.watcher;
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    let body = match &w.data {
        None => div()
            .text_color(muted)
            .child(if w.error.is_some() { "" } else { "Loading…" })
            .into_any_element(),
        Some(loaded) => map(main, state, loaded, cx),
    };
    {
        tagged("watcher".to_string(), "Agent watcher")
            .role(Role::Group)
            .flex_1()
            .min_h(px(0.))
            .flex()
            .flex_col()
            .gap_2()
            .when_some(w.error.clone(), |d, error| {
                d.child(
                    tagged("watcher-error".to_string(), error.clone())
                        .role(Role::Label)
                        .text_color(theme.danger)
                        .child(error),
                )
            })
            .when(
                w.data.as_ref().is_some_and(|l| !l.feed.agents_available),
                |d| {
                    d.child(
                        div()
                            .text_color(muted)
                            .child("Agent sessions unavailable: no sub-agents shown."),
                    )
                },
            )
            .when_some(w.data.as_ref().map(|l| l.feed.now), |d, now| {
                d.child(
                    tagged("watcher-generated".to_string(), now.to_string())
                        .role(Role::Label)
                        .text_color(muted)
                        .text_xs()
                        .child(format!("updated {}", clock(now))),
                )
            })
            .child(body)
            .when_some(w.stats.as_ref(), |d, stats| {
                d.child(stats_strip(main, w, stats, cx))
            })
            .into_any_element()
    }
}

/// `hh:mm:ss` (UTC) of Unix seconds.
fn clock(unix: i64) -> String {
    let s = unix.rem_euclid(86_400);
    format!("{:02}:{:02}:{:02} UTC", s / 3600, s / 60 % 60, s % 60)
}

/// The map area: the canvas lines, the nodes, the queue and the hover block.
fn map(main: &WeakEntity<Main>, state: &Main, loaded: &Loaded, cx: &App) -> AnyElement {
    let w = &state.watcher;
    let theme = cx.theme();
    let (muted, border) = (theme.muted_foreground, theme.border);
    let (warn, violet) = (theme.warning, theme.info);
    // `.orbit text`: `--text`.
    let fg = theme::palette(cx).text;
    let size = w.map_size.get();
    let view = w.view().unwrap_or(loaded.view);
    let scale = Scale::new(view, size);
    let centre = scale.at(Pt { x: C, y: C });
    let faint = |c: Hsla| c.opacity(0.55);

    // Lines first, so every node paints over them.
    let mut segs = Vec::new();
    for d in &loaded.layout.naru {
        segs.push(Seg {
            a: centre,
            b: scale.at(d.at),
            color: faint(violet),
            dashed: d.agent.state == "waiting",
        });
    }
    for l in &loaded.layout.jobs {
        let color = colour(&l.job.color, muted);
        let at = scale.at(l.at);
        segs.push(Seg {
            a: centre,
            b: at,
            color: faint(color),
            dashed: false,
        });
        for d in &l.dots {
            segs.push(Seg {
                a: at,
                b: scale.at(d.at),
                color: faint(color),
                dashed: d.agent.state == "waiting",
            });
        }
    }
    let ring = (centre, scale.len(RING));
    let reported = w.map_size.clone();
    let reported_origin = w.map_origin.clone();
    let main_for_size = main.clone();
    let lines = canvas(
        move |bounds, _, cx| {
            reported_origin.set((f32::from(bounds.origin.x), f32::from(bounds.origin.y)));
            let now = (f32::from(bounds.size.width), f32::from(bounds.size.height));
            if reported.get() != now {
                reported.set(now);
                let main = main_for_size.clone();
                cx.defer(move |cx| {
                    main.update(cx, |_, cx| cx.notify()).ok();
                });
            }
        },
        move |bounds, (), window, _| {
            let ((cx0, cy0), r) = ring;
            let circle = Corners::all(px(r));
            window.paint_quad(quad(
                gpui::Bounds::new(
                    point(bounds.origin.x + px(cx0 - r), bounds.origin.y + px(cy0 - r)),
                    gpui::size(px(r * 2.), px(r * 2.)),
                ),
                circle,
                transparent_black(),
                px(1.),
                border,
                BorderStyle::Solid,
            ));
            paint_segments(bounds.origin, &segs, window);
        },
    )
    .absolute()
    .inset_0();

    let mut nodes: Vec<AnyElement> = Vec::new();

    // Naru's disc, at the centre: the live mark (web `CentreMark`, task 3012)
    // in its upper part, "Naru" below. The mark wears this app's conversation
    // when it is paused or speaking, else the server poll's state (which has
    // no hearing, so the web's cyan Hear look is not reached here). Speaking's
    // level is the preview envelope, as the nav mark's.
    let naru_state = geo::naru_indicator(loaded.feed.naru_active, &loaded.feed.naru_state);
    let nr = scale.len(NARU_R);
    let local = mark::nav_mode(state.live.paused(), state.live.speaking().is_some());
    let mode = if local == mark::Mode::Idle {
        mark::orbit_mode(naru_state)
    } else {
        local
    };
    let t = state.mark_clock.elapsed().as_secs_f32();
    let level = if local == mark::Mode::Speak {
        mark::preview_level(mode, t)
    } else {
        0.
    };
    let rgb = |c: Hsla| {
        let c = c.to_rgb();
        [c.r * 255., c.g * 255., c.b * 255.]
    };
    let tp = theme::palette(cx);
    let pal = mark::orbit_palette(mode, rgb(tp.cyan), rgb(tp.violet), rgb(tp.amber));
    let skin = crate::prefs::appearance::nav_skin(state.mark_skin.as_deref());
    let mark_px = scale.len(CENTRE_MARK);
    nodes.push(
        hoverable(
            tagged("watcher-naru".to_string(), format!("Naru: {naru_state}")),
            main,
            Hover {
                key: "naru".into(),
                title: "Naru".into(),
                detail: if loaded.feed.naru_active {
                    loaded.feed.naru_state.clone()
                } else {
                    "not live".into()
                },
                state: naru_state.into(),
                src: HoverSrc::Naru,
                x: centre.0,
                y: centre.1,
                r: nr,
            },
        )
        .absolute()
        .left(px(centre.0 - nr))
        .top(px(centre.1 - nr))
        .size(px(nr * 2.))
        .rounded_full()
        .bg(tp.panel)
        .child(
            div()
                .absolute()
                .left(px(nr - mark_px / 2.))
                .top(px(scale.len(4.)))
                .size(px(mark_px))
                .child(mark::mark_with(skin, mode, t, level, pal)),
        )
        .child(label(
            nr,
            nr * 2. - scale.len(18.),
            "Naru",
            scale.font(TITLE_PX),
            fg,
            FontWeight::EXTRA_BOLD,
        ))
        .into_any_element(),
    );

    // Naru's own sub-agents.
    for (n, d) in loaded.layout.naru.iter().enumerate() {
        nodes.extend(dot(
            main,
            &scale,
            d,
            format!("watcher-agent-naru-{n}"),
            true,
            violet,
            muted,
            fg,
        ));
    }

    // Jobs, each with its sub-agent dots.
    for l in &loaded.layout.jobs {
        let job = &l.job;
        let color = colour(&job.color, muted);
        let at = scale.at(l.at);
        let r = scale.len(NODE_R);
        let id = format!("watcher-job-{}-{}", job.kind, job.id);
        let working = job.state == "working";
        let target = job_target(job);
        let node = hoverable(
            tagged(id, job.title.clone()),
            main,
            Hover {
                key: format!("{}-{}", job.kind, job.id),
                title: job.title.clone(),
                detail: l.sub.clone(),
                state: job.state.clone(),
                src: job
                    .session_id
                    .clone()
                    .map_or(HoverSrc::None, HoverSrc::Session),
                x: at.0,
                y: at.1,
                r,
            },
        );
        nodes.push(
            clickable(node, main, target.clone())
                .absolute()
                .left(px(at.0 - r))
                .top(px(at.1 - r))
                .size(px(r * 2.))
                .rounded_full()
                .border_color(color)
                .when(working, |d| d.border_4().bg(color.opacity(0.25)))
                .when(!working, |d| d.border_2())
                .when(job.state == "idle", |d| d.opacity(0.5))
                .into_any_element(),
        );
        let title_at = scale.at(Pt {
            x: l.at.x,
            y: l.title_y,
        });
        let sub_at = scale.at(Pt {
            x: l.at.x,
            y: l.sub_y,
        });
        // `.orbit-title` 800 in `--text`, `.orbit-sub` in `--muted`.
        for (text, at, units, tint, weight) in [
            (&l.title, title_at, TITLE_PX, fg, FontWeight::EXTRA_BOLD),
            (
                &l.sub,
                sub_at,
                SUB_PX,
                if job.state == "waiting" { warn } else { muted },
                FontWeight::NORMAL,
            ),
        ] {
            nodes.push(label(at.0, at.1, text, scale.font(units), tint, weight).into_any_element());
        }
        for (n, d) in l.dots.iter().enumerate() {
            nodes.extend(dot(
                main,
                &scale,
                d,
                format!("watcher-agent-{}-{}-{n}", job.kind, job.id),
                job.kind == "task",
                color,
                muted,
                fg,
            ));
        }
    }
    if loaded.feed.jobs.is_empty() {
        let at = scale.at(Pt { x: C, y: C + RING });
        nodes.push(
            label(
                at.0,
                at.1,
                "Nothing running",
                scale.font(SUB_PX),
                muted,
                FontWeight::NORMAL,
            )
            .into_any_element(),
        );
    }

    let hover = w
        .hover
        .as_ref()
        .map(|h| hover_block(h, w.chat(), &loaded.feed, size, cx));
    let chips = burst_chips(w, loaded, &scale, cx);

    let (m_down, m_move, m_up, m_out, m_wheel, m_pinch) = (
        main.clone(),
        main.clone(),
        main.clone(),
        main.clone(),
        main.clone(),
        main.clone(),
    );
    let origin = w.map_origin.clone();
    let local = move |p: gpui::Point<gpui::Pixels>| {
        let (ox, oy) = origin.get();
        (f32::from(p.x) - ox, f32::from(p.y) - oy)
    };
    let (l_down, l_move, l_wheel, l_pinch) = (local.clone(), local.clone(), local.clone(), local);
    div()
        .id("watcher-map")
        .debug_selector(|| "watcher-map".to_string())
        .relative()
        .flex_1()
        .min_h(px(0.))
        .overflow_hidden()
        // Drag to pan, wheel to zoom about the pointer (naru task 2564).
        .on_mouse_down(MouseButton::Left, move |e: &MouseDownEvent, _, cx| {
            let at = l_down(e.position);
            m_down
                .update(cx, |m, _| {
                    m.watcher.drag = Some(Drag {
                        last: at,
                        start: at,
                    });
                    m.watcher.dragged = false;
                })
                .ok();
        })
        .on_mouse_move(move |e: &MouseMoveEvent, _, cx| {
            let at = l_move(e.position);
            let pressed = e.pressed_button == Some(MouseButton::Left);
            m_move
                .update(cx, |m, cx| {
                    let w = &mut m.watcher;
                    let Some(d) = w.drag else { return };
                    if !pressed {
                        w.release();
                        return;
                    }
                    if !w.dragged && (at.0 - d.start.0).hypot(at.1 - d.start.1) > DRAG_SLOP {
                        w.dragged = true;
                        w.hover = None;
                    }
                    if w.dragged {
                        w.pan(at.0 - d.last.0, at.1 - d.last.1);
                        cx.notify();
                    }
                    w.drag = Some(Drag { last: at, ..d });
                })
                .ok();
        })
        .on_mouse_up(MouseButton::Left, move |_: &MouseUpEvent, _, cx| {
            m_up.update(cx, |m, _| m.watcher.release()).ok();
        })
        .on_mouse_up_out(MouseButton::Left, move |_: &MouseUpEvent, _, cx| {
            m_out.update(cx, |m, _| m.watcher.release()).ok();
        })
        .on_scroll(move |e: &ScrollEvent, _, cx| {
            // GPUI's delta moves the content; the web's `deltaY` is the other way
            // (wheel up = negative = zoom in), which `wheel_factor` takes.
            let dy = -f64::from(f32::from(e.delta.pixel_delta(px(16.)).y));
            let at = l_wheel(e.position);
            let factor = geo::wheel_factor(dy, e.modifiers.control);
            cx.stop_propagation();
            m_wheel
                .update(cx, |m, cx| {
                    m.watcher.zoom(factor, Some(at));
                    cx.notify();
                })
                .ok();
        })
        // A trackpad pinch: zoom about the pointer (`delta` 0.1 = 10% in).
        .on_pinch(move |e: &PinchEvent, _, cx| {
            let at = l_pinch(e.position);
            let factor = 1.0 + f64::from(e.delta);
            cx.stop_propagation();
            m_pinch
                .update(cx, |m, cx| {
                    m.watcher.zoom(factor.max(0.01), Some(at));
                    cx.notify();
                })
                .ok();
        })
        .child(lines)
        .children(nodes)
        .children(chips)
        .child(zoom_controls(main, cx))
        .child(queue_panel(main, w, loaded, cx))
        .children(hover)
        .into_any_element()
}

/// The hover block (`.orbit-hover`): name, detail line, state, then the
/// newest [`burst::HOVER_TURNS`] messages, beside the node (right, else left)
/// and kept inside the map (`tool_burst::place_hover`).
fn hover_block(
    h: &Hover,
    chat: Option<&Chat>,
    feed: &Feed,
    size: (f32, f32),
    cx: &App,
) -> AnyElement {
    let p = theme::palette(cx).clone();
    let muted = p.muted;
    let turns: Result<Vec<Turn>, &'static str> = match &h.src {
        HoverSrc::None => Err("No transcript to show."),
        HoverSrc::Naru => {
            let skip = feed.naru_recent.len().saturating_sub(burst::HOVER_TURNS);
            Ok(feed
                .naru_recent
                .iter()
                .skip(skip)
                .map(|(role, text)| Turn {
                    who: if role == "user" { "you" } else { "naru" },
                    text: burst::squash(text, burst::HOVER_CHARS),
                })
                .collect())
        }
        _ => match chat {
            Some(Chat::Turns(t)) => Ok(t.clone()),
            Some(Chat::Failed) => Err("Transcript unavailable."),
            Some(Chat::Reading) | None => Err("Reading…"),
        },
    };
    let turns = turns.and_then(|t| {
        if t.is_empty() {
            Err("Nothing said yet.")
        } else {
            Ok(t)
        }
    });
    let width = HOVER_WIDTH.min(size.0 - 16.).max(120.);
    // GPUI lays the block out after it is placed, so its height is estimated:
    // the head, then each turn's wrapped lines at the 0.9rem / 1.4 body.
    let per_line = ((width - 27.) / 7.6).max(10.);
    let height = 64.
        + match &turns {
            Ok(t) => t
                .iter()
                .map(|t| ((t.text.chars().count() as f32 + 7.) / per_line).ceil() * 20.2 + 5.6)
                .sum(),
            Err(_) => 25.6,
        };
    let height = height.min(size.1 - 16.);
    let (left, top) = burst::place_hover(
        (h.x - h.r, h.y - h.r, h.x + h.r, h.y + h.r),
        width,
        height,
        size.0,
        size.1,
    );
    let body: Vec<AnyElement> = match turns {
        Err(empty) => vec![
            tagged("watcher-hover-empty".to_string(), empty)
                .role(Role::Label)
                .mt(px(5.6))
                .text_color(muted)
                .child(empty)
                .into_any_element(),
        ],
        Ok(turns) => turns
            .into_iter()
            .enumerate()
            .map(|(i, t)| {
                // `.orbit-hover-who`: .75rem / 800, uppercase, `--muted`
                // (`--violet` for Naru).
                let who = if t.who == "naru" { p.violet } else { muted };
                tagged(
                    format!("watcher-hover-turn-{i}"),
                    format!("{}: {}", t.who, t.text),
                )
                .role(Role::Label)
                .mt(px(5.6))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .child(
                            div()
                                .mr(px(6.4))
                                .text_size(px(12.))
                                .font_weight(FontWeight::EXTRA_BOLD)
                                .text_color(who)
                                .child(t.who.to_uppercase()),
                        )
                        .child(t.text),
                )
                .into_any_element()
            })
            .collect(),
    };
    let mut drop = BoxShadow::new(px(0.), px(8.), p.shadow.opacity(0.25));
    drop.blur_radius = px(24.);
    tagged("watcher-hover".to_string(), h.title.clone())
        .role(Role::Group)
        .absolute()
        .left(px(left))
        .top(px(top))
        .w(px(width))
        .max_h(px((size.1 - 16.).max(40.)))
        .overflow_hidden()
        .px(px(13.6))
        .py(px(11.2))
        .flex()
        .flex_col()
        .rounded(tokens::RADIUS_MD)
        .border_1()
        .border_color(p.border)
        .bg(p.panel)
        .shadow(vec![drop])
        .text_color(p.text)
        .text_size(px(14.4))
        .line_height(px(20.2))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(1.6))
                .child(
                    div()
                        .font_weight(FontWeight::BOLD)
                        .child(burst::squash(&h.title, 80)),
                )
                .when(!h.detail.is_empty(), |d| {
                    d.child(
                        div()
                            .text_color(muted)
                            .text_size(px(12.8))
                            .child(burst::squash(&h.detail, 120)),
                    )
                })
                .child(
                    div()
                        .text_color(muted)
                        .text_size(px(12.8))
                        .child(h.state.clone()),
                ),
        )
        .children(body)
        .into_any_element()
}

/// Where a node's chips leave from: its centre and painted radius (px) and
/// the side they go (the web's `anchors`). A sub-agent past the dot cap
/// bursts from its job.
fn anchors(
    layout: &OrbitLayout,
    scale: &Scale,
) -> std::collections::HashMap<String, (Pt, f32, f64)> {
    let mut m = std::collections::HashMap::new();
    let centre = Pt { x: C, y: C };
    m.insert("naru".to_string(), (centre, scale.len(NARU_R), 1.0));
    for d in &layout.naru {
        m.insert(
            d.agent.key.clone(),
            (d.at, scale.len(DOT_R), burst::chip_side(centre, d.at)),
        );
    }
    for l in &layout.jobs {
        let job = (l.at, scale.len(NODE_R), burst::chip_side(centre, l.at));
        m.insert(format!("{}-{}", l.job.kind, l.job.id), job);
        for a in &l.job.agents {
            m.insert(a.key.clone(), job);
        }
        for d in &l.dots {
            m.insert(
                d.agent.key.clone(),
                (d.at, scale.len(DOT_R), burst::chip_side(l.at, d.at)),
            );
        }
    }
    m
}

/// A chip kind's colour (`.orbit-chip.<kind>`).
fn chip_colour(kind: ToolKind, p: &theme::Palette) -> Hsla {
    match kind {
        ToolKind::Shell => p.amber,
        ToolKind::Read => p.cyan,
        ToolKind::Write => p.green,
        ToolKind::Search => p.magenta,
        ToolKind::Web => p.text,
        ToolKind::Naru | ToolKind::Agent => p.violet,
        ToolKind::Other => p.muted,
    }
}

/// `orbit-chip-fly` at `t` (0..1 of the chip's life): how far out (0..1) and
/// how opaque. Out by 45% (ease-out), opaque from 15% to 75%.
fn chip_frame(t: f32) -> (f32, f32) {
    let t = t.clamp(0., 1.);
    let out = 1. - (1. - (t / 0.45).min(1.)).powi(3);
    let opacity = if t < 0.15 {
        t / 0.15
    } else if t <= 0.75 {
        1.
    } else {
        (1. - t) / 0.25
    };
    (out, opacity)
}

/// The tool-call chips in flight (naru task 2568): each leaves its node
/// sideways, away from Naru (a dot: from its job), flipped when the widest
/// would leave the map, stacked in a column; they pan and zoom with the map
/// and take no pointer.
fn burst_chips(w: &Watcher, loaded: &Loaded, scale: &Scale, cx: &App) -> Vec<AnyElement> {
    let p = theme::palette(cx).clone();
    let at = anchors(&loaded.layout, scale);
    let now = Instant::now();
    let fs = scale.font(DOT_PX * CHIP_SCALE);
    let k = scale.k as f32;
    let width = |text: &str| text.chars().count() as f32 * fs * 0.6 + fs;
    // The web flies `CHIP_FLIGHT * boost` units: here the boost is how far
    // the label floor grew the chip font past its map size.
    let flight = CHIP_FLIGHT as f32 * fs / (DOT_PX * CHIP_SCALE) as f32;
    // The side test is against the view, as the web's `vb`, not the area.
    let (vx0, _) = scale.at(Pt {
        x: scale.view.x,
        y: scale.view.y,
    });
    let (vx1, _) = scale.at(Pt {
        x: scale.view.x + scale.view.w,
        y: scale.view.y,
    });
    let mut out = Vec::new();
    for b in &w.bursts {
        let Some(&(node, r, side)) = at.get(&b.node) else {
            continue;
        };
        let (x, y) = scale.at(node);
        let texts: Vec<String> = b.chips.iter().map(burst::chip_text).collect();
        let widest = texts.iter().map(|t| width(t)).fold(0., f32::max);
        let reach = r + 6. * k + flight + widest;
        let fits = |sd: f64| {
            if sd > 0. {
                x + reach <= vx1
            } else {
                x - reach >= vx0
            }
        };
        let side = if fits(side) || !fits(-side) {
            side
        } else {
            -side
        };
        let edge = x + side as f32 * (r + 6. * k);
        let age = now.saturating_duration_since(b.born).as_secs_f32();
        for (i, (c, text)) in b.chips.iter().zip(texts).enumerate() {
            let t = (age - i as f32 * CHIP_STAGGER) / CHIP_LIFE;
            if t <= 0. || t >= 1. {
                continue;
            }
            let (go, opacity) = chip_frame(t);
            let off = burst::chip_offset(side, i, b.chips.len(), f64::from(flight), f64::from(fs));
            // Grows from half size as it leaves (`scale(.5)` to `1`).
            let grow = 0.5 + 0.5 * go;
            let (cw, ch) = (width(&text) * grow, fs * 1.5 * grow);
            let near = edge + off.x as f32 * go;
            let left = if side > 0. { near } else { near - cw };
            let cy = y + off.y as f32 * go;
            let colour = if c.error {
                p.red
            } else {
                chip_colour(c.kind, &p)
            };
            out.push(
                tagged(
                    format!("watcher-chip-{}-{}-{i}", b.node, b.id),
                    text.clone(),
                )
                .role(Role::Label)
                .absolute()
                .left(px(left))
                .top(px(cy - ch / 2.))
                .w(px(cw))
                .h(px(ch))
                .flex()
                .items_center()
                .justify_center()
                .whitespace_nowrap()
                .rounded(px(fs * 0.45 * grow))
                .border_2()
                .border_color(colour)
                .bg(p.panel_raised)
                .text_color(if c.error { p.red } else { p.text_h })
                .font_family(tokens::FONT_MONO)
                .font_weight(FontWeight::BOLD)
                .text_size(px(fs * grow))
                .opacity(opacity)
                .child(text)
                .into_any_element(),
            );
        }
    }
    out
}

/// One sub-agent dot with its label under it.
#[allow(clippy::too_many_arguments)]
fn dot(
    main: &WeakEntity<Main>,
    scale: &Scale,
    d: &geo::DotLayout,
    id: String,
    transcript: bool,
    job_color: Hsla,
    muted: Hsla,
    text: Hsla,
) -> Vec<AnyElement> {
    let at = scale.at(d.at);
    let r = scale.len(DOT_R);
    let state = d.agent.state.as_str();
    let mut disc = hoverable(
        tagged(id, d.text.clone()),
        main,
        Hover {
            key: d.agent.key.clone(),
            title: d.agent.label.clone(),
            detail: d
                .agent
                .detail
                .clone()
                .unwrap_or_else(|| d.agent.role.clone()),
            state: state.to_string(),
            src: agent_src(&d.agent, transcript),
            x: at.0,
            y: at.1,
            r,
        },
    )
    .absolute()
    .left(px(at.0 - r))
    .top(px(at.1 - r))
    .size(px(r * 2.))
    .rounded_full()
    .border_2();
    disc = match state {
        // Working: the job's colour, glowing.
        "working" => disc.border_color(job_color).bg(job_color),
        // Waiting: dashed and grey.
        "waiting" => disc.border_dashed().border_color(muted),
        // Done: grey, ticked in its label.
        _ => disc.border_color(muted).bg(muted.opacity(0.5)),
    };
    let text_at = scale.at(Pt {
        x: d.at.x,
        y: d.text_y,
    });
    vec![
        disc.into_any_element(),
        // `.orbit-dot text`: 700 in `color-mix(job 60%, --text)`.
        label(
            text_at.0,
            text_at.1,
            &d.text,
            scale.font(DOT_PX),
            text.blend(job_color.opacity(0.6)),
            FontWeight::BOLD,
        )
        .into_any_element(),
    ]
}

/// `.orbit-zoom`: + / - / Fit, top-left over the map.
fn zoom_controls(main: &WeakEntity<Main>, cx: &App) -> AnyElement {
    let p = theme::palette(cx).clone();
    let button =
        |id: &'static str, text: &'static str, label: &'static str, act: fn(&mut Watcher)| {
            let main = main.clone();
            tagged(id.to_string(), label)
                .min_w(px(32.))
                .px(px(8.))
                .py(px(3.2))
                .flex()
                .justify_center()
                .border_1()
                .border_color(p.border)
                .rounded(tokens::RADIUS_MD)
                .bg(card(&p))
                .text_color(p.text)
                .text_size(px(14.4))
                .cursor_pointer()
                // A press on a button is not the start of a pan.
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, _, cx| {
                    main.update(cx, |m, cx| {
                        act(&mut m.watcher);
                        cx.notify();
                    })
                    .ok();
                })
                .child(text)
        };
    div()
        .absolute()
        .top_0()
        .left_0()
        .flex()
        .gap(px(4.))
        .child(button("watcher-zoom-in", "+", "Zoom in", |w| {
            w.zoom(1.25, None)
        }))
        .child(button("watcher-zoom-out", "\u{2212}", "Zoom out", |w| {
            w.zoom(0.8, None)
        }))
        .child(button("watcher-fit", "Fit", "Fit to content", Watcher::fit))
        .into_any_element()
}

/// The queue, over the map's top-right corner.
fn queue_panel(main: &WeakEntity<Main>, w: &Watcher, loaded: &Loaded, cx: &App) -> AnyElement {
    let p = theme::palette(cx).clone();
    let muted = p.muted;
    let total = loaded.feed.queue.len();
    let title = format!("Queue ({total})");
    let collapsed = w.queue_collapsed;
    let toggle = main.clone();
    // `.orbit-panel-toggle`: no fill of its own; the title 1.1rem / 700, the
    // chevron `--muted` (`--text` on hover).
    let head = tagged("watcher-queue-toggle".to_string(), title.clone())
        .flex()
        .items_center()
        .gap(px(9.6))
        .text_color(p.text)
        .cursor_pointer()
        .when(!collapsed, |d| d.mb(px(5.6)))
        .on_click(move |_, _, cx| {
            toggle
                .update(cx, |m, cx| {
                    m.watcher.queue_collapsed = !m.watcher.queue_collapsed;
                    cx.notify();
                })
                .ok();
        })
        .child(
            div()
                .flex_1()
                .text_size(px(17.6))
                .font_weight(FontWeight::BOLD)
                .child(title.clone()),
        )
        .child(
            div()
                .text_color(muted)
                .group_hover("watcher-queue-head", |s| s.text_color(p.text))
                .child(if collapsed { "▸" } else { "▾" }),
        )
        .group("watcher-queue-head");
    let groups = geo::group_queue(&loaded.feed.queue, &loaded.feed.projects);
    let list = (!collapsed).then(|| {
        let body: Vec<AnyElement> = if groups.is_empty() {
            vec![
                div()
                    .text_color(muted)
                    .child("Nothing queued")
                    .into_any_element(),
            ]
        } else {
            groups
                .iter()
                .map(|g| {
                    let proj = if g.workflow {
                        muted
                    } else {
                        colour(&g.color, muted)
                    };
                    let items = g.items.iter().map(|q| {
                        let id = format!("watcher-queue-{}-{}", q.kind, q.id);
                        // `.orbit-item`: a chip with the project's 6px inset
                        // bar and a 2px inset ring of it at 45%; a workflow's
                        // is a muted bar and a dashed muted edge.
                        let mut bar = vec![BoxShadow::new(px(6.), px(0.), proj).inset()];
                        if !g.workflow {
                            let mut ring = BoxShadow::new(px(0.), px(0.), proj.opacity(0.45));
                            ring.spread_radius = px(2.);
                            bar.push(ring.inset());
                        }
                        let hover = p.surface_hover;
                        let row = tagged(id, q.title.clone())
                            .mt(tokens::SPACE_0_25)
                            // The web's dashed edge is an outline that takes
                            // no room; the 2px border here comes out of the
                            // padding so both chips are the same size.
                            .when(!g.workflow, |d| d.pl(px(14.4)).pr(px(8.8)).py(px(4.8)))
                            .when(g.workflow, |d| d.pl(px(12.4)).pr(px(6.8)).py(px(2.8)))
                            .rounded(tokens::RADIUS_SM)
                            .bg(p.surface_raised)
                            .shadow(bar)
                            .when(g.workflow, |d| {
                                d.border_2()
                                    .border_dashed()
                                    .border_color(muted.opacity(0.6))
                            })
                            .text_color(p.text)
                            .text_size(px(14.))
                            .font_weight(tokens::WEIGHT_HEADING)
                            .truncate()
                            .when(q.blocked, |d| d.opacity(0.55))
                            .hover(move |s| s.bg(hover))
                            .child(q.title.clone());
                        clickable(row, main, queued_target(q))
                    });
                    // `.orbit-group h3`: .85rem / 800 in
                    // `color-mix(--proj 65%, --text)` (`--muted` for workflows).
                    let head = if g.workflow {
                        muted
                    } else {
                        p.text.blend(proj.opacity(0.65))
                    };
                    div()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .mb(tokens::SPACE_0_25)
                                .text_size(tokens::TEXT_SM)
                                .font_weight(FontWeight::EXTRA_BOLD)
                                .text_color(head)
                                .child(g.name.clone()),
                        )
                        .children(items)
                        .into_any_element()
                })
                .collect()
        };
        div()
            .id("watcher-queue-list")
            .max_h(px(320.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(9.6))
            .children(body)
    });
    // `.orbit-queue`: a borderless `--r-md` card of `--surface` laid over
    // `--bg`, `.7rem .8rem` padding (`.35rem .6rem` folded), its top-right
    // corner on the map's, with a `0 2px 10px rgba(0,0,0,.18)` shadow.
    let mut drop = BoxShadow::new(px(0.), px(2.), gpui::black().opacity(0.18));
    drop.blur_radius = px(10.);
    tagged("watcher-queue".to_string(), format!("Queue ({total})"))
        .role(Role::Group)
        .absolute()
        .top_0()
        .right_0()
        .when(!collapsed, |d| {
            d.w(px(QUEUE_WIDTH)).max_w_full().px(px(12.8)).py(px(11.2))
        })
        .when(collapsed, |d| d.px(px(9.6)).py(px(5.6)))
        .flex()
        .flex_col()
        .rounded(tokens::RADIUS_MD)
        .bg(card(&p))
        .shadow(vec![drop])
        // The queue is not the map: a press or a wheel over it neither pans nor zooms.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_scroll(|_, _, cx| cx.stop_propagation())
        .child(head)
        .children(list)
        .into_any_element()
}

/// The fill of the queue and stats cards: `--surface` over `--bg`, opaque so
/// the map does not show through.
fn card(p: &theme::Palette) -> Hsla {
    p.bg.blend(p.surface)
}

fn sparkline(values: Vec<f64>, color: Hsla) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            if values.is_empty() {
                return;
            }
            let (w, h) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
            let step = if values.len() > 1 {
                w / (values.len() - 1) as f32
            } else {
                0.
            };
            // `.orbit-spark polyline`: a 2.5px stroke.
            let mut path = PathBuilder::stroke(px(2.5));
            for (i, v) in values.iter().enumerate() {
                let y = h - (v.clamp(0., 100.) / 100.) as f32 * h;
                let x = if values.len() > 1 { i as f32 * step } else { w };
                let p = point(bounds.origin.x + px(x), bounds.origin.y + px(y));
                if i == 0 {
                    path.move_to(p);
                    if values.len() == 1 {
                        path.line_to(point(bounds.origin.x, p.y));
                    }
                } else {
                    path.line_to(p);
                }
            }
            if let Ok(path) = path.build() {
                window.paint_path(path, color);
            }
        },
    )
    .w_full()
    .h(px(20.8))
}

/// `now` as `23%`, or `—`.
fn percent(v: Option<f64>) -> String {
    v.map_or_else(|| "—".to_string(), |v| format!("{}%", v.round()))
}

/// The newest percent as an accessibility label: `23%`, `unavailable` when the
/// host cannot report it.
fn stat_label(v: Option<f64>) -> String {
    v.map_or_else(|| "unavailable".to_string(), |v| format!("{}%", v.round()))
}

/// One stats row: id, name, the newest percent, the history to draw (`None` =
/// unavailable).
type StatRow = (&'static str, &'static str, Option<f64>, Option<Vec<f64>>);

fn stats_strip(main: &WeakEntity<Main>, w: &Watcher, stats: &SystemStats, cx: &App) -> AnyElement {
    let p = theme::palette(cx).clone();
    let muted = p.muted;
    let h = &stats.history;
    let mem_pct = |used: u64, total: u64| geo::pct(Some(used as f64), Some(total as f64));
    let cpu: Vec<f64> = h.iter().map(|s| s.cpu_pct).collect();
    let mem: Vec<f64> = h
        .iter()
        .map(|s| mem_pct(s.mem_used_bytes, s.mem_total_bytes).unwrap_or(0.))
        .collect();
    let gpu: Vec<f64> = h.iter().filter_map(|s| s.gpu_pct).collect();
    let s = &stats.sample;
    let gpu_now = if stats.gpu_available { s.gpu_pct } else { None };
    let disk = geo::pct(
        s.disk_used_bytes.map(|v| v as f64),
        s.disk_total_bytes.map(|v| v as f64),
    );
    // `.orbit-stat.cpu`..`.mem`..`.gpu`: each stat's own `--stat` colour.
    let rows: [(StatRow, Hsla); 3] = [
        (("cpu", "CPU", Some(s.cpu_pct), Some(cpu)), p.green),
        (
            (
                "mem",
                "MEM",
                mem_pct(s.mem_used_bytes, s.mem_total_bytes),
                Some(mem),
            ),
            p.cyan,
        ),
        (
            ("gpu", "GPU", gpu_now, (stats.gpu_available).then_some(gpu)),
            p.violet,
        ),
    ];
    let collapsed = w.stats_collapsed;
    // `.orbit-stat-mini`: name and newest percent only, .3rem apart.
    let minis: Vec<AnyElement> = if collapsed {
        rows.iter()
            .map(|((id, name, now, _), colour)| (*id, *name, *now, *colour))
            .chain([("disk", "DISK", disk, p.amber)])
            .map(|(id, name, now, colour)| {
                tagged(format!("watcher-stat-{id}"), stat_label(now))
                    .role(Role::Group)
                    .flex()
                    .gap(px(4.8))
                    .text_size(px(14.))
                    .child(
                        div()
                            .font_weight(FontWeight::BOLD)
                            .text_color(muted)
                            .child(name),
                    )
                    .child(
                        div()
                            .font_weight(FontWeight::EXTRA_BOLD)
                            .text_color(colour)
                            .child(percent(now)),
                    )
                    .into_any_element()
            })
            .collect()
    } else {
        Vec::new()
    };
    let toggle = main.clone();
    // `.orbit-panel-toggle`, as the queue's; collapsed, it is the whole card:
    // the four `.orbit-stat-mini` percents on one wrapping line.
    let head = tagged(
        "watcher-stats-toggle".to_string(),
        if collapsed { "System stats" } else { "System" },
    )
    .flex()
    .items_center()
    .gap(px(9.6))
    .when(collapsed, |d| d.flex_wrap().gap_x(px(12.)).gap_y(px(5.6)))
    .text_color(p.text)
    .cursor_pointer()
    .on_click(move |_, _, cx| {
        toggle
            .update(cx, |m, cx| {
                m.watcher.stats_collapsed = !m.watcher.stats_collapsed;
                cx.notify();
            })
            .ok();
    })
    .when(!collapsed, |d| {
        d.child(
            div()
                .flex_1()
                .text_size(px(17.6))
                .font_weight(FontWeight::BOLD)
                .child("System"),
        )
    })
    .when(collapsed, |d| d.children(minis))
    .child(
        div()
            .ml_auto()
            .text_color(muted)
            .group_hover("watcher-stats-head", |s| s.text_color(p.text))
            .child(if collapsed { "▸" } else { "▾" }),
    )
    .group("watcher-stats-head");
    // `.orbit-stat`: a 2.75rem / 1fr / 2.75rem grid, .5rem apart, .875rem;
    // the name 700 `--muted`, the value 800 in the stat's colour, right-aligned.
    let stat = |tag: String,
                label: String,
                name: &'static str,
                graph: Option<AnyElement>,
                now: String,
                colour: Hsla| {
        tagged(tag, label)
            .role(Role::Group)
            .flex()
            .items_center()
            .gap(tokens::SPACE_0_5)
            .text_size(px(14.))
            .child(
                div()
                    .w(px(44.))
                    .flex_none()
                    .whitespace_nowrap()
                    .font_weight(FontWeight::BOLD)
                    .text_color(muted)
                    .child(name),
            )
            .child(div().flex_1().min_w(px(0.)).children(graph))
            .child(
                div()
                    .w(px(44.))
                    .flex_none()
                    .flex()
                    .justify_end()
                    .font_weight(FontWeight::EXTRA_BOLD)
                    .text_color(colour)
                    .child(now),
            )
    };
    let stat_rows = rows.into_iter().map(|((id, name, now, values), colour)| {
        let graph = (!collapsed).then(|| match values {
            Some(values) => sparkline(values, colour).into_any_element(),
            // `span.orbit-spark`: .8rem.
            None => div()
                .text_size(px(12.8))
                .text_color(muted)
                .child("unavailable")
                .into_any_element(),
        });
        stat(
            format!("watcher-stat-{id}"),
            stat_label(now),
            name,
            graph,
            percent(now),
            colour,
        )
    });
    // `.orbit-meter`: a .6rem pill, `rgba(muted,.3)` track, `--amber` fill.
    let meter = (!collapsed).then(|| {
        div()
            .h(px(9.6))
            .rounded(tokens::RADIUS_PILL)
            .bg(muted.opacity(0.3))
            .overflow_hidden()
            .child(
                div()
                    .h_full()
                    .w(gpui::relative(
                        (disk.unwrap_or(0.) / 100.).clamp(0., 1.) as f32
                    ))
                    .bg(p.amber),
            )
            .into_any_element()
    });
    let disk_row = stat(
        "watcher-stat-disk".to_string(),
        stat_label(disk),
        "DISK",
        meter,
        percent(disk),
        p.amber,
    );
    // `.orbit-stats`: the queue's card without its shadow, stacked rows .4rem
    // apart, up to 22rem wide.
    tagged("watcher-stats".to_string(), "System stats")
        .flex_none()
        .self_start()
        .flex()
        .flex_col()
        .gap(px(6.4))
        .when(!collapsed, |d| {
            d.w(px(352.)).max_w_full().px(px(12.8)).py(px(11.2))
        })
        .when(collapsed, |d| d.max_w_full().px(px(9.6)).py(px(5.6)))
        .rounded(tokens::RADIUS_MD)
        .bg(card(&p))
        .child(head)
        .when(!collapsed, |d| d.children(stat_rows).child(disk_row))
        .into_any_element()
}

#[cfg(test)]
mod agents_pane_tests {
    use super::*;

    #[test]
    fn the_agents_pane_lists_what_the_web_lists_as_running() {
        let session = |id: &str, state: &str, shells: u32, model: Option<&str>| -> AgentSession {
            serde_json::from_value(serde_json::json!({
                "id": id, "cwd": "/tmp", "kind": "background", "startedAt": 1,
                "sessionId": format!("{id}-sid"), "name": format!("name {id}"),
                "state": state, "liveShells": shells, "model": model,
            }))
            .unwrap()
        };
        let all = vec![
            session("a", "working", 0, Some("opus")),
            session("b", "done", 0, None),
            session("c", "done", 2, None),
            session("d", "blocked", 0, None),
        ];
        let ids: Vec<_> = running_sessions(&all)
            .iter()
            .map(|s| s.id.clone().unwrap())
            .collect();
        assert_eq!(ids, ["a", "c", "d"]);
        assert_eq!(session_line(&all[0]), "name a · working · opus");
        assert_eq!(
            session_line(&all[2]),
            "name c · done · 0 sub-agents, 2 shells"
        );
    }
}
