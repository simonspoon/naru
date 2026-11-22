//! The rest of the web header (task 2981, part B): the brand's version, the
//! project switcher chip and its RECENT menu, the Inbox link with its unread
//! badge, the live controls, and the plan-limit chips. The nav toggle, the
//! brand, `⋯` and "Go to" stay in `lib.rs::render_header`, which only wires
//! these in. The pure parts (unread count, recents, the context readout, the
//! live controls' labels, the usage windows) are tested here; the headless
//! tests are `tests/header.rs` and the header section of `tests/live.rs`.
//!
//! Ports of `frontend/src/{inboxRead,recentProjects,liveSession,liveHead,
//! projectStatus}.ts`, `components/{ProjectSwitcher,ProjectChips,
//! LiveOrb}.tsx` and App.tsx's `HeaderUsage`.

use crate::cc::{Severity, usage_pct, usage_severity};
use crate::icons::Glyph;
use crate::live::{Mic, Pending};
use crate::panels::{tagged, tip};
use crate::serve::Serve;
use crate::theme::{self, tokens};
use crate::{Main, inbox, route};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    BoxShadow, Context, Div, FontWeight, Hsla, InteractiveElement, IntoElement, KeyDownEvent,
    MouseButton, ParentElement, Role, Stateful, StatefulInteractiveElement, Styled, Task, Window,
    deferred, div, px,
};
use naru::core::{CcUsage, InboxItem, Project, ProjectCounts, ProjectGitStatus};
use std::time::{Duration, Instant};

/// How many recents the switcher shows (the list itself is the Projects
/// pane's, `projects_pane::PanePref::recent`, as both read `loadRecent` on
/// the web).
const SHOWN_RECENT: usize = 5;

/// The plan-limit chips poll on the server's 60s cache TTL.
const USAGE_POLL: Duration = Duration::from_secs(60);

/// The switcher's branch and dirty marks poll as the web's `status-app-git`.
const GIT_POLL: Duration = Duration::from_secs(10);

/// The voice guard switch is read again this often while a session is live.
const GUARD_POLL: Duration = Duration::from_secs(15);

// ---- pure logic ---------------------------------------------------------

/// How many items are still unread: not read and not archived (`unreadCount`).
pub fn unread_count(items: &[InboxItem]) -> usize {
    items
        .iter()
        .filter(|i| i.read_at.is_none() && i.archived_at.is_none())
        .count()
}

/// The switcher's rows (`recentProjects`): up to `limit` remembered projects
/// that still exist, in recency order; with none, the first `limit` projects.
pub fn recent_projects<'a>(
    projects: &[&'a Project],
    recent: &[i64],
    limit: usize,
) -> Vec<&'a Project> {
    let mut rows: Vec<&Project> = Vec::new();
    for id in recent {
        if let Some(p) = projects.iter().find(|p| p.id == *id)
            && !rows.iter().any(|r| r.id == p.id)
        {
            rows.push(p);
        }
        if rows.len() == limit {
            break;
        }
    }
    if rows.is_empty() {
        projects.iter().take(limit).copied().collect()
    } else {
        rows
    }
}

/// The driving agent's context size, compact (`contextLabel`): `950 ctx`,
/// `38.5k ctx`, `1.2M ctx`. `None` when unknown.
pub fn context_label(tokens: Option<i64>) -> Option<String> {
    let tokens = tokens.filter(|t| *t >= 0)? as f64;
    let trim = |n: f64| format!("{n:.1}").trim_end_matches(".0").to_string();
    if tokens < 1000. {
        return Some(format!("{} ctx", tokens.round()));
    }
    let k = (tokens / 100.).round() / 10.;
    if k < 1000. {
        return Some(format!("{} ctx", trim(k).to_string() + "k"));
    }
    Some(format!(
        "{} ctx",
        trim((tokens / 100_000.).round() / 10.) + "M"
    ))
}

/// A project's queued (`todo`) and running (`in_progress`) counts, the two
/// chips `buildStatuses` makes from tasks.
pub fn queued_running(counts: Option<&[ProjectCounts]>, id: i64) -> (i64, i64) {
    counts
        .and_then(|all| all.iter().find(|c| c.project_id == id))
        .map_or((0, 0), |c| (c.todo, c.in_progress))
}

/// A project's branch (only when it is not `main`/`master`) and whether its
/// tree is dirty or ahead of its upstream: `buildStatuses`' git half, read
/// from serve's `GET /api/git-status` as the web reads it.
pub fn git_marks(git: Option<&[ProjectGitStatus]>, id: i64) -> (Option<String>, bool) {
    git.and_then(|all| all.iter().find(|g| g.project_id == id))
        .map_or((None, false), |g| {
            let branch = (!["main", "master"].contains(&g.git.branch.as_str()))
                .then(|| g.git.branch.clone());
            (branch, g.git.dirty > 0 || g.git.ahead > 0)
        })
}

