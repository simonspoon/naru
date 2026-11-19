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

use crate::orbit_layout::{
    self as geo, Agent, C, DOT_PX, DOT_R, Feed, Job, NARU_R, NODE_R, OrbitLayout, Pt, Queued, RING,
    SUB_PX, TITLE_PX, ViewBox,
};
use crate::panels::tagged;
use crate::{Main, route};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, BorderStyle, Corners, Div, Hsla, InteractiveElement,
    IntoElement, ParentElement, PathBuilder, Role, Stateful, StatefulInteractiveElement, Styled,
    WeakEntity, Window, canvas, div, point, px, quad, transparent_black,
};
use gpui_component::ActiveTheme;
use gpui_component::theme::try_parse_color;
use naru::core::agents;
use naru::core::{Store, SystemStats};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

pub const ROUTE: &str = "agent-watcher";

/// How often the feed and the stats are read while the screen is open (the web
/// page's `pollMs`).
pub const TICK: Duration = Duration::from_secs(5);

/// How far back the orbit reads sub-agent transcripts (`ORBIT_WATCH_MINUTES` in
/// `src/api.rs`).
const WATCH_MINUTES: i64 = 60;

/// The map's size before the first paint reports the real one.
const DEFAULT_MAP: (f32, f32) = (800., 500.);

/// Smallest label on screen, in pixels (the map is scaled to fit, so a crowded
/// ring in a small window would otherwise be unreadable).
const MIN_LABEL_PX: f32 = 9.;

const QUEUE_WIDTH: f32 = 240.;
const HOVER_WIDTH: f32 = 230.;

/// One feed read: the store half on the data thread over the process half
/// (sessions and transcript rows) that was captured when it was made. Keeping
/// it as a closure lets a `Changes` rebuild the feed without spawning `claude`
/// again, and keeps `AgentWatchRow` (not nameable outside `core`) out of the
/// signatures.
type Build = Arc<dyn Fn(&mut Store) -> naru::core::Result<Feed> + Send + Sync>;

/// A node the pointer is over: its block (name, detail, state), placed beside
/// it in map-area pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct Hover {
    pub key: String,
    pub title: String,
    pub detail: String,
    pub state: String,
    x: f32,
    y: f32,
    r: f32,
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
    hover: Option<Hover>,
    /// The map area's size, written by its canvas on every layout.
    map_size: Rc<Cell<(f32, f32)>>,
}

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
            hover: None,
            map_size: Rc::new(Cell::new(DEFAULT_MAP)),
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

    pub fn queue_collapsed(&self) -> bool {
        self.queue_collapsed
    }

    pub fn stats_collapsed(&self) -> bool {
        self.stats_collapsed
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
        }
    };
}

