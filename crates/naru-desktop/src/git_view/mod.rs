//! The project's Git tab (`projects/<id>/git`, task 2928): the repo picker
//! when the project's folder holds several repos, the branch and ahead /
//! behind line, and the working tree's changed files grouped Conflicts /
//! Staged / Changes / Untracked, each with stage / unstage / discard, per file
//! and for a whole section; discard asks first in the web's confirm dialog.
//! Picking a row shows its diff beside the list ([`diff`], task 2929).
//! See `docs/desktop.md`, "Git (phase 9)". Pure rules are in [`status`].
//!
//! The reads and writes are the core functions behind the web's routes, run
//! on the background executor: `core::git::discover_repos` under the
//! project's `local_path`, `core::git::view_of` on the picked repo, and for a
//! write the route's own steps on a fresh status (`pick_entry` /
//! `eligible_for_all`, `check_write`, `apply_write`). The tab reads again
//! when it opens, when the window comes to the front, on every db change from
//! another process and after every write.

pub mod diff;
pub mod status;

use crate::panels::tagged;
use crate::{Main, route};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Context, FocusHandle, InteractiveElement, IntoElement, KeyDownEvent,
    MouseButton, ParentElement, Role, ScrollHandle, StatefulInteractiveElement, Styled, WeakEntity,
    Window, div, px,
};
use gpui_component::ActiveTheme;
use naru::core::files::safe_path;
use naru::core::git::{
    WriteOp, apply_write, check_write, discover_repos, eligible_for_all, pick_entry, view_of,
};
use naru::core::{GitFile, GitRepo, GitRepoView, Project};
use status::{DiscardPlan, Section, Target};
use std::collections::HashMap;
use std::path::Path;

/// The route suffix of this tab.
pub const TAB: &str = "git";

/// Where each project's picked repo lives in `Layout::panels`
/// (`{"<project id>": "<repo path>"}`), so a relaunch keeps it like the
/// web's `?repo=`.
const REPO_KEY: &str = "git-repos";

/// Where the project's folder stands.
#[derive(Clone, Debug, PartialEq)]
enum Root {
    Loading,
    /// Reading the project failed.
    Failed(String),
    /// The project has no `local_path`.
    NoPath,
    Live(String),
}

/// The picked repo's working tree.
#[derive(Clone, Debug)]
enum Repo {
    /// Not a git repo (or the folder is gone): the directory read.
    NotARepo(String),
    Live {
        dir: String,
        view: GitRepoView,
    },
}

/// A discard waiting on the person's answer.
struct Pending {
    plan: DiscardPlan,
    /// The verb its failure is reported with (`discard` or `delete`).
    verb: &'static str,
}

/// What one project's Git tab holds.
struct ProjectGit {
    root: Root,
    repos: Vec<GitRepo>,
    /// The repo read (a `discover_repos` path), `None` before the first read
    /// or when there are none.
    repo: Option<String>,
    /// `None` until read.
    state: Option<Repo>,
    /// A write is running: every write control is off.
    busy: bool,
    /// The last write's failure: what was attempted, then git's message.
    alert: Option<(String, String)>,
    pending: Option<Pending>,
    /// Bumped by every read; an answer for an earlier one is dropped.
    refresh: u64,
    scroll: ScrollHandle,
    /// The picked file and its diff.
    diff: diff::DiffSlot,
}

impl ProjectGit {
    fn new() -> Self {
        ProjectGit {
            root: Root::Loading,
            repos: Vec::new(),
            repo: None,
            state: None,
            busy: false,
            alert: None,
            pending: None,
            refresh: 0,
            scroll: ScrollHandle::new(),
            diff: diff::DiffSlot::default(),
        }
    }

    fn view(&self) -> Option<(&str, &GitRepoView)> {
        match &self.state {
            Some(Repo::Live { dir, view }) => Some((dir, view)),
            _ => None,
        }
    }
}

/// What `Main` holds for the Git tab.
#[derive(Default)]
pub struct GitView {
    /// The project the tab was last pointed at.
    pub project: Option<i64>,
    projects: HashMap<i64, ProjectGit>,
    /// The confirm dialog's (Escape answers no).
    focus: Option<FocusHandle>,
}

impl GitView {
    /// `project`'s working tree, once read.
    pub fn view(&self, project: i64) -> Option<&GitRepoView> {
        Some(self.projects.get(&project)?.view()?.1)
    }

