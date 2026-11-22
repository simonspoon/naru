//! The project's Git tab (`projects/<id>/git`, task 2928): the repo picker
//! when the project's folder holds several repos, the branch and ahead /
//! behind line, and the working tree's changed files grouped Conflicts /
//! Staged / Changes / Untracked, each with stage / unstage / discard, per file
//! and for a whole section; discard asks first in the web's confirm dialog.
//! Picking a row shows its diff beside the list ([`diff`], task 2929).
//! The History toggle shows the commit log instead ([`history`], task 2932).
//! See `docs/desktop.md`, "Git (phase 9)". Pure rules are in [`status`].
//!
//! The reads and writes are the core functions behind the web's routes, run
//! on the background executor: `core::git::discover_repos` under the
//! project's `local_path`, `core::git::view_of` on the picked repo, and for a
//! write the route's own steps on a fresh status (`pick_entry` /
//! `eligible_for_all`, `check_write`, `apply_write`). The tab reads again
//! when it opens, when the window comes to the front, on every db change from
//! another process and after every write.

pub mod commit;
pub mod diff;
pub mod history;
pub mod hunks;
pub mod nav;
pub mod refs;
pub mod status;
pub mod tree;

use crate::panels::tagged;
use crate::{Main, route};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, FocusHandle, InteractiveElement,
    IntoElement, KeyDownEvent, MouseButton, ParentElement, Role, ScrollHandle,
    StatefulInteractiveElement, Styled, Subscription, WeakEntity, Window, div, px,
};
use gpui_component::ActiveTheme;
use gpui_component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use naru::core::files::safe_path;
use naru::core::git::{
    WriteOp, apply_write, check_write, commit_info_of, discover_repos, eligible_for_all,
    pick_entry, view_of, worktrees_of,
};
use naru::core::{GitCommitInfo, GitFile, GitRepo, GitRepoView, Project};
use status::{DiscardPlan, Section, Target};
use std::collections::HashMap;
use std::path::Path;

/// The route suffix of this tab.
pub const TAB: &str = "git";

/// Where each project's picked repo lives in `Layout::panels`
/// (`{"<project id>": "<repo path>"}`), so a relaunch keeps it like the
/// web's `?repo=`.
const REPO_KEY: &str = "git-repos";

/// Where each project's picked worktree lives in `Layout::panels`
/// (`{"<project id>": "<worktree path>"}`), the web's `selectedWorktree` kept
/// across a relaunch. It is only a request: the tab reads it back through
/// `status::worktree_dir`, so a path `worktrees_of` does not list for the
/// picked repo falls back to the repo's own directory.
const WORKTREE_KEY: &str = "git-worktrees";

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
        /// What the commit box needs (`core::git::commit_info_of`).
        info: Option<Box<GitCommitInfo>>,
    },
}

/// What a yes in the confirm dialog runs.
enum Then {
    /// The discard, with the verb its failure is reported with (`discard` or
    /// `delete`).
    Discard(&'static str),
    /// An amend of a published HEAD or a merge commit, confirmed.
    Amend(commit::Request),
    /// A hunk discard (task 2930), confirmed.
    DiscardHunks(hunks::Request),
}

/// A write waiting on the person's answer.
struct Pending {
    plan: DiscardPlan,
    then: Then,
}

/// The commit box of one worktree (task 2931): its draft and the two fields.
struct CommitBox {
    /// The worktree it is for; another one gets a fresh box.
    dir: String,
    draft: commit::Draft,
    subject: Entity<InputState>,
    body: Entity<TextareaState>,
    /// Git's prepared message was offered once.
    prepared_done: bool,
    /// This box's commit is running.
    sending: bool,
    /// The last commit made here: `(short hash, amended)`.
    success: Option<(String, bool)>,
    /// The last commit's failure: what was attempted, then git's message.
    error: Option<(String, String)>,
    _subs: Vec<Subscription>,
}

/// What one project's Git tab holds.
struct ProjectGit {
    root: Root,
    repos: Vec<GitRepo>,
    /// The repo read (a `discover_repos` path), `None` before the first read
    /// or when there are none.
    repo: Option<String>,
    /// The worktree read, when a pick was honoured (a path `worktrees_of`
    /// listed for the repo); `None` = the repo's own directory.
    worktree: Option<String>,
    /// `None` until read.
    state: Option<Repo>,
    /// A write is running: every write control is off.
    busy: bool,
    /// A commit (or a hunk write) finished and `busy` stays on until the read
    /// after it lands, so nothing acts on the HEAD or digest from before it.
    reload_after_commit: bool,
    /// The last write's failure: what was attempted, then git's message.
    alert: Option<(String, String)>,
    pending: Option<Pending>,
    /// The Refs panel (task 2933).
    refs: refs::Refs,
    commit: Option<CommitBox>,
    /// Bumped by every read; an answer for an earlier one is dropped.
    refresh: u64,
    scroll: ScrollHandle,
    /// The picked file and its diff.
    diff: diff::DiffSlot,
    /// History mode (task 2932).
    history: history::HistorySlot,
    /// The working-tree list's layout, filter and selection (task 2966).
    list: tree::ListState,
    /// The list keys' cursor (task 3000).
    nav: nav::Nav,
    /// The Refs panel's scroller (the list keys reveal rows in it).
    refs_scroll: ScrollHandle,
}

impl ProjectGit {
    fn new() -> Self {
        ProjectGit {
            root: Root::Loading,
            repos: Vec::new(),
            repo: None,
            worktree: None,
            state: None,
            busy: false,
            reload_after_commit: false,
            alert: None,
            pending: None,
            refs: refs::Refs::default(),
            commit: None,
            refresh: 0,
            scroll: ScrollHandle::new(),
            diff: diff::DiffSlot::default(),
            history: history::HistorySlot::default(),
            list: tree::ListState::default(),
            nav: nav::Nav::default(),
            refs_scroll: ScrollHandle::new(),
        }
    }