fn feed_of(o: &naru::core::AgentOrbit) -> Feed {
    Feed {
        now: o.now,
        naru_active: o.naru.active,
        naru_state: o.naru.state.clone(),
        naru_agents: o.naru.agents.iter().map(|a| agent!(a)).collect(),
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
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
        naru::core::orbit::from_store(store, now, sessions, rows).map(|o| feed_of(&o))
    })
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
    /// Loads the feed and the stats (and starts the poller) when the Agent
    /// watcher is the open screen. `full` re-reads the sessions; a `Changes`
    /// passes `false` and reuses the last read's sessions.
    pub(crate) fn load_watcher(
        &mut self,
        full: bool,
        window: &Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.screen() != ROUTE {
            return;
        }
        if full {
            // Opening the screen: a hover from an earlier visit is stale.
            self.watcher.hover = None;
        }
        self.start_watcher_poll(window, cx);
        self.refresh_watcher(full, window, cx);
        // The poller reads the stats; a `Changes` only until the first lands
        // (a launch onto this screen opens it through a `Changes`).
        if full || self.watcher.stats.is_none() {
            self.refresh_stats(window, cx);
        }
    }

    /// One poller per visit: every [`TICK`] a full read and a stats read, until
    /// the screen is left.
    fn start_watcher_poll(&mut self, window: &Window, cx: &mut gpui::Context<Self>) {
        if self.watcher.polling {
            return;
        }
        self.watcher.polling = true;
        let executor = cx.background_executor().clone();
        cx.spawn_in(window, async move |this, cx| {
            loop {
                executor.timer(TICK).await;
                let keep = this.update_in(cx, |this, window, cx| {
                    if this.screen() != ROUTE {
                        this.watcher.polling = false;
                        return false;
                    }
                    if !this.watcher.proc_loading {
                        this.refresh_watcher(true, window, cx);
                    }
                    this.refresh_stats(window, cx);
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
                    Ok(feed) => {
                        let layout = geo::layout_orbit(&feed.jobs, &feed.naru_agents, feed.now);
                        let view = geo::fit_view(&geo::orbit_boxes(&layout), 30.0);
                        if w.hover.as_ref().is_some_and(|h| !has_node(&feed, &h.key)) {
                            w.hover = None;
                        }
                        w.data = Some(Loaded { feed, layout, view });
                        w.error = None;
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
fn label(x: f32, baseline: f32, text: &str, size: f32, color: Hsla) -> Div {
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
        .child(text.to_string())
}

fn hoverable(el: Stateful<Div>, main: &WeakEntity<Main>, h: Hover) -> Stateful<Div> {
    let main = main.clone();
    el.on_hover(move |on, _, cx| {
        let (h, on) = (h.clone(), *on);
        main.update(cx, move |m, cx| {
            if on {
                m.watcher.hover = Some(h);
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
        main.update(cx, |m, cx| m.open_target(target, window, cx))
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
    if state.screen() != ROUTE {
        return None;
    }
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
    Some(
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
            .into_any_element(),
    )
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
    let (muted, border, popover) = (theme.muted_foreground, theme.border, theme.popover);
    let (warn, violet, fg, accent) = (theme.warning, theme.info, theme.foreground, theme.primary);
    let size = w.map_size.get();
    let scale = Scale::new(loaded.view, size);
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
    let main_for_size = main.clone();
    let lines = canvas(
        move |bounds, _, cx| {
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

    // Naru's disc, at the centre.
    let naru_state = geo::naru_indicator(loaded.feed.naru_active, &loaded.feed.naru_state);
    let nr = scale.len(NARU_R);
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
        .border_2()
        .border_color(accent)
        .bg(popover)
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .child(div().text_size(px(scale.font(TITLE_PX))).child("Naru"))
        .child(
            div()
                .text_size(px(scale.font(SUB_PX)))
                .text_color(muted)
                .child(naru_state),
        )
        .into_any_element(),
    );

    // Naru's own sub-agents.
    for (n, d) in loaded.layout.naru.iter().enumerate() {
        nodes.extend(dot(
            main,
            &scale,
            d,
            format!("watcher-agent-naru-{n}"),
            violet,
            muted,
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
        for (text, at, units, tint) in [
            (&l.title, title_at, TITLE_PX, fg),
            (
                &l.sub,
                sub_at,
                SUB_PX,
                if job.state == "waiting" { warn } else { muted },
            ),
        ] {
            nodes.push(label(at.0, at.1, text, scale.font(units), tint).into_any_element());
        }
        for (n, d) in l.dots.iter().enumerate() {
            nodes.extend(dot(
                main,
                &scale,
                d,
                format!("watcher-agent-{}-{}-{n}", job.kind, job.id),
                color,
                muted,
            ));
        }
    }
    if loaded.feed.jobs.is_empty() {
        let at = scale.at(Pt { x: C, y: C + RING });
        nodes.push(
            label(at.0, at.1, "Nothing running", scale.font(SUB_PX), muted).into_any_element(),
        );
    }

    let hover = w.hover.as_ref().map(|h| {
        let left = if h.x + h.r + 8. + HOVER_WIDTH > size.0 {
            h.x - h.r - 8. - HOVER_WIDTH
        } else {
            h.x + h.r + 8.
        };
        div()
            .id("watcher-hover")
            .absolute()
            .left(px(left.max(0.)))
            .top(px((h.y - h.r).max(0.)))
            .w(px(HOVER_WIDTH))
            .p_2()
            .gap_1()
            .flex()
            .flex_col()
            .rounded(theme.radius)
            .border_1()
            .border_color(border)
            .bg(popover)
            .child(
                div()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(h.title.clone()),
            )
            .child(div().text_color(muted).child(h.detail.clone()))
            .child(div().text_color(muted).child(h.state.clone()))
    });

    div()
        .id("watcher-map")
        .relative()
        .flex_1()
        .min_h(px(0.))
        .overflow_hidden()
        .rounded(theme.radius)
        .border_1()
        .border_color(border)
        .child(lines)
        .children(nodes)
        .child(queue_panel(main, w, loaded, cx))
        .children(hover)
        .into_any_element()
}

/// One sub-agent dot with its label under it.
fn dot(
    main: &WeakEntity<Main>,
    scale: &Scale,
    d: &geo::DotLayout,
    id: String,
    job_color: Hsla,
    muted: Hsla,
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
        label(text_at.0, text_at.1, &d.text, scale.font(DOT_PX), muted).into_any_element(),
    ]
}

/// The queue, over the map's top-right corner.
fn queue_panel(main: &WeakEntity<Main>, w: &Watcher, loaded: &Loaded, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let (muted, border, popover, hot) = (
        theme.muted_foreground,
        theme.border,
        theme.popover,
        theme.list_active,
    );
    let total = loaded.feed.queue.len();
    let title = format!("Queue ({total})");
    let collapsed = w.queue_collapsed;
    let toggle = main.clone();
    let head = tagged("watcher-queue-toggle".to_string(), title.clone())
        .flex()
        .justify_between()
        .gap_2()
        .px_2()
        .h(px(26.))
        .items_center()
        .cursor_pointer()
        .hover(move |s| s.bg(hot))
        .on_click(move |_, _, cx| {
            toggle
                .update(cx, |m, cx| {
                    m.watcher.queue_collapsed = !m.watcher.queue_collapsed;
                    cx.notify();
                })
                .ok();
        })
        .child(title.clone())
        .child(if collapsed { "▸" } else { "▾" });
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
                    let tint = if g.workflow {
                        muted
                    } else {
                        colour(&g.color, muted)
                    };
                    let items = g.items.iter().map(|q| {
                        let id = format!("watcher-queue-{}-{}", q.kind, q.id);
                        let row = tagged(id, q.title.clone())
                            .px_2()
                            .py_1()
                            .truncate()
                            .when(q.blocked, |d| d.opacity(0.5))
                            .hover(move |s| s.bg(hot))
                            .child(q.title.clone());
                        clickable(row, main, queued_target(q))
                    });
                    div()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .px_2()
                                .text_color(tint)
                                .child(div().w(px(3.)).h(px(12.)).bg(tint))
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
            .gap_2()
            .pb_2()
            .children(body)
    });
    tagged("watcher-queue".to_string(), format!("Queue ({total})"))
        .role(Role::Group)
        .absolute()
        .top(px(8.))
        .right(px(8.))
        .w(px(QUEUE_WIDTH))
        .flex()
        .flex_col()
        .rounded(theme.radius)
        .border_1()
        .border_color(border)
        .bg(popover)
        .child(head)
        .children(list)
        .into_any_element()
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
            let mut path = PathBuilder::stroke(px(1.5));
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
    .w(px(120.))
    .h(px(30.))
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
    let theme = cx.theme();
    let (muted, border, accent, hot) = (
        theme.muted_foreground,
        theme.border,
        theme.primary,
        theme.list_active,
    );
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
    let rows: [StatRow; 3] = [
        ("cpu", "CPU", Some(s.cpu_pct), Some(cpu)),
        (
            "mem",
            "MEM",
            mem_pct(s.mem_used_bytes, s.mem_total_bytes),
            Some(mem),
        ),
        ("gpu", "GPU", gpu_now, (stats.gpu_available).then_some(gpu)),
    ];
    let collapsed = w.stats_collapsed;
    let toggle = main.clone();
    let head = tagged("watcher-stats-toggle".to_string(), "System")
        .flex()
        .gap_2()
        .px_2()
        .h(px(26.))
        .items_center()
        .cursor_pointer()
        .hover(move |s| s.bg(hot))
        .on_click(move |_, _, cx| {
            toggle
                .update(cx, |m, cx| {
                    m.watcher.stats_collapsed = !m.watcher.stats_collapsed;
                    cx.notify();
                })
                .ok();
        })
        .child(if collapsed {
            "▸ System"
        } else {
            "▾ System"
        });
    let stat_rows = rows.into_iter().map(|(id, name, now, values)| {
        let (shown, tag) = (stat_label(now), format!("watcher-stat-{id}"));
        let graph = if collapsed {
            None
        } else {
            Some(match values {
                Some(values) => sparkline(values, accent).into_any_element(),
                None => div()
                    .w(px(120.))
                    .text_color(muted)
                    .child("unavailable")
                    .into_any_element(),
            })
        };
        tagged(tag, shown)
            .role(Role::Group)
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .w(px(36.))
                    .flex_none()
                    .whitespace_nowrap()
                    .text_color(muted)
                    .child(name),
            )
            .children(graph)
            .child(div().w(px(44.)).child(percent(now)))
    });
    let disk_row = tagged("watcher-stat-disk".to_string(), stat_label(disk))
        .role(Role::Group)
        .flex()
        .items_center()
        .gap_2()
        .child(div().w(px(36.)).text_color(muted).child("DISK"))
        .when(!collapsed, |d| {
            d.child(
                div()
                    .w(px(120.))
                    .h(px(8.))
                    .rounded(theme.radius)
                    .border_1()
                    .border_color(border)
                    .child(
                        div()
                            .h_full()
                            .w(gpui::relative(
                                (disk.unwrap_or(0.) / 100.).clamp(0., 1.) as f32
                            ))
                            .bg(accent),
                    ),
            )
        })
        .child(div().w(px(44.)).child(percent(disk)));
    div()
        .flex()
        .flex_col()
        .rounded(theme.radius)
        .border_1()
        .border_color(border)
        .child(head)
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap_4()
                .px_2()
                .pb_2()
                .children(stat_rows)
                .child(disk_row),
        )
        .into_any_element()
}