    /// The directory `project`'s tab reads.
    pub fn dir(&self, project: i64) -> Option<&str> {
        Some(self.projects.get(&project)?.view()?.0)
    }

    /// The repos found under `project`'s folder.
    pub fn repos(&self, project: i64) -> &[GitRepo] {
        self.projects
            .get(&project)
            .map(|p| p.repos.as_slice())
            .unwrap_or(&[])
    }

    /// The repo `project`'s tab reads.
    pub fn repo(&self, project: i64) -> Option<&str> {
        self.projects.get(&project)?.repo.as_deref()
    }

    /// The discard dialog open on `project`'s tab.
    pub fn pending(&self, project: i64) -> Option<&DiscardPlan> {
        Some(&self.projects.get(&project)?.pending.as_ref()?.plan)
    }

    /// The failure shown on `project`'s tab.
    pub fn alert(&self, project: i64) -> Option<&(String, String)> {
        self.projects.get(&project)?.alert.as_ref()
    }

    /// Whether a write is running on `project`'s tab.
    pub fn busy(&self, project: i64) -> bool {
        self.projects.get(&project).is_some_and(|p| p.busy)
    }
}

/// What a read found.
struct Fetched {
    root: Root,
    repos: Vec<GitRepo>,
    repo: Option<String>,
    state: Option<Repo>,
}

/// The directory of repo `rel` under `root`: the folder itself for `.`;
/// else only a path `discover_repos` listed that `safe_path` keeps inside
/// the folder (the web's `resolve_repo_dir`).
fn repo_dir(root: &str, repos: &[GitRepo], rel: Option<&str>) -> Option<String> {
    match rel {
        None | Some(status::ROOT_REPO) => Some(root.to_string()),
        Some(r) => {
            let listed = repos.iter().any(|x| x.path == r);
            (listed && safe_path(root, r).is_some())
                .then(|| Path::new(root).join(r).to_string_lossy().into_owned())
        }
    }
}

/// Reads the folder's repos and the picked one's working tree.
fn fetch(project: Result<Project, String>, picked: Option<String>) -> Fetched {
    let none = |root| Fetched {
        root,
        repos: Vec::new(),
        repo: None,
        state: None,
    };
    let project = match project {
        Ok(p) => p,
        Err(e) => return none(Root::Failed(e)),
    };
    let Some(path) = project.local_path else {
        return none(Root::NoPath);
    };
    if !Path::new(&path).is_dir() {
        return Fetched {
            state: Some(Repo::NotARepo(path.clone())),
            ..none(Root::Live(path))
        };
    }
    let repos = discover_repos(&path);
    let repo = status::effective_repo(&repos, picked.as_deref());
    let state = match repo_dir(&path, &repos, repo.as_deref()) {
        Some(dir) => match view_of(&dir) {
            Some(view) => Repo::Live { dir, view },
            None => Repo::NotARepo(dir),
        },
        None => Repo::NotARepo(path.clone()),
    };
    Fetched {
        root: Root::Live(path),
        repos,
        repo,
        state: Some(state),
    }
}

/// Why a write did not run or failed.
enum WriteErr {
    /// A path left the list since it was shown.
    Gone,
    Failed(String),
}

/// The web route's steps (`git_write` in `api.rs`) on a fresh status: pick
/// each path's entry (or every eligible file for `All`), check the per-file
/// rules, then the one git call. Never discard-all.
fn write(dir: &str, op: WriteOp, target: &Target) -> Result<(), WriteErr> {
    let fresh = view_of(dir).ok_or_else(|| WriteErr::Failed(format!("not a git repo: {dir}")))?;
    let files: Vec<GitFile> = match target {
        Target::All => {
            if op == WriteOp::Discard {
                return Err(WriteErr::Failed("there is no discard-all".into()));
            }
            if op == WriteOp::Unstage
                && let Some(o) = fresh.operation.as_deref()
            {
                return Err(WriteErr::Failed(format!(
                    "A {o} is in progress in this worktree; unstage files one at a time, or finish or abort it in the terminal."
                )));
            }
            eligible_for_all(op, &fresh.files)
        }
        Target::Paths(paths) => {
            let mut picked: Vec<GitFile> = Vec::new();
            for p in paths {
                let f = pick_entry(op, &fresh.files, p).ok_or(WriteErr::Gone)?;
                if !picked.iter().any(|q| q.path == f.path) {
                    picked.push(f.clone());
                }
            }
            check_write(op, &picked).map_err(WriteErr::Failed)?;
            picked
        }
    };
    apply_write(dir, op, &files).map_err(WriteErr::Failed)
}