/// The chips the header shows: label, title, percent, for each window the
/// plan meters (`HeaderUsage`).
pub fn usage_windows(usage: &CcUsage) -> Vec<(&'static str, &'static str, f64)> {
    [
        ("5h", "5-hour session window", &usage.five_hour),
        ("7d", "7-day window (all models)", &usage.seven_day),
    ]
    .into_iter()
    .filter_map(|(label, title, w)| Some((label, title, usage_pct(w.as_ref()?))))
    .collect()
}

/// What a live control press does (`LiveButton['action']`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Start,
    Stop,
    Listen,
    Detach,
    Restart,
    Pause,
    Resume,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Button {
    pub label: &'static str,
    pub action: Action,
    pub disabled: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Controls {
    pub primary: Button,
    pub secondary: Option<Button>,
    pub pause: Option<Button>,
}

fn button(label: &'static str, action: Action, disabled: bool) -> Button {
    Button {
        label,
        action,
        disabled,
    }
}

/// `liveControls`: `live` is a live session, `joined` whether this client has
/// the audio, `agent_ended` whether the session's agent run is over.
pub fn controls(
    live: bool,
    pending: Option<Pending>,
    joined: bool,
    paused: bool,
    agent_ended: bool,
) -> Controls {
    let only = |primary| Controls {
        primary,
        secondary: None,
        pause: None,
    };
    match pending {
        Some(Pending::Start) => return only(button("Attaching…", Action::Stop, true)),
        Some(Pending::Stop) => return only(button("Ending…", Action::Start, true)),
        None => {}
    }
    if !live {
        return only(button("Attach", Action::Start, false));
    }
    let pause = joined.then(|| {
        if paused {
            button("Resume", Action::Resume, false)
        } else {
            button("Pause", Action::Pause, false)
        }
    });
    let primary = if agent_ended {
        button("Restart agent", Action::Restart, false)
    } else if joined {
        button("Detach", Action::Detach, false)
    } else {
        button("Attach", Action::Listen, false)
    };
    Controls {
        primary,
        secondary: None,
        pause,
    }
}

/// `endsInHead`: a real, pressable End or Detach moves into the orb cluster;
/// a disabled placeholder stays where it is.
pub fn ends_in_head(button: Option<&Button>) -> bool {
    button.is_some_and(|b| matches!(b.action, Action::Stop | Action::Detach) && !b.disabled)
}

// ---- state --------------------------------------------------------------

/// What the header shows that no screen owns.
#[derive(Default)]
pub struct State {
    /// The inbox's unread count, as the web's nav badge counts it.
    unread: usize,
    /// Every project's counts (the chips' queued and running).
    counts: Option<Vec<ProjectCounts>>,
    /// Every project's git status (the chips' branch and dirty dot).
    git: Option<Vec<ProjectGitStatus>>,
    /// `GET /api/cc/usage`'s read; `None` while loading or when it failed.
    usage: Option<CcUsage>,
    /// Naru's own version (`GET /api/version`), under the wordmark.
    version: Option<String>,
    /// The project switcher's menu is open.
    pub(crate) menu: bool,
    /// This instance's live voice guard switch, and when it was last read.
    voice_guard: bool,
    guard_asked: Option<Instant>,
    _poll: Option<Task<()>>,
    _git_poll: Option<Task<()>>,
}

impl Main {
    pub fn header_unread(&self) -> usize {
        self.header.unread
    }

    pub fn header_menu_open(&self) -> bool {
        self.header.menu
    }

    /// Replaces the plan-limit read (the tests': no real network).
    pub fn set_header_usage(&mut self, usage: Option<CcUsage>, cx: &mut Context<Self>) {
        self.header.usage = usage;
        cx.notify();
    }

    /// Replaces the git read (the tests': no serve).
    pub fn set_header_git(&mut self, git: Option<Vec<ProjectGitStatus>>, cx: &mut Context<Self>) {
        self.header.git = git;
        cx.notify();
    }

    /// Reads Naru's version (`GET /api/version`) once, for the wordmark.
    pub fn load_version(&mut self, serve: Serve, cx: &mut Context<Self>) {
        let read = cx
            .background_executor()
            .spawn(async move { serve.get("/api/version") });
        cx.spawn(async move |this, cx| {
            let version = read
                .await
                .ok()
                .and_then(|v| v.get("version")?.as_str().map(str::to_string));
            this.update(cx, |m, cx| {
                m.header.version = version;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Naru's version, the plan-limit read polled every minute and the git
    /// read every 10 seconds;
    /// `main.rs` calls it once (the headless tests do not: there is no
    /// serve). The read is serve's cached `GET /api/cc/usage` like the web's,
    /// never `usage::fetch()` here: a second caller on the same token is
    /// answered 429.
    pub fn attach_header(&mut self, serve: Serve, cx: &mut Context<Self>) {
        self.load_version(serve.clone(), cx);
        let git_serve = serve.clone();
        self.header._poll = Some(cx.spawn(async move |this, cx| {
            loop {
                let serve = serve.clone();
                let usage = cx
                    .background_executor()
                    .spawn(async move {
                        serde_json::from_value::<CcUsage>(serve.get("/api/cc/usage").ok()?).ok()
                    })
                    .await;
                let shown = this.update(cx, |m, cx| {
                    m.header.usage = usage;
                    cx.notify();
                });
                if shown.is_err() {
                    break;
                }
                cx.background_executor().timer(USAGE_POLL).await;
            }
        }));
        self.header._git_poll = Some(cx.spawn(async move |this, cx| {
            loop {
                let serve = git_serve.clone();
                let git = cx
                    .background_executor()
                    .spawn(async move {
                        serde_json::from_value::<Vec<ProjectGitStatus>>(
                            serve.get("/api/git-status").ok()?,
                        )
                        .ok()
                    })
                    .await;
                // A failed read keeps the last one, as the web's `useFetch`.
                let shown = this.update(cx, |m, cx| {
                    if git.is_some() && m.header.git != git {
                        m.header.git = git;
                        cx.notify();
                    }
                });
                if shown.is_err() {
                    break;
                }
                cx.background_executor().timer(GIT_POLL).await;
            }
        }));
    }

    /// Reads the inbox's unread count and the projects' counts on the data
    /// thread; called wherever the inbox reloads.
    pub(crate) fn load_header(&mut self, window: &Window, cx: &mut Context<Self>) {
        let read = self.data.call(|store| {
            let unread = unread_count(&store.list_inbox_items(None)?);
            Ok((unread, store.project_counts()?))
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok((unread, counts)) = read.await else {
                return;
            };
            this.update(cx, |this, cx| {
                this.header.unread = unread;
                this.header.counts = Some(counts);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Reads the voice guard switch (`GET /api/voice/guard`) while a session
    /// is live, at most every [`GUARD_POLL`].
    pub(crate) fn refresh_voice_guard(&mut self, cx: &mut Context<Self>) {
        let (Some(serve), Some(_)) = (self.live.serve.clone(), self.live.session_id()) else {
            return;
        };
        if self
            .header
            .guard_asked
            .is_some_and(|at| at.elapsed() < GUARD_POLL)
        {
            return;
        }
        self.header.guard_asked = Some(Instant::now());
        let read = cx
            .background_executor()
            .spawn(async move { serve.get("/api/voice/guard") });
        cx.spawn(async move |this, cx| {
            let on = read
                .await
                .ok()
                .and_then(|v| v.get("live")?.as_bool())
                .unwrap_or(false);
            this.update(cx, |m, cx| {
                if m.header.voice_guard != on {
                    m.header.voice_guard = on;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Escape closes the project switcher's menu.
    pub(crate) fn header_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.header.menu && event.keystroke.key == "escape" {
            self.close_menu(window, cx);
            cx.stop_propagation();
        }
    }

    fn close_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.header.menu = false;
        self.focus_nav(window, cx);
        cx.notify();
    }

    // ---- drawing --------------------------------------------------------

    /// The wordmark with Naru's version under it (`.brand-text`).
    pub(crate) fn brand_text(&self, word: Div, cx: &Context<Self>) -> Div {
        let p = theme::palette(cx);
        div()
            .flex()
            .flex_col()
            .child(word)
            .when_some(self.header.version.clone(), |d, version| {
                d.child(
                    tagged("shell-version".to_string(), format!("v{version}"))
                        .role(Role::Label)
                        .mt(px(3.2))
                        .font_family(tokens::FONT_SANS)
                        .font_weight(FontWeight::NORMAL)
                        .text_size(px(9.6))
                        .text_color(p.muted)
                        .child(format!("v{version}")),
                )
            })
    }

    /// The status chips of project `id` (`ProjectChips`): the dirty dot,
    /// the branch, queued and running. `owner` is the AX id of the row they
    /// sit in, so the chip's and a menu row's marks have their own ids.
    fn status_chips(&self, id: i64, owner: &str, cx: &Context<Self>) -> Option<Div> {
        let p = theme::palette(cx);
        let (queued, running) = queued_running(self.header.counts.as_deref(), id);
        let (branch, dirty) = git_marks(self.header.git.as_deref(), id);
        if queued == 0 && running == 0 && branch.is_none() && !dirty {
            return None;
        }
        let pill = |n: i64| {
            div()
                .min_w(px(24.))
                .px(px(7.2))
                .rounded(tokens::RADIUS_PILL)
                .flex()
                .justify_center()
                .text_size(px(12.8))
                .font_weight(FontWeight::BOLD)
                .line_height(px(22.4))
                .child(n.to_string())
        };
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(6.4))
                .flex_none()
                // `.pstat-dot`: a 0.6rem `--amber` disc.
                .when(dirty, |d| {
                    d.child(tip(
                        tagged(format!("{owner}-dirty"), "uncommitted or unpushed changes")
                            .role(Role::Label)
                            .flex_none()
                            .size(px(9.6))
                            .rounded_full()
                            .bg(p.amber),
                        "uncommitted or unpushed changes",
                    ))
                })
                // `.pstat-br`: the mono branch name in an `--amber` outline.
                .when_some(branch, |d, branch| {
                    let title = format!("branch {branch}");
                    d.child(tip(
                        tagged(format!("{owner}-branch"), title.clone())
                            .role(Role::Label)
                            .max_w(px(144.))
                            .truncate()
                            .px(px(5.6))
                            .border(px(1.5))
                            .border_color(p.amber)
                            .rounded(px(6.))
                            .text_color(p.amber)
                            .font_family(tokens::FONT_MONO)
                            .text_size(px(12.))
                            .font_weight(FontWeight::NORMAL)
                            .line_height(px(19.2))
                            .child(branch),
                        title,
                    ))
                })
                .when(queued > 0, |d| {
                    d.child(
                        pill(queued)
                            .border(px(1.5))
                            .border_color(p.cyan)
                            .text_color(p.cyan),
                    )
                })
                .when(running > 0, |d| {
                    d.child(pill(running).bg(p.green).text_color(p.on_accent))
                }),
        )
    }

    /// `.project-switcher`: the chip, and under it the open menu.
    pub(crate) fn render_project_switcher(&self, cx: &mut Context<Self>) -> Div {
        let p = theme::palette(cx).clone();
        let projects = self.project_list();
        let active = route::project_id(&self.screen());
        let current = active.and_then(|id| projects.iter().find(|p| p.id == id));
        let name = current.map_or("Projects", |c| c.name.as_str()).to_string();
        let open = self.header.menu;
        let chip = tagged("project-switcher".to_string(), name.clone())
            .min_h(px(35.2))
            .max_w(px(384.))
            .px(px(11.2))
            .flex()
            .items_center()
            .gap(px(9.6))
            .border(px(1.5))
            .border_color(p.cyan)
            .rounded(px(10.))
            .bg(p.cyan.opacity(if open { 0.2 } else { 0.12 }))
            .hover({
                let wash = p.cyan.opacity(0.2);
                move |s| s.bg(wash)
            })
            .text_color(p.text_h)
            .font_family(tokens::FONT_SANS)
            .text_size(px(16.))
            .font_weight(FontWeight::BOLD)
            .on_click(cx.listener(|this, _, window, cx| {
                if this.header.menu {
                    this.close_menu(window, cx);
                } else {
                    this.header.menu = true;
                    this.focus_nav(window, cx);
                    cx.notify();
                }
            }))
            .child(div().min_w(px(0.)).truncate().child(name))
            .when_some(
                current.and_then(|c| self.status_chips(c.id, "project-switcher", cx)),
                |d, chips| d.child(chips),
            )
            .child(
                div()
                    .flex_none()
                    .text_color(p.cyan)
                    .text_size(px(12.8))
                    .child("▾"),
            );
        div()
            .relative()
            .min_w(px(0.))
            .child(chip)
            .when(open, |d| d.child(deferred(self.render_menu(active, cx))))
    }

    fn render_menu(&self, active: Option<i64>, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = theme::palette(cx).clone();
        let visible: Vec<&Project> = self.project_list().iter().filter(|p| !p.archived).collect();
        let rows = recent_projects(&visible, &self.projects_pane.pref.recent, SHOWN_RECENT);
        let (hover, cyan) = (p.surface_hover, p.cyan);
        let mut glow = BoxShadow::new(px(0.), px(16.), Hsla::black().opacity(0.5));
        glow.blur_radius = px(36.);
        let row = |id: String, label: String, on: bool| {
            tagged(id, label)
                .w_full()
                .min_h(px(36.8))
                .px(px(9.6))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(9.6))
                .border_l(px(3.))
                .border_color(if on { cyan } else { Hsla::transparent_black() })
                .rounded(px(9.))
                .when(on, |d| d.bg(cyan.opacity(0.12)))
                .text_color(p.text)
                .font_family(tokens::FONT_SANS)
                .text_size(px(16.))
                .font_weight(FontWeight::SEMIBOLD)
                .hover(move |s| s.bg(hover).text_color(cyan))
        };
        let items = rows.into_iter().map(|project| {
            let id = project.id;
            row(
                format!("project-switcher-row-{id}"),
                project.name.clone(),
                active == Some(id),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.header.menu = false;
                this.open(route::project_route(id), window, cx);
            }))
            .child(div().min_w(px(0.)).truncate().child(project.name.clone()))
            .when_some(
                self.status_chips(id, &format!("project-switcher-row-{id}"), cx),
                |d, chips| d.child(chips),
            )
        });
        let search = row(
            "project-switcher-search".to_string(),
            "Search all…".to_string(),
            false,
        )
        .mt(px(3.2))
        .text_color(p.muted)
        .on_click(cx.listener(|this, _, window, cx| {
            this.header.menu = false;
            this.toggle_switcher(window, cx);
        }))
        .child("Search all…")
        .child(
            div()
                .px(px(6.4))
                .rounded(px(6.))
                .border_1()
                .border_color(p.border)
                .bg(p.surface)
                .text_color(p.text)
                .font_family(tokens::FONT_MONO)
                .text_size(tokens::TEXT_XS)
                .child("⌘K"),
        );
        tagged("project-switcher-menu".to_string(), "Recent projects")
            .role(Role::Group)
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .absolute()
            .top(px(40.))
            .left_0()
            .w(px(320.))
            .p(px(8.))
            .flex()
            .flex_col()
            .gap(px(2.))
            .bg(p.panel)
            .border(px(1.5))
            .border_color(p.cyan)
            .rounded(tokens::RADIUS_MD)
            .shadow(vec![glow])
            .child(
                div()
                    .px(px(8.))
                    .py(px(3.2))
                    .text_color(p.cyan)
                    .text_size(px(12.))
                    .font_weight(FontWeight::EXTRA_BOLD)
                    .child("RECENT"),
            )
            .when(visible.is_empty(), |d| {
                d.child(
                    div()
                        .px(px(8.))
                        .py(px(4.8))
                        .text_color(p.muted)
                        .child("No projects yet."),
                )
            })
            .children(items)
            .child(search)
    }

    /// Outside the open menu: a press closes it, and nothing underneath
    /// sees that press.
    pub(crate) fn render_menu_backdrop(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        self.header.menu.then(|| {
            div()
                .id("project-switcher-backdrop")
                .occlude()
                .absolute()
                .inset_0()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| this.close_menu(window, cx)),
                )
        })
    }

    /// `.header-inbox`: the Inbox link and its unread badge.
    pub(crate) fn render_header_inbox(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = theme::palette(cx).clone();
        let active = self.screen() == inbox::ROUTE;
        let unread = self.header.unread;
        let cyan = p.cyan;
        tagged("header-inbox".to_string(), "Inbox")
            .min_h(px(35.2))
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(6.4))
            .text_color(if active { p.cyan } else { p.text })
            .text_size(px(15.2))
            .font_weight(FontWeight::SEMIBOLD)
            .hover(move |s| s.text_color(cyan))
            .on_click(cx.listener(|this, _, window, cx| {
                this.open(inbox::ROUTE.to_string(), window, cx);
            }))
            .child("Inbox")
            .when(unread > 0, |d| {
                d.child(
                    tagged("header-inbox-badge".to_string(), unread.to_string())
                        .role(Role::Label)
                        .flex_none()
                        .min_w(px(15.7))
                        .px(px(3.9))
                        .rounded(px(7.8))
                        .flex()
                        .justify_center()
                        .bg(p.cyan)
                        .text_color(p.on_accent)
                        .text_size(px(11.2))
                        .font_weight(FontWeight::BOLD)
                        .child(unread.to_string()),
                )
            })
    }

    /// `HeaderUsage`: `5h N%` and `7d N%`, or nothing while loading, on an
    /// error, or for a window the plan does not meter.
    pub(crate) fn render_header_usage(&self, cx: &Context<Self>) -> Option<Div> {
        let p = theme::palette(cx).clone();
        let windows = usage_windows(self.header.usage.as_ref()?);
        if windows.is_empty() {
            return None;
        }
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(6.4))
                .flex_none()
                .children(windows.into_iter().map(|(label, _title, pct)| {
                    let (edge, colour) = match usage_severity(pct) {
                        Severity::Ok => (Hsla::transparent_black(), p.cyan),
                        Severity::Warn => (p.amber, p.amber),
                        Severity::Crit => (p.red, p.red),
                    };
                    tagged(
                        format!("header-usage-{label}"),
                        format!("{label} {pct:.0}%"),
                    )
                    .role(Role::Label)
                    .flex()
                    .items_baseline()
                    .gap(px(4.8))
                    .px(px(7.2))
                    .py(px(2.4))
                    .border_1()
                    .border_color(edge)
                    .rounded(tokens::RADIUS_SM)
                    .bg(p.panel_raised)
                    .text_size(px(11.5))
                    .text_color(p.muted)
                    .child(label)
                    .child(
                        div()
                            .text_size(px(13.1))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(colour)
                            .child(format!("{pct:.0}%")),
                    )
                })),
        )
    }

    /// Runs one live control's press.
    fn press_live(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        match action {
            Action::Start => self.start_live(window, cx),
            Action::Stop => self.end_live(window, cx),
            Action::Listen => self.join_live(cx),
            Action::Detach => self.leave_live(cx),
            Action::Restart => self.restart_live_agent(window, cx),
            Action::Pause | Action::Resume => self.toggle_pause(cx),
        }
    }

    /// The live controls: the mark, voice guard, context and icon buttons
    /// while a conversation is live (`OrbHeaderControls`), and the press that
    /// begins one or joins it (`LiveHub`'s primary and secondary).
    pub(crate) fn render_header_live(&self, cx: &mut Context<Self>) -> Div {
        let p = theme::palette(cx).clone();
        let live = &self.live;
        let session = live.session_id().is_some();
        let joined = live.attached();
        let c = controls(
            session,
            live.pending(),
            joined,
            live.paused(),
            live.agent_ended().is_some(),
        );
        let mic = match live.mic() {
            Mic::Mode(m) if live.has_link() => Some(m.clone()),
            _ => None,
        };
        let ambient = mic.as_deref() == Some("ambient");
        let end = [Some(&c.primary), c.secondary.as_ref()]
            .into_iter()
            .flatten()
            .find(|b| ends_in_head(Some(b)))
            .cloned();
        let ctx = context_label(live.context_tokens());
        let mut cluster = div().flex().items_center().gap(px(6.4)).flex_none();
        if session {
            cluster = cluster
                .child(self.mark(&p))
                .when(self.header.voice_guard, |d| {
                    d.child(
                        tagged("header-voice-guard".to_string(), "voice guard")
                            .role(Role::Label)
                            .px(px(6.))
                            .py(px(1.))
                            .border_1()
                            .border_color(p.text_h)
                            .rounded(tokens::RADIUS_SM)
                            .font_family(tokens::FONT_MONO)
                            .text_size(px(11.))
                            .text_color(p.text_h)
                            .child("voice guard"),
                    )
                })
                .when_some(ctx, |d, ctx| {
                    d.child(
                        tagged("header-live-ctx".to_string(), ctx.clone())
                            .role(Role::Label)
                            .flex()
                            .items_center()
                            .gap(px(7.))
                            .font_family(tokens::FONT_MONO)
                            .text_size(px(11.))
                            .text_color(p.muted)
                            .child(
                                div()
                                    .size(px(7.))
                                    .rounded_full()
                                    .bg(p.green)
                                    .shadow(vec![BoxShadow::new(px(0.), px(0.), p.green)]),
                            )
                            .child(ctx),
                    )
                })
                .child(
                    div()
                        .flex()
                        .gap(px(4.8))
                        .when_some(mic.clone(), |d, mode| {
                            let off = mode != "live";
                            let label = if off {
                                "Listen through this app"
                            } else {
                                "Stop listening"
                            };
                            d.child(
                                self.orb_button(
                                    "header-mic",
                                    label,
                                    off,
                                    false,
                                    if off { Glyph::MicSlashed } else { Glyph::Mic }.icon(16.),
                                    cx,
                                )
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.toggle_mic();
                                        cx.notify();
                                    },
                                )),
                            )
                        })
                        .when(joined && mic.is_some(), |d| {
                            let label = if ambient { "Live" } else { "Ambient" };
                            d.child(
                                self.orb_button(
                                    "header-ambient",
                                    label,
                                    false,
                                    false,
                                    if ambient {
                                        Glyph::LiveWave
                                    } else {
                                        Glyph::Ambient
                                    }
                                    .icon(16.),
                                    cx,
                                )
                                .on_click(cx.listener(|this, _, _, cx| this.toggle_ambient(cx))),
                            )
                        })
                        .when_some(c.pause.clone().filter(|_| !ambient), |d, pause| {
                            d.child(
                                self.orb_button(
                                    "header-pause",
                                    pause.label,
                                    live.paused(),
                                    pause.disabled,
                                    if live.paused() {
                                        Glyph::HeaderResume
                                    } else {
                                        Glyph::HeaderPause
                                    }
                                    .icon(16.),
                                    cx,
                                )
                                .on_click(cx.listener(|this, _, _, cx| this.toggle_pause(cx))),
                            )
                        })
                        .when(c.pause.is_some(), |d| {
                            let muted = live.speech_muted();
                            let label = if muted {
                                "Unmute spoken replies"
                            } else {
                                "Mute spoken replies"
                            };
                            d.child(
                                self.orb_button(
                                    "header-speech",
                                    label,
                                    muted,
                                    false,
                                    if muted {
                                        Glyph::SpeakerMuted
                                    } else {
                                        Glyph::Speaker
                                    }
                                    .icon(16.),
                                    cx,
                                )
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.toggle_speech_mute(cx)),
                                ),
                            )
                        })
                        .when_some(end.clone(), |d, end| {
                            let detach = end.action == Action::Detach;
                            let label = if detach {
                                "Detach from the conversation"
                            } else {
                                "End the conversation"
                            };
                            let action = end.action;
                            d.child(
                                self.orb_button(
                                    "header-end",
                                    label,
                                    true,
                                    end.disabled,
                                    if detach { Glyph::Detach } else { Glyph::End }.icon(16.),
                                    cx,
                                )
                                .on_click(cx.listener(
                                    move |this, _, window, cx| this.press_live(action, window, cx),
                                )),
                            )
                        }),
                )
                .child(div().w(px(1.)).h(px(18.)).bg(p.white.opacity(0.14)));
        }
        for (id, b, on) in [
            ("header-live-primary", Some(&c.primary), c.primary.action),
            (
                "header-live-secondary",
                c.secondary.as_ref(),
                c.secondary.as_ref().map_or(Action::Start, |b| b.action),
            ),
        ] {
            let Some(b) = b.filter(|b| !ends_in_head(Some(b))) else {
                continue;
            };
            let (enabled, action) = (!b.disabled, on);
            let el = theme::button(
                tagged(id.to_string(), b.label),
                action == Action::Stop,
                enabled,
                cx,
            )
            .child(b.label);
            cluster = cluster.child(if enabled {
                el.on_click(
                    cx.listener(move |this, _, window, cx| this.press_live(action, window, cx)),
                )
            } else {
                el
            });
        }
        cluster
    }

    /// `.header-orb-btn`: a 26px button holding a 16px glyph, red when off.
    fn orb_button(
        &self,
        id: &str,
        label: &str,
        off: bool,
        disabled: bool,
        glyph: impl IntoElement,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let p = theme::palette(cx);
        let hover = p.button_hover;
        // `HeaderButton`: named, no word, its label as the title.
        tip(tagged(id.to_string(), label.to_string()), label.to_string())
            .size(px(26.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(8.))
            .bg(p.button)
            .text_color(if off { p.red } else { p.cyan })
            .hover(move |s| s.bg(hover))
            .when(disabled, |d| d.opacity(0.4))
            .child(glyph)
    }

    /// The Naru mark in the header (`.header-orb-mark`): the static seven
    /// bars of the brand, not the animated `NaruMark`.
    fn mark(&self, _p: &theme::Palette) -> Stateful<Div> {
        let bars = [
            (8., 0x8a2bff),
            (22., 0xff2bd6),
            (36., 0x2b8aff),
            (48., 0x29e6ff),
            (36., 0x2b8aff),
            (22., 0xff2bd6),
            (8., 0x8a2bff),
        ];
        tagged("header-live-mark".to_string(), "Naru")
            .role(Role::Label)
            .size(px(26.))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(0.8))
            .children(bars.map(|(len, colour)| {
                div()
                    .w(px(2.4))
                    .h(px(len * 26. / 64.))
                    .rounded(px(1.2))
                    .bg(Hsla::from(gpui::rgb(colour)))
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(id: i64) -> Project {
        serde_json::from_value(serde_json::json!({
            "id": id, "name": format!("p{id}"), "description": null, "root_commit": null,
            "local_path": null, "archived": false, "sort_order": id as f64, "parent_id": null,
            "shared_notebook": false, "previous_paths": [], "run_profile": null,
        }))
        .unwrap_or_else(|e| panic!("project fixture: {e}"))
    }

    #[test]
    fn the_switcher_lists_remembered_projects_that_exist_else_the_first() {
        let all: Vec<Project> = (1..=8).map(project).collect();
        let refs: Vec<&Project> = all.iter().collect();
        let ids = |rows: Vec<&Project>| rows.iter().map(|p| p.id).collect::<Vec<_>>();
        assert_eq!(ids(recent_projects(&refs, &[5, 99, 2, 5], 5)), vec![5, 2]);
        assert_eq!(ids(recent_projects(&refs, &[], 5)), vec![1, 2, 3, 4, 5]);
        assert_eq!(ids(recent_projects(&refs, &[99], 3)), vec![1, 2, 3]);
        assert_eq!(
            ids(recent_projects(&refs, &[8, 7, 6, 5, 4, 3, 2], 5)),
            vec![8, 7, 6, 5, 4]
        );
    }

    #[test]
    fn the_context_readout_is_compact() {
        assert_eq!(context_label(Some(950)).as_deref(), Some("950 ctx"));
        assert_eq!(context_label(Some(38_500)).as_deref(), Some("38.5k ctx"));
        assert_eq!(context_label(Some(78_200)).as_deref(), Some("78.2k ctx"));
        assert_eq!(context_label(Some(12_000)).as_deref(), Some("12k ctx"));
        assert_eq!(context_label(Some(1_200_000)).as_deref(), Some("1.2M ctx"));
        assert_eq!(context_label(Some(999_950)).as_deref(), Some("1M ctx"));
        assert_eq!(context_label(Some(-1)), None);
        assert_eq!(context_label(None), None);
    }

    fn b(label: &'static str, action: Action, disabled: bool) -> Button {
        button(label, action, disabled)
    }

    #[test]
    fn the_live_controls_follow_the_session_and_this_clients_part_in_it() {
        let c = controls(false, None, false, false, false);
        assert_eq!(c.primary, b("Attach", Action::Start, false));
        assert_eq!((c.secondary, c.pause), (None, None));
        let c = controls(false, Some(Pending::Start), false, false, false);
        assert_eq!(c.primary, b("Attaching…", Action::Stop, true));
        let c = controls(true, Some(Pending::Stop), true, false, false);
        assert_eq!(c.primary, b("Ending…", Action::Start, true));
        assert_eq!(c.pause, None);
        // Live, not joined: Listen; nothing to pause.
        let c = controls(true, None, false, false, false);
        assert_eq!(c.primary, b("Attach", Action::Listen, false));
        assert_eq!(c.pause, None);
        // Joined: Detach leads, Pause beside it, Resume while paused.
        let c = controls(true, None, true, false, false);
        assert_eq!(c.primary, b("Detach", Action::Detach, false));
        assert_eq!(c.pause, Some(b("Pause", Action::Pause, false)));
        let c = controls(true, None, true, true, false);
        assert_eq!(c.pause, Some(b("Resume", Action::Resume, false)));
        // The agent's run is over: Restart leads in either case.
        let c = controls(true, None, false, false, true);
        assert_eq!(c.primary, b("Restart agent", Action::Restart, false));
        let c = controls(true, None, true, false, true);
        assert_eq!(c.primary.action, Action::Restart);
        assert!(c.pause.is_some());
    }

    #[test]
    fn only_a_pressable_end_or_detach_moves_into_the_cluster() {
        assert!(ends_in_head(Some(&b("Detach", Action::Detach, false))));
        assert!(ends_in_head(Some(&b("x", Action::Stop, false))));
        assert!(!ends_in_head(Some(&b("Attaching…", Action::Stop, true))));
        assert!(!ends_in_head(Some(&b("Attach", Action::Listen, false))));
        assert!(!ends_in_head(None));
    }

    #[test]
    fn counts_give_queued_and_running() {
        let counts = vec![ProjectCounts {
            project_id: 4,
            backlog: 1,
            todo: 2,
            in_progress: 3,
            done: 4,
            bounced: 0,
            questions: 0,
        }];
        assert_eq!(queued_running(Some(&counts), 4), (2, 3));
        assert_eq!(queued_running(Some(&counts), 5), (0, 0));
        assert_eq!(queued_running(None, 4), (0, 0));
    }

    #[test]
    fn git_gives_branch_and_dirty_as_build_statuses() {
        let g = |project_id, branch: &str, dirty, ahead| ProjectGitStatus {
            project_id,
            git: naru::core::GitStatus {
                branch: branch.to_string(),
                dirty,
                ahead,
                behind: 3,
            },
        };
        let git = vec![
            g(1, "main", 0, 0),
            g(2, "master", 2, 0),
            g(3, "feature", 0, 1),
            g(4, "dev", 0, 0),
        ];
        assert_eq!(git_marks(Some(&git), 1), (None, false));
        assert_eq!(git_marks(Some(&git), 2), (None, true));
        assert_eq!(
            git_marks(Some(&git), 3),
            (Some("feature".to_string()), true)
        );
        assert_eq!(git_marks(Some(&git), 4), (Some("dev".to_string()), false));
        assert_eq!(git_marks(Some(&git), 9), (None, false));
        assert_eq!(git_marks(None, 1), (None, false));
    }

    #[test]
    fn the_usage_chips_are_the_metered_windows_clamped() {
        let usage = |five: Option<f64>, seven: Option<f64>| {
            let w = |u: Option<f64>| {
                u.map(|u| serde_json::json!({"utilization": u, "resets_at": null}))
            };
            serde_json::from_value::<CcUsage>(serde_json::json!({
                "five_hour": w(five), "seven_day": w(seven), "seven_day_opus": null,
                "seven_day_sonnet": null, "extra_usage": null, "plan_tier": null,
                "fetched_at_unix": 0,
            }))
            .unwrap()
        };
        assert_eq!(
            usage_windows(&usage(Some(42.4), Some(130.0)))
                .iter()
                .map(|(l, _, p)| (*l, *p))
                .collect::<Vec<_>>(),
            vec![("5h", 42.4), ("7d", 100.0)]
        );
        assert_eq!(usage_windows(&usage(None, Some(5.0))).len(), 1);
        assert!(usage_windows(&usage(None, None)).is_empty());
    }
}