    fn view(&self) -> Option<(&str, &GitRepoView)> {
        match &self.state {
            Some(Repo::Live { dir, view, .. }) => Some((dir, view)),
            _ => None,
        }
    }

    fn info(&self) -> Option<&GitCommitInfo> {
        match &self.state {
            Some(Repo::Live { info, .. }) => info.as_deref(),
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
    /// The Git screen's own, for its keys (`?`, Escape); a click inside the
    /// screen focuses it, a text box takes focus from it.
    keys_focus: Option<FocusHandle>,
    /// The "?" keys sheet is open (`showKeys`).
    keys: bool,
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

    /// The worktree `project`'s tab reads when a pick was honoured, else
    /// `None` (the repo's own directory).
    pub fn worktree(&self, project: i64) -> Option<&str> {
        self.projects.get(&project)?.worktree.as_deref()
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

    /// The commit info `project`'s commit box reads.
    pub fn commit_info(&self, project: i64) -> Option<&GitCommitInfo> {
        self.projects.get(&project)?.info()
    }

    /// The commit box's draft on `project`'s tab.
    pub fn commit_draft(&self, project: i64) -> Option<&commit::Draft> {
        Some(&self.projects.get(&project)?.commit.as_ref()?.draft)
    }

    /// The last commit made from `project`'s box: `(short hash, amended)`.
    pub fn commit_success(&self, project: i64) -> Option<&(String, bool)> {
        self.projects
            .get(&project)?
            .commit
            .as_ref()?
            .success
            .as_ref()
    }

    /// The commit failure shown on `project`'s box.
    pub fn commit_error(&self, project: i64) -> Option<&(String, String)> {
        self.projects.get(&project)?.commit.as_ref()?.error.as_ref()
    }
}

/// What a read found.
struct Fetched {
    root: Root,
    repos: Vec<GitRepo>,
    repo: Option<String>,
    worktree: Option<String>,
    /// The picked worktree was listed but unreadable: forget the pick.
    drop_pick: bool,
    state: Option<Repo>,
    refs: refs::RefsData,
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
fn fetch(
    project: Result<Project, String>,
    picked: Option<String>,
    picked_worktree: Option<String>,
) -> Fetched {
    let none = |root| Fetched {
        root,
        repos: Vec::new(),
        repo: None,
        worktree: None,
        drop_pick: false,
        state: None,
        refs: refs::RefsData::default(),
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
    // The picked worktree, only if it is one the repo lists (the web's
    // allowlist); every view and write of the tab then acts in its directory.
    let mut worktrees = Vec::new();
    let mut worktree = None;
    let mut drop_pick = false;
    let state = match repo_dir(&path, &repos, repo.as_deref()) {
        Some(repo_dir) => {
            let listed = worktrees_of(&repo_dir).unwrap_or_default();
            worktree = status::worktree_dir(&listed, picked_worktree.as_deref());
            let read = |dir: String| {
                view_of(&dir).map(|view| {
                    let info = commit_info_of(&dir).map(Box::new);
                    Repo::Live { dir, view, info }
                })
            };
            // A pick that is listed but cannot be read (its folder or .git
            // is broken) must not strand the tab: read the repo's own
            // directory and have the dead pick dropped.
            let mut state = worktree.clone().and_then(read);
            if state.is_none() && worktree.is_some() {
                worktree = None;
                drop_pick = true;
            }
            if state.is_none() {
                state = read(repo_dir.clone());
            }
            let state = state.unwrap_or(Repo::NotARepo(repo_dir));
            // `is_current` is the worktree at the project's folder whatever the
            // pick (docs/git-tab.md), so the list is the repo directory's.
            worktrees = listed;
            state
        }
        None => Repo::NotARepo(path.clone()),
    };
    let refs = match &state {
        Repo::Live { dir, .. } => refs::load_with(dir, worktrees),
        Repo::NotARepo(_) => refs::RefsData::default(),
    };
    Fetched {
        root: Root::Live(path),
        repos,
        repo,
        worktree,
        drop_pick,
        state: Some(state),
        refs,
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

    /// The worktree picked for `project`, from the layout.
    fn picked_worktree(&self, project: i64) -> Option<String> {
        self.layout
            .panels
            .get(WORKTREE_KEY)?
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
        if self.git.keys_focus.is_none() {
            self.git.keys_focus = Some(cx.focus_handle());
        }
        let picked = self.picked_repo(project);
        let picked_worktree = self.picked_worktree(project);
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
            let found = executor
                .spawn(async move { fetch(read, picked, picked_worktree) })
                .await;
            let drop_pick = found.drop_pick;
            this.update_in(cx, |this, window, cx| {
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
                    p.refs.reset();
                }
                p.refs.data = found.refs;
                p.root = found.root;
                p.repos = found.repos;
                p.repo = found.repo;
                p.worktree = found.worktree;
                p.state = found.state;
                if p.reload_after_commit {
                    p.reload_after_commit = false;
                    p.busy = false;
                }
                if drop_pick {
                    this.forget_worktree_pick(project);
                }
                this.ensure_filter(project, window, cx);
                this.reconcile_selection(project, cx);
                this.history_after_read(project, cx);
                this.sync_commit_box(project, window, cx);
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
        // A worktree belongs to its repo: another repo starts on its own.
        if let Some(m) = self
            .layout
            .panels
            .get_mut(WORKTREE_KEY)
            .and_then(|v| v.as_object_mut())
        {
            m.remove(&project.to_string());
        }
        if let Some(p) = self.git.projects.get_mut(&project) {
            p.alert = None;
        }
        self.save();
        self.load_git(window, cx);
    }

    /// Drops `project`'s worktree pick from the layout.
    fn forget_worktree_pick(&mut self, project: i64) {
        if let Some(m) = self
            .layout
            .panels
            .get_mut(WORKTREE_KEY)
            .and_then(|v| v.as_object_mut())
            && m.remove(&project.to_string()).is_some()
        {
            self.save();
        }
    }

    /// Picks worktree `path` of `project` (kept in the layout) and reads it:
    /// the header, list, diff, writes, commit box, History and branches all
    /// act in that directory. A path the repo does not list reads the repo's
    /// own directory (`fetch`).
    pub fn pick_worktree(
        &mut self,
        project: i64,
        path: String,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        // Already the active one (`GitView.tsx`): nothing to reload, and the
        // alert stays.
        if let Some(p) = self.git.projects.get(&project)
            && status::active_worktree_path(&p.refs.data.worktrees, p.worktree.as_deref())
                .as_deref()
                == Some(path.as_str())
        {
            return;
        }
        let map = self
            .layout
            .panels
            .entry(WORKTREE_KEY.to_string())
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
        p.pending = Some(Pending {
            plan,
            then: Then::Discard(verb),
        });
        p.alert = None;
        if let Some(f) = &self.git.focus {
            window.focus(f, cx);
        }
        cx.notify();
    }

    /// The dialog's answer: a yes discards exactly the paths it listed, or
    /// sends the amend it described.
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
            match pending.then {
                Then::Discard(verb) => {
                    let target = Target::Paths(pending.plan.paths);
                    self.run_git_write(project, WriteOp::Discard, target, verb, window, cx);
                }
                Then::Amend(req) => self.run_commit(project, req, window, cx),
                Then::DiscardHunks(req) => self.run_hunk_write(project, req, window, cx),
            }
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

    /// After a read: a fresh box for a worktree the box was not for, git's
    /// prepared message once, and the fields showing the draft's active half.
    fn sync_commit_box(&mut self, project: i64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.git.projects.get_mut(&project) else {
            return;
        };
        let Some((dir, _)) = p.view() else {
            p.commit = None;
            return;
        };
        if p.commit.as_ref().map(|b| b.dir.as_str()) != Some(dir) {
            let dir = dir.to_string();
            let subject = cx.new(|cx| InputState::new(window, cx).placeholder("Commit subject"));
            let body = cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(3, 10)
                    .placeholder("Body (optional)")
            });
            let typed = move |this: &mut Main,
                              e: &InputEvent,
                              window: &mut Window,
                              cx: &mut Context<Main>| {
                match e {
                    InputEvent::Change => this.commit_edited(project, cx),
                    InputEvent::PressEnter {
                        secondary: true, ..
                    } => this.submit_commit(project, window, cx),
                    _ => {}
                }
            };
            let subs = vec![
                cx.subscribe_in(&subject, window, move |this, _, e, window, cx| {
                    typed(this, e, window, cx)
                }),
                cx.subscribe_in(&body, window, move |this, _, e, window, cx| {
                    typed(this, e, window, cx)
                }),
            ];
            p.commit = Some(CommitBox {
                dir,
                draft: commit::Draft::default(),
                subject,
                body,
                prepared_done: false,
                sending: false,
                success: None,
                error: None,
                _subs: subs,
            });
        }
        let info = p.info().cloned();
        let b = p.commit.as_mut().expect("made above");
        if let Some(info) = &info
            && !b.prepared_done
        {
            b.prepared_done = true;
            b.draft = commit::apply_prepared(&b.draft, info);
        }
        show_commit_fields(b, info.as_ref(), window, cx);
    }

    /// A field changed: the draft's active half takes both fields' text.
    fn commit_edited(&mut self, project: i64, cx: &mut Context<Self>) {
        let Some(p) = self.git.projects.get_mut(&project) else {
            return;
        };
        let amending = {
            let Some(b) = &p.commit else { return };
            commit::amending_now(&b.draft, p.info())
        };
        let b = p.commit.as_mut().expect("checked above");
        let fields = commit::Fields {
            subject: b.subject.read(cx).value().replace(['\r', '\n'], " "),
            body: b.body.read(cx).value().to_string(),
        };
        if fields != commit::active_fields(&b.draft, amending) {
            b.success = None;
            b.draft = commit::with_fields(&b.draft, amending, fields);
        }
        cx.notify();
    }

    /// Replaces the box's draft by `f(draft, info)` and shows it.
    fn edit_commit_draft(
        &mut self,
        project: i64,
        f: impl FnOnce(&commit::Draft, &GitCommitInfo) -> commit::Draft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = self.git.projects.get_mut(&project) else {
            return;
        };
        let Some(info) = p.info().cloned() else {
            return;
        };
        let off = p.busy || p.pending.is_some();
        let Some(b) = p.commit.as_mut().filter(|_| !off) else {
            return;
        };
        b.success = None;
        b.draft = f(&b.draft, &info);
        show_commit_fields(b, Some(&info), window, cx);
        cx.notify();
    }

    /// The Amend switch: on loads HEAD's message (or the kept amend text),
    /// off brings the ordinary draft back.
    fn toggle_amend(&mut self, project: i64, window: &mut Window, cx: &mut Context<Self>) {
        self.edit_commit_draft(
            project,
            |d, info| {
                let Some(head) = &info.head else {
                    return d.clone();
                };
                let a = commit::amend_state(Some(info));
                if commit::amending_now(d, Some(info)) {
                    commit::stop_amend(d, Some(head))
                } else if a.offered && !a.disabled && commit::stale_amend(d, Some(info)).is_none() {
                    commit::start_amend(d, head)
                } else {
                    d.clone()
                }
            },
            window,
            cx,
        );
    }

    /// The commit button and Cmd-Enter: the web's checks, then the write, or
    /// the confirm dialog first for a published or merge HEAD's amend.
    fn submit_commit(&mut self, project: i64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.git.projects.get_mut(&project) else {
            return;
        };
        let (Some((dir, view)), Some(info), Some(b)) = (p.view(), p.info(), p.commit.as_ref())
        else {
            return;
        };
        if p.pending.is_some() {
            return;
        }
        let amending = commit::amending_now(&b.draft, Some(info));
        let fields = commit::active_fields(&b.draft, amending);
        let sections = status::split_sections(&view.files);
        let count = |s: Section| {
            sections
                .iter()
                .find(|(k, _)| *k == s)
                .map_or(0, |(_, e)| e.len())
        };
        let state = commit::commit_state(&commit::StateIn {
            busy: p.busy || b.sending,
            info: Some(info),
            has_conflicts: count(Section::Conflicts) > 0,
            staged: count(Section::Staged),
            subject: &fields.subject,
            amending,
        });
        if !state.can_commit {
            return;
        }
        let head = info.head.as_ref().filter(|_| amending);
        let req = commit::Request {
            message: commit::compose_message(&fields.subject, &fields.body),
            staged_digest: view.staged_digest.clone(),
            amend: amending,
            expected_head: head.map(|h| h.hash.clone()),
            allow_published: amending && info.head_published,
            allow_merge: head.is_some_and(|h| h.is_merge),
        };
        let plan = amending
            .then(|| commit::amend_confirm_plan(info, dir, &view.status.branch))
            .flatten();
        match plan {
            Some(plan) => {
                p.pending = Some(Pending {
                    plan,
                    then: Then::Amend(req),
                });
                if let Some(b) = p.commit.as_mut() {
                    b.error = None;
                }
                if let Some(f) = &self.git.focus {
                    window.focus(f, cx);
                }
                cx.notify();
            }
            None => self.run_commit(project, req, window, cx),
        }
    }

    /// Runs one commit off the UI thread, then reads the tab again whatever
    /// happened (never retried).
    fn run_commit(
        &mut self,
        project: i64,
        req: commit::Request,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = self.git.projects.get_mut(&project) else {
            return;
        };
        let Some((dir, view)) = p.view() else {
            return;
        };
        let (dir, branch) = (dir.to_string(), view.status.branch.clone());
        let Some(b) = p.commit.as_mut().filter(|b| b.dir == dir) else {
            return;
        };
        p.busy = true;
        p.alert = None;
        b.sending = true;
        b.success = None;
        b.error = None;
        let amend = req.amend;
        let job = cx.background_executor().spawn({
            let dir = dir.clone();
            async move { commit::write(&dir, &req) }
        });
        cx.spawn_in(window, async move |this, cx| {
            let done = job.await;
            this.update_in(cx, |this, window, cx| {
                if let Some(p) = this.git.projects.get_mut(&project) {
                    // Off once the read below lands (`load_git`).
                    p.reload_after_commit = true;
                    if let Some(b) = p.commit.as_mut().filter(|b| b.dir == dir) {
                        b.sending = false;
                        match done {
                            Ok((_, short)) => {
                                b.draft = commit::after_success(&b.draft, amend);
                                b.success = Some((short, amend));
                            }
                            Err(m) => {
                                b.error = Some((commit::failure_prefix(amend, &branch, &dir), m))
                            }
                        }
                    }
                }
                this.load_git(window, cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn dismiss_commit_error(&mut self, project: i64, cx: &mut Context<Self>) {
        if let Some(b) = self
            .git
            .projects
            .get_mut(&project)
            .and_then(|p| p.commit.as_mut())
        {
            b.error = None;
            cx.notify();
        }
    }

    /// Shows or hides the Refs panel; hiding it closes its form or confirm.
    fn toggle_git_refs(&mut self, project: i64, cx: &mut Context<Self>) {
        if let Some(p) = self.git.projects.get_mut(&project) {
            p.refs.open = !p.refs.open;
            p.refs.reset();
            self.nav_refs_toggled(project);
            cx.notify();
        }
    }

    /// Shows or hides the "?" keys sheet.
    fn toggle_git_keys(&mut self, cx: &mut Context<Self>) {
        self.git.keys = !self.git.keys;
        cx.notify();
    }

    /// Whether the "?" keys sheet is open.
    pub fn git_keys_open(&self) -> bool {
        self.git.keys
    }

    fn dismiss_git_alert(&mut self, project: i64, cx: &mut Context<Self>) {
        if let Some(p) = self.git.projects.get_mut(&project) {
            p.alert = None;
            cx.notify();
        }
    }
}

/// Puts the draft's active half into the two fields where they differ
/// (`set_value` emits no change, so the draft is not written back).
fn show_commit_fields(
    b: &CommitBox,
    info: Option<&GitCommitInfo>,
    window: &mut Window,
    cx: &mut Context<Main>,
) {
    let f = commit::active_fields(&b.draft, commit::amending_now(&b.draft, info));
    if b.subject.read(cx).value() != f.subject.as_str() {
        b.subject
            .update(cx, |s, cx| s.set_value(f.subject.clone(), window, cx));
    }
    if b.body.read(cx).value() != f.body.as_str() {
        b.body
            .update(cx, |s, cx| s.set_value(f.body.clone(), window, cx));
    }
}

/// `.git-mode-toggle button.active` / `.diff-view-mode button.active`: the
/// selected segment is a solid `--cyan` fill with `--bg` text, a `--cyan`
/// border and a 10px `--cyan-dim` glow. Apply it to a button built with
/// `theme::button(.., enabled = false, ..)`, so no hover fill washes it out.
pub(super) fn filled<E: Styled>(el: E, cx: &App) -> E {
    let p = crate::theme::palette(cx);
    let mut glow = gpui::BoxShadow::new(px(0.), px(0.), p.cyan_dim);
    glow.blur_radius = px(10.);
    el.bg(p.cyan)
        .text_color(p.bg)
        .border_color(p.cyan)
        .shadow(vec![glow])
}

/// `.git-commit-error` / `.git-wt-alert`: a red .08 wash with a red .5 border
/// at `--r-sm`, .85rem, padded .45rem .7rem.
fn alert_box<E: Styled>(el: E, cx: &App) -> E {
    let p = crate::theme::palette(cx);
    el.px(px(11.2))
        .py(px(7.2))
        .text_size(crate::theme::tokens::TEXT_SM)
        .border_1()
        .border_color(p.red.opacity(0.5))
        .bg(p.red.opacity(0.08))
        .rounded(crate::theme::tokens::RADIUS_SM)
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
    button_tip(id, label, text, danger, on, false, cx)
}

/// [`button`] that, when `tooltip`, also shows its label as the web's `title`
/// (a glyph-only control, task 2988).
fn button_tip(
    id: String,
    label: String,
    text: &str,
    danger: bool,
    on: Option<Handler>,
    tooltip: bool,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let off = on.is_none();
    let label = if off {
        format!("{label} (unavailable)")
    } else {
        label
    };
    let el = tagged(id, label.clone());
    let el = if tooltip {
        crate::panels::tip(el, label)
    } else {
        el
    };
    crate::theme::button(el, false, !off, cx)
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

/// `.git-keys`: the "?" button (`Keyboard shortcuts`, the web's title
/// `Keyboard shortcuts (?)` as its tooltip) and, while open, the keys sheet
/// `git-keys-pop` under it (`.git-keys-pop`: right-aligned, `--panel` on a
/// `--border-bright` hairline at `--r-md`, 0.8rem).
fn keys_control(main: &WeakEntity<Main>, open: bool, cx: &App) -> AnyElement {
    let p = crate::theme::palette(cx);
    let mono = crate::theme::tokens::FONT_MONO;
    let toggle = main.clone();
    let label = if open {
        "Keyboard shortcuts (expanded)"
    } else {
        "Keyboard shortcuts"
    };
    let button = crate::panels::tip(
        tagged("git-keys-button".to_string(), label),
        "Keyboard shortcuts (?)",
    );
    let button = crate::theme::button(button, false, true, cx)
        .flex_none()
        .min_w(px(32.))
        .justify_center()
        .font_family(mono)
        .cursor_pointer()
        .on_click(move |_, _, cx| {
            toggle.update(cx, |m, cx| m.toggle_git_keys(cx)).ok();
        })
        .child("?");
    let sheet = open.then(|| {
        let rows = status::GIT_KEYS.iter().map(|(k, what)| {
            div()
                .flex()
                .items_start()
                .child(
                    div()
                        .flex_none()
                        .w(px(190.))
                        .flex()
                        .items_start()
                        .py(px(3.2))
                        .pr(px(12.))
                        .child(
                            div()
                                .min_w(px(0.))
                                .px(px(5.6))
                                .py(px(1.6))
                                .rounded(crate::theme::tokens::RADIUS_SM)
                                .bg(p.surface)
                                .font_family(mono)
                                .text_size(px(11.52))
                                .child(k.to_string()),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .py(px(3.2))
                        .child(what.to_string()),
                )
        });
        gpui::deferred(
            tagged("git-keys-pop".to_string(), "Git tab keys")
                .role(Role::Dialog)
                .absolute()
                .right_0()
                .top_full()
                .mt(px(5.6))
                .w(px(384.))
                .px(px(12.))
                .py(px(9.6))
                .border_1()
                .border_color(p.border_bright)
                .rounded(crate::theme::tokens::RADIUS_MD)
                .bg(p.panel)
                .text_size(px(12.8))
                .flex()
                .flex_col()
                .children(rows)
                .child(
                    div()
                        .mt(px(8.))
                        .text_size(px(11.52))
                        .text_color(p.muted)
                        .child("Keys work while focus is inside the Git tab, not while typing."),
                ),
        )
    });
    div()
        .relative()
        .flex_none()
        .child(button)
        .children(sheet)
        .into_any_element()
}

/// The Git screen's keys (`GitView.tsx`'s `onKeyDown`, [`nav`]): only while
/// focus is on the screen itself or its diff, so never while typing in one of
/// its boxes; the one exception is Escape or Down in a filter box, which
/// hands focus to its list (caught first, so the box does not take them).
fn screen_keys(
    el: gpui::Stateful<gpui::Div>,
    main: &WeakEntity<Main>,
    focus: Option<&FocusHandle>,
) -> gpui::Stateful<gpui::Div> {
    let Some(focus) = focus.cloned() else {
        return el;
    };
    let (leave, keys) = (main.clone(), main.clone());
    el.track_focus(&focus)
        .capture_key_down(move |e: &KeyDownEvent, window, cx| {
            let m = &e.keystroke.modifiers;
            if m.platform || m.control || m.alt {
                return;
            }
            let key = crate::prefs::keyboard::web_key(&e.keystroke);
            if !matches!(key.as_deref(), Some("Escape" | "ArrowDown")) {
                return;
            }
            leave
                .update(cx, |m, cx| {
                    if m.git_leave_filter(window, cx) {
                        cx.stop_propagation();
                    }
                })
                .ok();
        })
        .on_key_down(move |e: &KeyDownEvent, window, cx| {
            let m = &e.keystroke.modifiers;
            if m.platform || m.control || m.alt {
                return;
            }
            let Some(key) = crate::prefs::keyboard::web_key(&e.keystroke) else {
                return;
            };
            keys.update(cx, |m, cx| {
                if m.git_key(&key, window, cx) {
                    cx.stop_propagation();
                }
            })
            .ok();
        })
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
        .text_size(crate::theme::tokens::TEXT_SM)
        .child(
            tagged("git-branch".to_string(), head.clone())
                .role(Role::Label)
                .text_color(crate::theme::palette(cx).cyan)
                .child(head),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .text_color(muted)
                .truncate()
                .child(dir.to_string()),
        )
        .child({
            let toggle = main.clone();
            let label = if p.refs.open {
                "Refs (selected)"
            } else {
                "Refs"
            };
            button(
                "git-refs-toggle".into(),
                label.into(),
                "Refs",
                false,
                Some(Box::new(move |_, cx| {
                    toggle
                        .update(cx, |m, cx| m.toggle_git_refs(project, cx))
                        .ok();
                })),
                cx,
            )
        });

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
            .map(|d| alert_box(d, cx))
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
                            .text_size(px(12.5))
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
    let commit = commit_box(main, project, p, &sections, cx);
    let (body, head) = tree::render_list(
        tree::ListIn {
            main,
            project,
            p,
            sections: &sections,
            tree: state.git_tree_mode(),
            has_conflicts,
            operation: view.operation.as_deref(),
            commit,
        },
        state,
        &act,
        cx,
    );
    // The toolbar and selection bar over the scrolling list.
    let body = div()
        .flex_1()
        .min_h(px(0.))
        .flex()
        .flex_col()
        .gap_2()
        .children(head)
        .child(body);

    let dialog = p
        .pending
        .as_ref()
        .map(|pending| confirm_dialog(main, project, &pending.plan, state.git.focus.as_ref(), cx));
    let picker = repo_picker(main, project, p, cx);
    let (refs_panel, refs_dialog) =
        refs::render(main, project, p, state.git.focus.as_ref(), cx).unzip();
    // Working tree | History, then the "?" keys button, end the header line.
    let header = header
        .child(history::mode_toggle(main, project, p.history.on, cx))
        .child(keys_control(main, state.git.keys, cx));
    let keys_focus = state.git.keys_focus.as_ref();
    if p.history.on {
        // History takes the list's and the diff's place; the Refs panel, while
        // shown, stays beside it.
        return Some(
            screen_keys(screen(), main, keys_focus)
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
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .min_h(px(0.))
                                .flex()
                                .flex_col()
                                .child(history::render(main, project, p, state.diff_mode(), cx)),
                        )
                        .children(refs_panel),
                )
                .children(dialog)
                .children(refs_dialog.flatten())
                .into_any_element(),
        );
    }
    // The list beside the diff of the picked row (the web's git-diff-pane);
    // the Refs panel, while it is shown, takes the diff's place.
    let pane = (refs_panel.is_none() && !view.files.is_empty())
        .then(|| diff::render_pane(main, project, p, state.diff_mode(), cx));
    let body = body
        .when(pane.is_some(), |b| b.flex_none().w(px(420.)))
        // Beside the panel the list may shrink, never push it off the window.
        .when(refs_panel.is_some(), |b| b.min_w(px(0.)));
    Some(
        screen_keys(screen(), main, keys_focus)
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
                    .children(pane)
                    .children(refs_panel),
            )
            .children(dialog)
            .children(refs_dialog.flatten())
            .into_any_element(),
    )
}

/// The commit box under the Staged section (the web's `GitCommitBox`):
/// where it commits, the identity, subject with its length guide, body, the
/// staged count, the Amend switch, the warnings, the button with why it is
/// off, and the last commit's success or failure.
fn commit_box(
    main: &WeakEntity<Main>,
    project: i64,
    p: &ProjectGit,
    sections: &[(Section, Vec<status::Entry>)],
    cx: &App,
) -> Option<AnyElement> {
    let b = p.commit.as_ref()?;
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    let pal = crate::theme::palette(cx);
    let info = p.info();
    let count = |s: Section| {
        sections
            .iter()
            .find(|(k, _)| *k == s)
            .map_or(0, |(_, e)| e.len())
    };
    let staged = count(Section::Staged);
    let amending = commit::amending_now(&b.draft, info);
    let amend = commit::amend_state(info);
    let stale = commit::stale_amend(&b.draft, info);
    let off = p.busy || p.pending.is_some();
    let fields = commit::active_fields(&b.draft, amending);
    let (_, level, guide) = commit::subject_guide(&fields.subject);
    let state = commit::commit_state(&commit::StateIn {
        busy: p.busy || b.sending,
        info,
        has_conflicts: count(Section::Conflicts) > 0,
        staged,
        subject: &fields.subject,
        amending,
    });
    let label = commit::button_label(&b.dir, amending, staged, info);
    let line = |id: String, text: String| tagged(id, text.clone()).role(Role::Label).child(text);
    let edit = |f: fn(&commit::Draft, &GitCommitInfo) -> commit::Draft| -> Option<Handler> {
        if off {
            return None;
        }
        let main = main.clone();
        Some(Box::new(move |window, cx| {
            main.update(cx, |m, cx| m.edit_commit_draft(project, f, window, cx))
                .ok();
        }))
    };

    let target = match info {
        Some(i) if i.detached => format!(
            "detached at {}",
            i.head.as_ref().map_or("HEAD", |h| h.short_hash.as_str())
        ),
        Some(i) => i.branch.clone().unwrap_or_default(),
        None => String::new(),
    };
    let mut col = tagged("git-commit".to_string(), "Commit".to_string())
        .role(Role::Group)
        .flex()
        .flex_col()
        // `.git-commit`: a `--surface-raised` card with a `--border` edge at
        // `--r-sm`, .5rem padding, .3rem between rows, text .78rem.
        .gap(px(4.8))
        .mx(px(8.))
        .my(px(6.4))
        .p(px(8.))
        .bg(pal.surface_raised)
        .border_1()
        .border_color(pal.border)
        .rounded(crate::theme::tokens::RADIUS_SM)
        .text_size(px(12.5))
        .child(
            tagged(
                "git-commit-target".to_string(),
                format!("{target} {}", b.dir).trim().to_string(),
            )
            .role(Role::Label)
            .flex()
            .gap_2()
            .child(div().text_color(pal.cyan).child(target.clone()))
            .child(
                div()
                    .text_color(muted)
                    .truncate()
                    .font_family(crate::theme::tokens::FONT_MONO)
                    .text_size(px(11.5))
                    .child(b.dir.clone()),
            ),
        );
    if let Some(i) = info {
        let who = match (&i.author_name, &i.author_email) {
            (Some(n), Some(e)) => format!("{n} <{e}>"),
            _ => "No author identity set".to_string(),
        };
        col = col.child(line("git-commit-identity".into(), who).text_color(muted));
    }
    let tone = match level {
        commit::GuideLevel::Ok => muted,
        commit::GuideLevel::Long => theme.warning,
        commit::GuideLevel::Over => theme.danger,
    };
    col = col
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.4))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .debug_selector(|| "git-commit-subject".to_string())
                        .child(
                            Input::new(&b.subject)
                                .accessibility_id("git-commit-subject")
                                .aria_label("Commit subject"),
                        ),
                )
                .child(
                    line("git-commit-count".into(), guide)
                        .flex_none()
                        .font_family(crate::theme::tokens::FONT_MONO)
                        .text_size(px(11.5))
                        .text_color(tone),
                ),
        )
        .child(
            div()
                .debug_selector(|| "git-commit-body".to_string())
                // `.git-commit-body`: mono .85rem.
                .font_family(crate::theme::tokens::FONT_MONO)
                .text_size(crate::theme::tokens::TEXT_SM)
                .child(
                    Textarea::new(&b.body)
                        .accessibility_id("git-commit-body")
                        .aria_label("Commit body"),
                ),
        )
        .child(
            line(
                "git-commit-staged".into(),
                format!("{} staged", status::plural(staged, "file")),
            )
            .text_color(muted),
        );
    if amend.offered {
        let short = info
            .and_then(|i| i.head.as_ref())
            .map(|h| format!(" ({})", h.short_hash))
            .unwrap_or_default();
        let text = format!("Amend last commit{short}");
        let toggle = (!(amend.disabled || stale.is_some() || off)).then(|| {
            let main = main.clone();
            Box::new(move |window: &mut Window, cx: &mut App| {
                main.update(cx, |m, cx| m.toggle_amend(project, window, cx))
                    .ok();
            }) as Handler
        });
        let mark = if amending { "☑" } else { "☐" };
        let label = if amending {
            format!("{text} (on)")
        } else {
            format!("{text} (off)")
        };
        // The label `button` gave this row before it became a checkbox row.
        let label = if toggle.is_none() {
            format!("{label} (unavailable)")
        } else {
            label
        };
        // `.git-commit-amend`: a checkbox row, .82rem, the box in `--cyan`.
        col = col.child(
            tagged("git-commit-amend".to_string(), label)
                .flex()
                .items_center()
                .gap(px(6.4))
                .text_size(px(13.1))
                .when(toggle.is_none(), |d| d.opacity(0.7))
                .when_some(toggle, |d, on| {
                    d.cursor_pointer().on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        on(window, cx)
                    })
                })
                .child(div().text_color(pal.cyan).child(mark))
                .child(text),
        );
        let reason = if stale.is_some() {
            Some(commit::STALE_AMEND_REASON.to_string())
        } else {
            amend.reason.clone()
        };
        if let Some(r) = reason {
            col = col.child(line("git-commit-amend-reason".into(), r).text_color(muted));
        }
    }
    if let Some(a) = stale {
        let mut actions = div().flex().gap_2();
        if amend.offered && !amend.disabled {
            actions = actions.child(button(
                "git-commit-stale-use".into(),
                "Use my text for the new commit".into(),
                "Use my text for the new commit",
                false,
                edit(|d, i| match &i.head {
                    Some(h) => commit::adopt_stale_amend(d, h),
                    None => d.clone(),
                }),
                cx,
            ));
        }
        actions = actions.child(button(
            "git-commit-stale-drop".into(),
            "Discard it".into(),
            "Discard it",
            false,
            edit(|d, _| commit::drop_stale_amend(d)),
            cx,
        ));
        col = col.child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    line("git-commit-stale".into(), commit::stale_amend_text(a))
                        .text_color(theme.warning),
                )
                .child(actions),
        );
    }
    for (i, w) in state.warnings.iter().enumerate() {
        col =
            col.child(line(format!("git-commit-warning-{i}"), w.clone()).text_color(theme.warning));
    }
    let submit = (state.can_commit && !b.sending).then(|| {
        let main = main.clone();
        Box::new(move |window: &mut Window, cx: &mut App| {
            main.update(cx, |m, cx| m.submit_commit(project, window, cx))
                .ok();
        }) as Handler
    });
    let text = if b.sending {
        if amending {
            "Amending…"
        } else {
            "Committing…"
        }
        .to_string()
    } else {
        label.clone()
    };
    col = col.child(
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(button(
                "git-commit-button".into(),
                label,
                &text,
                false,
                submit,
                cx,
            ))
            .children(
                state
                    .reason
                    .map(|r| line("git-commit-reason".into(), r).text_color(muted)),
            ),
    );
    if let Some((short, amended)) = &b.success {
        col = col.child(
            line(
                "git-commit-success".into(),
                commit::success_text(*amended, short),
            )
            .text_color(theme.success),
        );
    }
    if let Some((prefix, message)) = &b.error {
        let close = main.clone();
        col = col.child(
            tagged(
                "git-commit-error".to_string(),
                format!("{prefix} {message}"),
            )
            .role(Role::Label)
            .flex()
            .gap_2()
            .items_start()
            .text_color(theme.danger)
            .map(|d| alert_box(d, cx))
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
                            .text_size(px(12.5))
                            .child(message.clone()),
                    ),
            )
            .child(button(
                "git-commit-error-close".into(),
                "Dismiss".into(),
                "×",
                false,
                Some(Box::new(move |_, cx| {
                    close
                        .update(cx, |m, cx| m.dismiss_commit_error(project, cx))
                        .ok();
                })),
                cx,
            )),
        );
    }
    Some(col.into_any_element())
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