impl Main {
    /// The project whose Git tab is open, if one is.
    pub(crate) fn git_project(&self) -> Option<i64> {
        let screen = self.screen();
        (route::project_tab(&screen) == Some(TAB))
            .then(|| route::project_id(&screen))
            .flatten()
    }

    /// The Git tab's state.
    pub fn git(&self) -> &GitView {
        &self.git
    }

    /// The repo picked for `project`, from the layout.
    fn picked_repo(&self, project: i64) -> Option<String> {
        self.layout
            .panels
            .get(REPO_KEY)?
            .get(project.to_string())?
            .as_str()
            .map(String::from)
    }

    /// Points the tab at the open project and reads it again: the project's
    /// `local_path`, then its repos and the picked repo's status off the UI
    /// thread. Nothing off the tab.
    pub(crate) fn load_git(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(project) = self.git_project() else {
            return;
        };
        self.git.project = Some(project);
        if self.git.focus.is_none() {
            self.git.focus = Some(cx.focus_handle());
        }
        let picked = self.picked_repo(project);
        let p = self
            .git
            .projects
            .entry(project)
            .or_insert_with(ProjectGit::new);
        p.refresh += 1;
        let generation = p.refresh;
        let read = self.data.call(move |store| store.get_project(project));
        let executor = cx.background_executor().clone();
        cx.spawn_in(window, async move |this, cx| {
            let read = read.await.map_err(|e| e.to_string());
            let found = executor.spawn(async move { fetch(read, picked) }).await;
            this.update(cx, |this, cx| {
                let Some(p) = this.git.projects.get_mut(&project) else {
                    return;
                };
                if p.refresh != generation {
                    return;
                }
                // Another repo or folder: a dialog for the old one goes.
                let old = p.view().map(|(d, _)| d.to_string());
                let new = match &found.state {
                    Some(Repo::Live { dir, .. }) => Some(dir.clone()),
                    _ => None,
                };
                if old != new {
                    p.pending = None;
                }
                p.root = found.root;
                p.repos = found.repos;
                p.repo = found.repo;
                p.state = found.state;
                this.reconcile_selection(project, cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// The window came to the front: what git says may have moved.
    pub(crate) fn git_window_active(&mut self, window: &Window, cx: &mut Context<Self>) {
        if window.is_window_active() {
            self.load_git(window, cx);
        }
    }

    /// Picks repo `path` of `project` (kept in the layout) and reads it.
    fn pick_repo(&mut self, project: i64, path: String, window: &Window, cx: &mut Context<Self>) {
        let map = self
            .layout
            .panels
            .entry(REPO_KEY.to_string())
            .or_insert_with(|| serde_json::json!({}));
        if !map.is_object() {
            *map = serde_json::json!({});
        }
        map[project.to_string()] = serde_json::Value::String(path);
        if let Some(p) = self.git.projects.get_mut(&project) {
            p.alert = None;
        }
        self.save();
        self.load_git(window, cx);
    }

    /// Stage or unstage `target`, or ask before discarding it.
    fn git_write(
        &mut self,
        project: i64,
        op: WriteOp,
        target: Target,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = self.git.projects.get_mut(&project) else {
            return;
        };
        if p.busy || p.pending.is_some() {
            return;
        }
        if op != WriteOp::Discard {
            let verb = if op == WriteOp::Stage {
                "stage"
            } else {
                "unstage"
            };
            self.run_git_write(project, op, target, verb, window, cx);
            return;
        }
        let Target::Paths(paths) = target else {
            return;
        };
        let Some((dir, view)) = p.view() else {
            return;
        };
        let sections = status::split_sections(&view.files);
        let of = |s: Section| {
            sections
                .iter()
                .find(|(k, _)| *k == s)
                .map(|(_, e)| e.as_slice())
                .unwrap_or(&[])
        };
        let staged: Vec<String> = of(Section::Staged)
            .iter()
            .map(|e| e.file.path.clone())
            .collect();
        // The rows asked for, as Changes or Untracked show them.
        let items: Vec<status::DiscardItem> = paths
            .iter()
            .filter_map(|path| {
                of(Section::Changes)
                    .iter()
                    .chain(of(Section::Untracked))
                    .find(|e| &e.file.path == path)
                    .map(|e| status::discard_item(e, &staged))
            })
            .collect();
        if items.is_empty() {
            return;
        }
        let verb = if items.iter().all(|i| i.untracked) {
            "delete"
        } else {
            "discard"
        };
        let plan = status::discard_plan(&items, dir, &view.status.branch);
        p.pending = Some(Pending { plan, verb });
        p.alert = None;
        if let Some(f) = &self.git.focus {
            window.focus(f, cx);
        }
        cx.notify();
    }

    /// The dialog's answer: a yes discards exactly the paths it listed.
    fn answer_discard(
        &mut self,
        project: i64,
        ok: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(pending) = self
            .git
            .projects
            .get_mut(&project)
            .and_then(|p| p.pending.take())
        else {
            return;
        };
        if ok {
            let target = Target::Paths(pending.plan.paths);
            self.run_git_write(project, WriteOp::Discard, target, pending.verb, window, cx);
        }
        cx.notify();
    }

    /// Runs one write off the UI thread, then reads the tab again whatever
    /// happened (never retried).
    fn run_git_write(
        &mut self,
        project: i64,
        op: WriteOp,
        target: Target,
        verb: &'static str,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = self.git.projects.get_mut(&project) else {
            return;
        };
        let Some((dir, _)) = p.view() else {
            return;
        };
        let dir = dir.to_string();
        p.busy = true;
        p.alert = None;
        let job = cx.background_executor().spawn({
            let (dir, target) = (dir.clone(), target.clone());
            async move { write(&dir, op, &target) }
        });
        cx.spawn_in(window, async move |this, cx| {
            let done = job.await;
            this.update_in(cx, |this, window, cx| {
                if let Some(p) = this.git.projects.get_mut(&project) {
                    p.busy = false;
                    let prefix = status::failure_prefix(verb, &target, &dir);
                    p.alert = match done {
                        Ok(()) => None,
                        Err(WriteErr::Gone) => Some((prefix, status::GONE_MESSAGE.into())),
                        Err(WriteErr::Failed(m)) => Some((prefix, m)),
                    };
                }
                this.load_git(window, cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn dismiss_git_alert(&mut self, project: i64, cx: &mut Context<Self>) {
        if let Some(p) = self.git.projects.get_mut(&project) {
            p.alert = None;
            cx.notify();
        }
    }
}

/// A button's click.
type Handler = Box<dyn Fn(&mut Window, &mut App)>;

/// A small text button; `None` for the handler draws it off.
fn button(
    id: String,
    label: String,
    text: &str,
    danger: bool,
    on: Option<Handler>,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let off = on.is_none();
    let label = if off {
        format!("{label} (unavailable)")
    } else {
        label
    };
    crate::theme::button(tagged(id, label), false, !off, cx)
        .flex_none()
        .when(danger && !off, |d| d.text_color(theme.danger))
        .when_some(on, |d, on| {
            d.cursor_pointer().on_click(move |_, window, cx| {
                // A button inside a row is not the row's click.
                cx.stop_propagation();
                on(window, cx)
            })
        })
        .child(text.to_string())
        .into_any_element()
}

/// The Git screen when its route is open.
pub fn render(main: &WeakEntity<Main>, state: &Main, cx: &App) -> Option<AnyElement> {
    let project = state.git_project()?;
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    let screen = || {
        tagged("git-screen".to_string(), "Git")
            .role(Role::Group)
            .flex_1()
            .min_h(px(0.))
            .min_w(px(0.))
            .flex()
            .flex_col()
            .gap_2()
            .relative()
    };
    let words = |id: &str, text: String| {
        screen().child(
            tagged(id.to_string(), text.clone())
                .role(Role::Label)
                .text_color(muted)
                .child(text),
        )
    };
    let Some(p) = state.git.projects.get(&project) else {
        return Some(words("git-loading", "Loading…".into()).into_any_element());
    };
    match (&p.root, &p.state) {
        (Root::Loading, _) | (Root::Live(_), None) => {
            return Some(words("git-loading", "Loading…".into()).into_any_element());
        }
        (Root::Failed(e), _) => {
            return Some(
                words("git-empty", format!("Could not load the project: {e}")).into_any_element(),
            );
        }
        (Root::NoPath, _) => {
            // The web's wording, `mesa` commands included.
            return Some(
                words(
                    "git-empty",
                    format!(
                        "This project has no linked folder, so Naru cannot see its git status. Run `mesa project resolve` inside the repo, or `mesa project update {project} --path <dir>`, to link one."
                    ),
                )
                .into_any_element(),
            );
        }
        (Root::Live(_), Some(Repo::NotARepo(dir))) => {
            let picker = repo_picker(main, project, p, cx);
            return Some(
                screen()
                    .children(picker)
                    .child(
                        tagged(
                            "git-empty".to_string(),
                            format!(
                                "{dir} is not a git repository (or the folder no longer exists)."
                            ),
                        )
                        .role(Role::Label)
                        .text_color(muted)
                        .child(format!(
                            "{dir} is not a git repository (or the folder no longer exists)."
                        )),
                    )
                    .into_any_element(),
            );
        }
        (Root::Live(_), Some(Repo::Live { .. })) => {}
    }
    let (dir, view) = p.view().expect("matched above");
    let st = &view.status;

    // Where the controls act: branch, ahead / behind, the directory.
    let mut head = st.branch.clone();
    if st.ahead > 0 {
        head.push_str(&format!(" ↑{}", st.ahead));
    }
    if st.behind > 0 {
        head.push_str(&format!(" ↓{}", st.behind));
    }
    let header = tagged("git-header".to_string(), format!("{head} {dir}"))
        .role(Role::Label)
        .flex()
        .gap_2()
        .items_center()
        .child(
            tagged("git-branch".to_string(), head.clone())
                .role(Role::Label)
                .font_weight(gpui::FontWeight::BOLD)
                .child(head),
        )
        .child(div().text_color(muted).truncate().child(dir.to_string()));

    let banner = view.operation.as_deref().map(|op| {
        let word = match op {
            "merge" => "Merge",
            "rebase" => "Rebase",
            "cherry-pick" => "Cherry-pick",
            "revert" => "Revert",
            "bisect" => "Bisect",
            other => other,
        };
        let text =
            format!("{word} in progress in this worktree. Finish or abort it in the terminal.");
        tagged("git-banner".to_string(), text.clone())
            .role(Role::Label)
            .text_color(theme.warning)
            .child(text)
    });

    let alert = p.alert.as_ref().map(|(prefix, message)| {
        let close = main.clone();
        tagged("git-alert".to_string(), format!("{prefix} {message}"))
            .role(Role::Label)
            .flex()
            .gap_2()
            .items_start()
            .text_color(theme.danger)
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .flex()
                    .flex_col()
                    .child(prefix.clone())
                    .child(
                        div()
                            .font_family(theme.mono_font_family.clone())
                            .child(message.clone()),
                    ),
            )
            .child(button(
                "git-alert-close".into(),
                "Dismiss".into(),
                "×",
                false,
                Some(Box::new(move |_, cx| {
                    close
                        .update(cx, |m, cx| m.dismiss_git_alert(project, cx))
                        .ok();
                })),
                cx,
            ))
    });

    let sections = status::split_sections(&view.files);
    let has_conflicts = sections
        .iter()
        .any(|(k, e)| *k == Section::Conflicts && !e.is_empty());
    let off = p.busy || p.pending.is_some();
    // The handler of one write, or `None` while the controls are off.
    let act = |op: WriteOp, target: Target| -> Option<Handler> {
        if off {
            return None;
        }
        let main = main.clone();
        Some(Box::new(move |window, cx| {
            let target = target.clone();
            main.update(cx, |m, cx| m.git_write(project, op, target, window, cx))
                .ok();
        }))
    };
    let mut body = div()
        .id("git-files")
        .track_scroll(&p.scroll)
        .flex_1()
        .min_h(px(0.))
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap_2();
    if view.files.is_empty() {
        body = body.child(
            tagged(
                "git-clean".to_string(),
                "Working tree clean — no changed files.",
            )
            .role(Role::Label)
            .text_color(muted)
            .child("Working tree clean — no changed files."),
        );
    }
    for (section, entries) in &sections {
        if entries.is_empty() {
            continue;
        }
        let key = section.key();
        let paths: Vec<String> = entries.iter().map(|e| e.file.path.clone()).collect();
        let bulk = status::bulk_action(*section, &paths, has_conflicts).map(|(label, target)| {
            let op = if *section == Section::Staged {
                WriteOp::Unstage
            } else {
                WriteOp::Stage
            };
            // Bulk unstage mid-merge would drop cleanly merged files.
            let mid = *section == Section::Staged && view.operation.is_some();
            let on = if mid { None } else { act(op, target) };
            button(
                format!("git-bulk-{key}"),
                label.clone(),
                &label,
                false,
                on,
                cx,
            )
        });
        let title = format!("{} ({})", section.title(), entries.len());
        let mut group = div().flex().flex_col().gap_1().child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    tagged(format!("git-section-{key}"), title.clone())
                        .role(Role::Heading)
                        .font_weight(gpui::FontWeight::BOLD)
                        .child(title),
                )
                .children(bulk),
        );
        if *section == Section::Conflicts {
            group = group.child(
                div()
                    .text_color(muted)
                    .child("Resolve in the terminal, then stage."),
            );
        }
        for e in entries {
            let picked = p
                .diff
                .sel
                .as_ref()
                .is_some_and(|s| s.section == e.section && s.path == e.file.path);
            let select = diff::on_select(main, project, e.section, &e.file.path);
            group = group.child(file_row(e, picked, select, &act, cx));
        }
        body = body.child(group);
    }

    let dialog = p
        .pending
        .as_ref()
        .map(|pending| confirm_dialog(main, project, &pending.plan, state.git.focus.as_ref(), cx));
    let picker = repo_picker(main, project, p, cx);
    // The list beside the diff of the picked row (the web's git-diff-pane).
    let pane = (!view.files.is_empty()).then(|| diff::render_pane(main, p, state.diff_mode(), cx));
    let body = body.when(pane.is_some(), |b| b.flex_none().w(px(420.)));
    Some(
        screen()
            .p_2()
            .children(picker)
            .child(header)
            .children(banner)
            .children(alert)
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.))
                    .flex()
                    .gap_2()
                    .child(body)
                    .children(pane),
            )
            .children(dialog)
            .into_any_element(),
    )
}

/// One changed file in one section: badge, name, status word and its
/// buttons. Its label is the path and the word, which loki reads.
fn file_row(
    e: &status::Entry,
    picked: bool,
    select: Handler,
    act: &dyn Fn(WriteOp, Target) -> Option<Handler>,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let key = e.section.key();
    let path = e.file.path.clone();
    let word = status::status_word(e);
    let word = if e.section == Section::Conflicts {
        format!("conflict · {word}")
    } else {
        word
    };
    let name = status::file_label(&e.file);
    let one = || Target::Paths(vec![path.clone()]);
    let mut buttons: Vec<AnyElement> = Vec::new();
    let mut add = |verb: &str, glyph: &str, op: WriteOp, danger: bool| {
        // Delete is a discard of an untracked file: one id for both.
        let id_verb = match op {
            WriteOp::Stage => "stage",
            WriteOp::Unstage => "unstage",
            WriteOp::Discard => "discard",
        };
        let id = format!("git-{id_verb}-{key}-{path}");
        buttons.push(button(
            id,
            format!("{verb} {path}"),
            glyph,
            danger,
            act(op, one()),
            cx,
        ));
    };
    match e.section {
        Section::Staged => add("Unstage", "−", WriteOp::Unstage, false),
        Section::Changes => {
            add("Stage", "+", WriteOp::Stage, false);
            add("Discard", "↶", WriteOp::Discard, true);
        }
        Section::Untracked => {
            add("Stage", "+", WriteOp::Stage, false);
            add("Delete", "✕", WriteOp::Discard, true);
        }
        Section::Conflicts => {}
    }
    let tone = match status::badge_of(e) {
        'A' | 'U' => theme.success,
        'D' | '!' => theme.danger,
        _ => theme.warning,
    };
    tagged(format!("git-file-{key}-{path}"), format!("{name} {word}"))
        .role(Role::Row)
        .flex()
        .items_center()
        .gap_2()
        .pl_2()
        .when(picked, |d| d.bg(theme.list_active))
        .hover(|s| s.bg(theme.list_active))
        .cursor_pointer()
        .on_click(move |_, window, cx| select(window, cx))
        .child(
            div()
                .w(px(14.))
                .flex_none()
                .text_color(tone)
                .child(status::badge_of(e).to_string()),
        )
        .child(div().flex_1().min_w(px(0.)).truncate().child(name))
        .when(e.file.submodule, |d| {
            d.child(div().text_color(theme.muted_foreground).child("submodule"))
        })
        .child(
            div()
                .flex_none()
                .text_color(theme.muted_foreground)
                .child(word),
        )
        .child(div().flex_none().flex().gap_1().children(buttons))
        .into_any_element()
}

/// The repo chips, when the folder holds more than one repo.
fn repo_picker(
    main: &WeakEntity<Main>,
    project: i64,
    p: &ProjectGit,
    cx: &App,
) -> Option<AnyElement> {
    if !status::show_repo_picker(&p.repos) {
        return None;
    }
    let theme = cx.theme();
    let chips = p.repos.iter().map(|r| {
        let on = p.repo.as_deref() == Some(r.path.as_str());
        let text = status::repo_label(r);
        let label = if on {
            format!("{text} (selected)")
        } else {
            text.clone()
        };
        let (main, path) = (main.clone(), r.path.clone());
        tagged(format!("git-repo-{}", r.path), label)
            .flex_none()
            .px_2()
            .rounded(theme.radius)
            .border_1()
            .border_color(if on { theme.primary } else { theme.border })
            .when(on, |d| d.bg(theme.list_active))
            .cursor_pointer()
            .hover(|s| s.bg(theme.list_active))
            .on_click(move |_, window, cx| {
                let path = path.clone();
                main.update(cx, |m, cx| m.pick_repo(project, path, window, cx))
                    .ok();
            })
            .child(text)
    });
    Some(
        tagged("git-repos".to_string(), "Repositories")
            .role(Role::Group)
            .flex()
            .flex_wrap()
            .gap_1()
            .children(chips)
            .into_any_element(),
    )
}

/// The web's `GitConfirmDialog` for a discard: title, where, the paths (ten,
/// then "and N more"), the consequences, "This cannot be undone.", Cancel and
/// the danger button. Cancel, Escape and the scrim say no.
fn confirm_dialog(
    main: &WeakEntity<Main>,
    project: i64,
    plan: &DiscardPlan,
    focus: Option<&FocusHandle>,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let (no, yes, esc, scrim) = (main.clone(), main.clone(), main.clone(), main.clone());
    let mono = theme.mono_font_family.clone();
    let mut list = div().flex().flex_col().font_family(mono.clone());
    for p in &plan.listed {
        list = list.child(p.clone());
    }
    if plan.more > 0 {
        list = list.child(
            div()
                .text_color(theme.muted_foreground)
                .child(format!("and {} more", plan.more)),
        );
    }
    let boxed = tagged("git-confirm".to_string(), plan.title.clone())
        .role(Role::Group)
        .w(px(440.))
        .p_4()
        .flex()
        .flex_col()
        .gap_2()
        .bg(crate::theme::palette(cx).bg)
        .border_1()
        .border_color(theme.border)
        .rounded(theme.radius)
        // A click inside is not the scrim's.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(
            div()
                .font_weight(gpui::FontWeight::BOLD)
                .child(plan.title.clone()),
        )
        .child(format!(
            "In worktree {} on branch {}",
            plan.worktree, plan.branch
        ))
        .child(list)
        .children(plan.consequences.iter().map(|c| div().child(c.clone())))
        .child(
            div()
                .text_color(theme.danger)
                .child(plan.irreversible.clone()),
        )
        .child(
            div()
                .flex()
                .justify_end()
                .gap_2()
                .child(button(
                    "git-confirm-cancel".into(),
                    "Cancel".into(),
                    "Cancel",
                    false,
                    Some(Box::new(move |window, cx| {
                        no.update(cx, |m, cx| m.answer_discard(project, false, window, cx))
                            .ok();
                    })),
                    cx,
                ))
                .child(button(
                    "git-confirm-confirm".into(),
                    plan.confirm_label.clone(),
                    &plan.confirm_label,
                    true,
                    Some(Box::new(move |window, cx| {
                        yes.update(cx, |m, cx| m.answer_discard(project, true, window, cx))
                            .ok();
                    })),
                    cx,
                )),
        );
    div()
        .id("git-confirm-scrim")
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .bg(gpui::black().opacity(0.4))
        .when_some(focus, |d, f| d.track_focus(f))
        .on_key_down(move |e: &KeyDownEvent, window, cx| {
            if e.keystroke.key == "escape" {
                esc.update(cx, |m, cx| m.answer_discard(project, false, window, cx))
                    .ok();
            }
        })
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            scrim
                .update(cx, |m, cx| m.answer_discard(project, false, window, cx))
                .ok();
        })
        .child(boxed)
        .into_any_element()
}
