//! The Git tab's Refs panel (task 2933): the repo's branches (create, switch
//! with stash-on-switch, rename, delete), its stashes (push, pop, apply, drop)
//! and a read-only list of its worktrees. The web's `gitRefs.ts` rules are
//! ported word for word as pure functions here (reasons, labels, target
//! lines, the name checks, `switchPlan` and the other confirm plans); the
//! writes are the core functions the web's routes call (`create_branch`,
//! `switch_branch`, `rename_branch`, `delete_branch`, `stash_push`,
//! `stash_entry_op`), run off the UI thread on the directory the tab already
//! reads. They share the tab's `busy` flag with the status writes.
//!
//! A write acts in the directory the tab reads: the picked worktree's (task
//! 2966, the Worktrees rows are the selector) else the picked repo's own;
//! its row in `worktrees_of` gives the web's `RefCtx`.
//!
//! Ids: the panel `git-refs`; headings `git-refs-branches`, `git-refs-stashes`,
//! `git-refs-worktrees`; `git-branch-new`; per branch `git-branch-row-<name>`,
//! `git-branch-switch-<name>`, `git-branch-rename-<name>`,
//! `git-branch-delete-<name>`, and for a remote one
//! `git-branch-from-remote-<name>`; `git-stash-push`; per stash
//! `git-stash-row-<index>`, `git-stash-apply-<index>`, `git-stash-pop-<index>`,
//! `git-stash-drop-<index>`; `git-worktree-row-<path>` (a button: pick that worktree, labelled
//! `(selected)` for the active one and `(unavailable)` when bare or
//! prunable); the form `git-form`
//! with `git-form-input`, `git-form-switch`, `git-form-untracked`,
//! `git-form-problem`, `git-form-cancel`, `git-form-submit`; the confirm
//! `git-ref-confirm` with `git-ref-confirm-cancel` / `git-ref-confirm-confirm`;
//! `git-notice` and `git-notice-close`; `git-refs-status`;
//! `git-ref-stash-switch`.

use super::nav::{self, Cur};
use super::{Handler, ProjectGit, Repo, button, button_tip};
use crate::Main;
use crate::panels::tagged;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Context, FocusHandle, InteractiveElement, IntoElement,
    KeyDownEvent, MouseButton, ParentElement, Role, StatefulInteractiveElement, Styled,
    Subscription, WeakEntity, Window, div, px,
};
use gpui_component::ActiveTheme;
use gpui_component::input::{Escape, Input, InputEvent, InputState};
use naru::core::git::{
    DeleteOutcome, RefErr, StashOp, branches_of, check_stash_message, create_branch, delete_branch,
    rename_branch, stash_entry_op, stash_push, stashes_of, switch_branch, view_of, worktrees_of,
};
use naru::core::{GitBranch, GitBranchKind, GitStash, GitStatus, GitWorktree};

// ---- the pure rules (`gitRefs.ts`, `gitActions.ts`) ----

/// Where a write acts, as the view on screen was read for it.
#[derive(Clone, Debug, PartialEq)]
pub struct RefCtx {
    /// Full path of the worktree; `None` = unresolved: nothing is sent.
    pub worktree: Option<String>,
    /// The worktree's branch; the short sha when detached.
    pub branch: String,
    pub detached: bool,
    /// The worktree is the repo's main checkout.
    pub is_main: bool,
    /// Linked worktrees of the repo (everything but the main checkout).
    pub linked: usize,
    /// merge | rebase | cherry-pick | revert | bisect, else `None`.
    pub operation: Option<String>,
    /// Uncommitted changes in it; `None` = not known (the view is loading).
    pub dirty: Option<bool>,
    /// The view on screen is another worktree's (a switch is loading).
    pub stale: bool,
}

/// `refCtxOf` for the directory the tab reads (`dir`, selected), a fresh view.
pub fn ref_ctx_of(
    worktrees: &[GitWorktree],
    dir: &str,
    status: &GitStatus,
    operation: Option<&str>,
    fresh: bool,
) -> RefCtx {
    let w = worktrees
        .iter()
        .find(|w| w.path == dir)
        .or_else(|| worktrees.iter().find(|w| w.is_current));
    RefCtx {
        worktree: Some(dir.to_string()),
        branch: status.branch.clone(),
        detached: w.is_some_and(|w| w.detached),
        is_main: w.is_some_and(|w| w.is_main),
        linked: worktrees.iter().filter(|x| !x.is_main).count(),
        operation: if fresh {
            operation.map(String::from)
        } else {
            None
        },
        dirty: fresh.then_some(status.dirty > 0),
        stale: !fresh,
    }
}

/// No commits yet: a worktree on a branch name that no branch row carries.
pub fn is_unborn(branches: Option<&[GitBranch]>, ctx: &RefCtx) -> bool {
    branches.is_some_and(|b| {
        !ctx.detached
            && ctx.worktree.is_some()
            && !b
                .iter()
                .any(|b| b.kind == GitBranchKind::Local && b.is_head)
    })
}

pub fn operation_reason(op: &str) -> String {
    let word = match op {
        "merge" => "Merge",
        "rebase" => "Rebase",
        "cherry-pick" => "Cherry-pick",
        "revert" => "Revert",
        "bisect" => "Bisect",
        other => other,
    };
    format!("{word} in progress in this worktree. Finish or abort it in the terminal.")
}

pub const NO_WORKTREE: &str = "The worktree path is unknown.";
pub const LOADING_WORKTREE: &str = "Loading this worktree.";
pub const NO_COMMITS: &str = "No commits yet.";

/// Why every write control is off, whatever the row: no worktree, a loading
/// one, or a write / dialog in flight.
pub fn write_off_reason(ctx: &RefCtx, busy: bool) -> Option<String> {
    if busy {
        return Some("Another git action is in progress.".into());
    }
    if ctx.worktree.is_none() {
        return Some(NO_WORKTREE.into());
    }
    if ctx.stale {
        return Some(LOADING_WORKTREE.into());
    }
    None
}

/// A name git would read as a flag: the server refuses to act on it.
fn dash_reason(name: &str) -> Option<String> {
    name.starts_with('-')
        .then(|| "Rename it in the terminal.".into())
}

/// The worktree that holds the branch when it is another one.
fn held_elsewhere(b: &GitBranch) -> Option<&str> {
    match &b.worktree {
        Some(w) if !b.is_head => Some(w),
        _ => None,
    }
}

pub fn switch_reason(ctx: &RefCtx, b: &GitBranch) -> Option<String> {
    if let Some(held) = held_elsewhere(b) {
        return Some(format!("Checked out in {held}"));
    }
    if b.is_head {
        return Some("Already the current branch".into());
    }
    if let Some(d) = dash_reason(&b.name) {
        return Some(d);
    }
    ctx.operation.as_deref().map(operation_reason)
}

pub fn rename_reason(b: &GitBranch) -> Option<String> {
    if let Some(held) = held_elsewhere(b) {
        return Some(format!("Checked out in {held}"));
    }
    dash_reason(&b.name)
}

pub fn delete_reason(b: &GitBranch) -> Option<String> {
    if let Some(held) = held_elsewhere(b) {
        return Some(format!("Checked out in {held}"));
    }
    if b.is_head {
        return Some("Can't delete the checked-out branch".into());
    }
    dash_reason(&b.name)
}

/// "New branch" from the header (from HEAD).
pub fn new_branch_reason(unborn: bool) -> Option<String> {
    unborn.then(|| NO_COMMITS.into())
}

/// Why "Switch to it" of a new branch is off: switching is refused mid-operation.
pub fn switch_to_it_reason(ctx: &RefCtx) -> Option<String> {
    ctx.operation.as_deref().map(operation_reason)
}

pub fn stash_push_reason(ctx: &RefCtx, unborn: bool) -> Option<String> {
    if let Some(op) = ctx.operation.as_deref() {
        return Some(operation_reason(op));
    }
    unborn.then(|| NO_COMMITS.into())
}

/// Apply and Pop (not Drop) are refused mid-operation.
pub fn stash_apply_reason(ctx: &RefCtx) -> Option<String> {
    ctx.operation.as_deref().map(operation_reason)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RefVerb {
    Switch,
    Rename,
    Delete,
    BranchFromRemote,
    Apply,
    Pop,
    Drop,
    NewBranch,
    Stash,
}

/// The label of a control: names its target, and for the ones that act on the
/// worktree, the worktree's full path and branch.
pub fn ref_label(verb: RefVerb, subject: &str, ctx: &RefCtx) -> String {
    let wt = ctx.worktree.as_deref().unwrap_or("an unknown worktree");
    let where_ = match &ctx.worktree {
        None => "an unknown worktree".to_string(),
        Some(w) => format!("{w} (branch {})", ctx.branch),
    };
    match verb {
        RefVerb::Switch => format!("Switch to {subject} in {where_}"),
        RefVerb::Rename => format!("Rename branch {subject}"),
        RefVerb::Delete => format!("Delete branch {subject}"),
        RefVerb::BranchFromRemote => format!("Create local branch from {subject}"),
        RefVerb::Apply => format!("Apply {subject} to {} in {wt}", ctx.branch),
        RefVerb::Pop => format!("Pop {subject} onto {} in {wt}", ctx.branch),
        RefVerb::Drop => format!("Drop {subject}"),
        RefVerb::NewBranch => format!("New branch from {} in {wt}", ctx.branch),
        RefVerb::Stash => format!("Stash changes in {} in {wt}", ctx.branch),
    }
}

pub fn branch_target_line(ctx: &RefCtx) -> String {
    format!(
        "Switch and New branch act on {} · {}",
        ctx.branch,
        ctx.worktree.as_deref().unwrap_or("unknown worktree")
    )
}

pub fn stash_target_line(ctx: &RefCtx) -> String {
    format!(
        "Stashes are shared by all worktrees. Apply, Pop and Stash act on {} · {}",
        ctx.branch,
        ctx.worktree.as_deref().unwrap_or("unknown worktree")
    )
}

/// What a new branch starts at (the web's also has a History commit, which
/// the desktop app has no screen for).
#[derive(Clone, Debug, PartialEq)]
pub enum NewBranchSource {
    Head,
    Remote(String),
}

pub fn new_branch_title(src: &NewBranchSource, ctx: &RefCtx) -> String {
    match src {
        NewBranchSource::Head if ctx.detached => format!("New branch at {}", ctx.branch),
        NewBranchSource::Head => format!("New branch from {}", ctx.branch),
        NewBranchSource::Remote(n) => format!("New local branch from {n}"),
    }
}

/// On by default from the header; off from a remote row (the person's
/// checkout does not move unless asked).
pub fn default_switch(src: &NewBranchSource, ctx: &RefCtx) -> bool {
    *src == NewBranchSource::Head && switch_to_it_reason(ctx).is_none()
}

/// Why a new branch name is not acceptable, or `None`. A convenience: core
/// runs `git check-ref-format` and gives its own message. An empty name is not
/// a problem to show, only to not submit.
pub fn branch_name_problem(
    raw: &str,
    existing: &[String],
    renaming: Option<&str>,
) -> Option<String> {
    let name = raw.trim();
    if name.is_empty() {
        return None;
    }
    if name.chars().any(|c| c <= ' ' || c == '\u{7f}') {
        return Some("A branch name cannot contain spaces or control characters.".into());
    }
    if name.starts_with('-') {
        return Some("A branch name cannot start with \"-\".".into());
    }
    if name == "@" {
        return Some("A branch cannot be named \"@\".".into());
    }
    if name.contains("..") {
        return Some("A branch name cannot contain \"..\".".into());
    }
    if name.chars().any(|c| "~^:?*[\\".contains(c)) {
        return Some("A branch name cannot contain any of ~ ^ : ? * [ \\".into());
    }
    if name.contains("@{") {
        return Some("A branch name cannot contain \"@{\".".into());
    }
    if name.starts_with('/') || name.ends_with('/') || name.contains("//") {
        return Some("A branch name cannot start or end with \"/\" or contain \"//\".".into());
    }
    if name.ends_with('.') {
        return Some("A branch name cannot end with \".\".".into());
    }
    if name
        .split('/')
        .any(|c| c.starts_with('.') || c.ends_with(".lock"))
    {
        return Some(
            "A branch name cannot have a part that starts with \".\" or ends with \".lock\"."
                .into(),
        );
    }
    if renaming == Some(name) {
        return Some("That is already its name.".into());
    }
    if existing.iter().any(|e| e == name) {
        return Some(format!("A branch named {name} already exists."));
    }
    None
}

/// The stash message: optional, one line, at most 200 bytes (core's cap).
pub fn stash_message_problem(raw: &str) -> Option<String> {
    let m = raw.trim();
    // Core's rule (`check_stash_message`), so what passes here is sent.
    if m.chars().any(char::is_control) {
        return Some("A stash message is a single line.".into());
    }
    if m.len() > 200 {
        return Some("A stash message is at most 200 bytes.".into());
    }
    None
}

/// "Stash and switch" is offered only when git refused because the switch
/// would overwrite local changes or untracked files (core runs git with
/// `LC_ALL=C`, so the text is stable). Any other failure offers nothing.
pub fn offers_stash_switch(e: &RefErr) -> bool {
    matches!(e, RefErr::Conflict(m) if m.contains("would be overwritten"))
}

/// What the main-checkout and detached-HEAD confirms of a switch need.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SwitchInfo {
    pub is_main: bool,
    pub linked: usize,
    pub detached: bool,
}

pub fn plural(n: usize, word: &str) -> String {
    format!("{n} {word}{}", if n == 1 { "" } else { "s" })
}

/// A confirm dialog's whole text (the web's `ConfirmPlan`).
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub title: String,
    pub worktree: String,
    pub branch: String,
    pub list_label: String,
    pub listed: Vec<String>,
    /// The line after the list ("and more"), when it was cut.
    pub more: Option<String>,
    pub consequences: Vec<String>,
    pub confirm_label: String,
    /// Empty = none.
    pub irreversible: String,
    pub mono: bool,
}

fn plan(wt: &str, branch: &str, title: String, label: &str, listed: Vec<String>) -> Plan {
    Plan {
        title,
        worktree: wt.to_string(),
        branch: branch.to_string(),
        list_label: label.to_string(),
        listed,
        more: None,
        consequences: Vec::new(),
        confirm_label: String::new(),
        irreversible: String::new(),
        mono: false,
    }
}

fn short_of(hash: &str) -> &str {
    hash.get(..7).unwrap_or(hash)
}

/// The stash as the dialogs name it: `stash@{0}` and its message.
fn stash_line(s: &GitStash) -> String {
    if s.message.trim().is_empty() {
        s.name.clone()
    } else {
        format!("{}: {}", s.name, s.message)
    }
}

/// The first dialog of a delete: always asked, before anything is sent.
pub fn delete_branch_plan(name: &str, tip: &str, wt: &str, branch: &str) -> Plan {
    let at = if tip.is_empty() {
        String::new()
    } else {
        format!(" (at {})", short_of(tip))
    };
    Plan {
        consequences: vec![format!(
            "The branch {name}{at} is deleted. Git deletes it only when it is fully merged; if it is not, you see the commits that would be lost and are asked again."
        )],
        confirm_label: "Delete branch".into(),
        irreversible: "A deleted branch cannot be restored from here.".into(),
        ..plan(
            wt,
            branch,
            format!("Delete branch {name}?"),
            "Branch",
            vec![name.to_string()],
        )
    }
}

/// The second, distinct dialog: git refused, so this lists what would become
/// unreachable (up to 50, "and more" past that).
pub fn force_delete_plan(name: &str, res: &DeleteOutcome, wt: &str, branch: &str) -> Plan {
    let n = res.unmerged.len();
    let count = if res.unmerged_more {
        "50 or more commits".to_string()
    } else {
        plural(n, "commit")
    };
    let unreachable = if n == 0 && !res.unmerged_more {
        "0 commits become unreachable: every commit on it is also reachable from another branch, tag or worktree.".to_string()
    } else {
        format!(
            "{count} {} unreachable, found again only through the reflog.",
            if n == 1 && !res.unmerged_more {
                "becomes"
            } else {
                "become"
            }
        )
    };
    Plan {
        more: res.unmerged_more.then(|| "and more".to_string()),
        consequences: vec![
            format!(
                "Git refused: {name} (at {}) is not fully merged.",
                short_of(&res.hash)
            ),
            unreachable,
        ],
        confirm_label: "Force delete branch".into(),
        irreversible: "This cannot be undone from here.".into(),
        mono: true,
        ..plan(
            wt,
            branch,
            format!("Force delete branch {name}?"),
            &format!("Commits only on {name}"),
            res.unmerged
                .iter()
                .map(|c| format!("{} {}", c.short_hash, c.subject))
                .collect(),
        )
    }
}

/// The dialog of a switch from the main checkout and/or a detached HEAD;
/// `None` when neither applies (a plain switch never asks).
pub fn switch_plan(
    name: &str,
    info: SwitchInfo,
    stash: bool,
    wt: &str,
    branch: &str,
) -> Option<Plan> {
    let mut consequences: Vec<String> = Vec::new();
    if info.is_main {
        consequences.push(format!(
            "This is the main checkout. {} {} based on it, agents' worktrees are made from it, and Naru may be served from this folder.",
            plural(info.linked, "linked worktree"),
            if info.linked == 1 { "is" } else { "are" }
        ));
    }
    if info.detached {
        consequences.push(format!(
            "HEAD is detached at {branch}. Commits made here are on no branch: once you switch, they are reachable only through the reflog. Create a branch here first to keep them."
        ));
    }
    if consequences.is_empty() {
        return None;
    }
    if stash {
        consequences
            .push("Your uncommitted changes, including untracked files, are stashed first.".into());
    }
    Some(Plan {
        consequences,
        confirm_label: if stash {
            "Stash and switch".into()
        } else {
            "Switch branch".into()
        },
        ..plan(
            wt,
            branch,
            format!(
                "{} to {name}?",
                if stash { "Stash and switch" } else { "Switch" }
            ),
            "Branch",
            vec![name.to_string()],
        )
    })
}

/// A create that switches in the main checkout: `switch_plan` retitled.
pub fn create_switch_plan(name: &str, info: SwitchInfo, wt: &str, branch: &str) -> Option<Plan> {
    let mut p = switch_plan(
        name,
        SwitchInfo {
            detached: false,
            ..info
        },
        false,
        wt,
        branch,
    )?;
    p.title = format!("Create {name} and switch to it?");
    p.confirm_label = "Create and switch".into();
    Some(p)
}

fn dirty_line(dirty: Option<bool>) -> &'static str {
    if dirty.is_none() {
        "It is not known whether this worktree has uncommitted changes."
    } else {
        "This worktree has uncommitted changes."
    }
}

/// Popping onto a dirty (or not known to be clean) tree.
pub fn pop_plan(stash: &GitStash, dirty: Option<bool>, wt: &str, branch: &str) -> Plan {
    Plan {
        consequences: vec![
            dirty_line(dirty).into(),
            "The stash is applied on top of them and, when that succeeds, removed from the list. If it conflicts, git leaves the conflicts in the files and the stash stays.".into(),
        ],
        confirm_label: "Pop stash".into(),
        ..plan(wt, branch, format!("Pop {}?", stash.name), "Stash", vec![stash_line(stash)])
    }
}

/// Applying onto a dirty (or not known to be clean) tree.
pub fn apply_plan(stash: &GitStash, dirty: Option<bool>, wt: &str, branch: &str) -> Plan {
    Plan {
        consequences: vec![
            dirty_line(dirty).into(),
            "The stash is applied on top of them and stays in the list. If it conflicts, git leaves the conflicts in the files.".into(),
        ],
        confirm_label: "Apply stash".into(),
        ..plan(wt, branch, format!("Apply {}?", stash.name), "Stash", vec![stash_line(stash)])
    }
}

pub fn drop_plan(stash: &GitStash, wt: &str, branch: &str) -> Plan {
    Plan {
        consequences: vec![
            "The stash is removed from the list for every worktree. Its changes are not applied anywhere.".into(),
        ],
        confirm_label: "Drop stash".into(),
        irreversible: "A dropped stash cannot be restored from here.".into(),
        ..plan(wt, branch, format!("Drop {}?", stash.name), "Stash", vec![stash_line(stash)])
    }
}

/// One write, with what its status line, failure text and the core call need.
#[derive(Clone, Debug)]
pub enum Job {
    Create {
        name: String,
        from_remote: Option<String>,
        switch: bool,
    },
    Switch {
        name: String,
        stash: bool,
    },
    Rename {
        name: String,
        to: String,
    },
    /// `force`: the hash the refused delete reported (`expected_hash`).
    Delete {
        name: String,
        force: Option<String>,
    },
    Push {
        message: Option<String>,
        untracked: bool,
    },
    Entry {
        op: StashOp,
        stash: GitStash,
        confirmed: bool,
    },
}

/// The status line while a write runs (`busyText`).
pub fn busy_text(job: &Job) -> String {
    match job {
        Job::Switch { name, stash } => format!(
            "{} to {name}…",
            if *stash {
                "Stashing and switching"
            } else {
                "Switching"
            }
        ),
        Job::Create { name, .. } => format!("Creating {name}…"),
        Job::Rename { name, to } => format!("Renaming {name} to {to}…"),
        Job::Delete { name, .. } => format!("Deleting {name}…"),
        Job::Push { .. } => "Stashing changes…".into(),
        Job::Entry { op, stash, .. } => format!(
            "{} {}…",
            match op {
                StashOp::Apply => "Applying",
                StashOp::Pop => "Popping",
                StashOp::Drop => "Dropping",
            },
            stash.name
        ),
    }
}

/// Failure texts (`refFailurePrefix`): what was attempted and where, then
/// git's message verbatim.
pub fn failure_prefix(job: &Job, wt: &str) -> String {
    match job {
        Job::Create { name, .. } => format!("Could not create branch {name} in {wt}:"),
        Job::Switch { name, stash } => format!(
            "Could not {} to {name} in {wt}:",
            if *stash { "stash and switch" } else { "switch" }
        ),
        Job::Rename { name, to } => format!("Could not rename {name} to {to} in {wt}:"),
        Job::Delete { name, .. } => format!("Could not delete branch {name} in {wt}:"),
        Job::Push { .. } => format!("Could not stash changes in {wt}:"),
        Job::Entry { op, stash, .. } => format!(
            "Could not {} {} in {wt}:",
            match op {
                StashOp::Apply => "apply",
                StashOp::Pop => "pop",
                StashOp::Drop => "drop",
            },
            stash.name
        ),
    }
}

/// What a write answered.
pub enum Done {
    Notice(Option<String>),
    Deleted(DeleteOutcome),
}

/// The core call of `job` in `dir`.
pub fn run_job(dir: &str, job: &Job) -> Result<Done, RefErr> {
    match job {
        Job::Create {
            name,
            from_remote,
            switch,
        } => create_branch(dir, name, None, from_remote.as_deref(), *switch).map(Done::Notice),
        Job::Switch { name, stash } => switch_branch(dir, name, *stash).map(Done::Notice),
        Job::Rename { name, to } => rename_branch(dir, name, to).map(Done::Notice),
        Job::Delete { name, force } => {
            delete_branch(dir, name, force.is_some(), force.as_deref()).map(Done::Deleted)
        }
        Job::Push { message, untracked } => {
            stash_push(dir, message.as_deref(), *untracked).map(Done::Notice)
        }
        Job::Entry {
            op,
            stash,
            confirmed,
        } => stash_entry_op(dir, *op, stash.index, &stash.hash, *confirmed).map(Done::Notice),
    }
}

fn message_of(e: RefErr) -> String {
    match e {
        RefErr::Validation(m) | RefErr::NotFound(m) | RefErr::Conflict(m) => m,
    }
}

// ---- state ----

/// What the panel lists, read with the tab's view.
#[derive(Clone, Debug, Default)]
pub struct RefsData {
    pub branches: Vec<GitBranch>,
    pub stashes: Vec<GitStash>,
    pub worktrees: Vec<GitWorktree>,
}

/// The branches, stashes and worktrees of `dir` (empty where git says no).
pub fn load(dir: &str) -> RefsData {
    load_with(dir, worktrees_of(dir).unwrap_or_default())
}

/// [`load`] with the worktree list already read (the tab reads it first to
/// resolve the pick).
pub fn load_with(dir: &str, worktrees: Vec<GitWorktree>) -> RefsData {
    RefsData {
        branches: branches_of(dir).unwrap_or_default(),
        stashes: stashes_of(dir).unwrap_or_default(),
        worktrees,
    }
}

#[derive(Clone, Debug, PartialEq)]
enum FormKind {
    Create { from_remote: Option<String> },
    Rename { name: String, current: bool },
    Stash,
}

struct Form {
    kind: FormKind,
    title: String,
    note: String,
    input: gpui::Entity<InputState>,
    _sub: Subscription,
    switch: bool,
    switch_off: Option<String>,
    untracked: bool,
    /// Local branch names, for the "already exists" check.
    existing: Vec<String>,
}

struct Confirm {
    plan: Plan,
    /// Runs on a yes.
    then: Job,
}

enum Dialog {
    Form(Form),
    Confirm(Confirm),
}

/// What one project's Refs panel holds besides the lists.
#[derive(Default)]
pub struct Refs {
    pub data: RefsData,
    /// The panel is shown (the header's `git-refs-toggle`); off at first.
    pub(super) open: bool,
    dialog: Option<Dialog>,
    /// The status line while a write runs.
    status: Option<String>,
    notice: Option<String>,
    /// The branch a refused switch offers to stash and switch to.
    stash_switch: Option<String>,
}

impl Refs {
    /// Another repo or folder: a form or confirm for the old one goes.
    pub fn reset(&mut self) {
        self.dialog = None;
        self.stash_switch = None;
    }

    /// A form or confirm is open.
    pub fn dialog_open(&self) -> bool {
        self.dialog.is_some()
    }

    /// The notice shown, if any.
    pub fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }

    /// The title of the confirm open, if one is.
    pub fn confirm_title(&self) -> Option<&str> {
        match &self.dialog {
            Some(Dialog::Confirm(c)) => Some(&c.plan.title),
            _ => None,
        }
    }

    /// The confirm's plan, if one is open.
    pub fn confirm_plan(&self) -> Option<&Plan> {
        match &self.dialog {
            Some(Dialog::Confirm(c)) => Some(&c.plan),
            _ => None,
        }
    }
}

impl ProjectGit {
    /// No write, status read or dialog is in the way.
    fn ref_idle(&self) -> bool {
        !self.busy && self.pending.is_none() && self.refs.dialog.is_none()
    }

    /// The directory, the context and the branch rows, once read.
    fn ref_ctx(&self) -> Option<(String, RefCtx)> {
        let Some(Repo::Live { dir, view, .. }) = &self.state else {
            return None;
        };
        let ctx = ref_ctx_of(
            &self.refs.data.worktrees,
            dir,
            &view.status,
            view.operation.as_deref(),
            true,
        );
        Some((dir.clone(), ctx))
    }
}

impl Main {
    /// The Refs state of `project`'s tab.
    pub fn refs_of(&self, project: i64) -> Option<&Refs> {
        Some(&self.git.projects.get(&project)?.refs)
    }

    fn open_ref_confirm(
        &mut self,
        project: i64,
        plan: Plan,
        then: Job,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = self.git.projects.get_mut(&project) else {
            return;
        };
        p.alert = None;
        p.refs.notice = None;
        p.refs.dialog = Some(Dialog::Confirm(Confirm { plan, then }));
        if let Some(f) = &self.git.focus {
            window.focus(f, cx);
        }
        cx.notify();
    }

    /// Runs `job` off the UI thread, then reads the tab again whatever
    /// happened (never retried). Needs no other write, status read or dialog.
    fn start_ref_job(
        &mut self,
        project: i64,
        job: Job,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = self.git.projects.get_mut(&project) else {
            return;
        };
        if p.busy || p.pending.is_some() {
            return;
        }
        let Some((dir, _)) = p.ref_ctx() else {
            return;
        };
        p.busy = true;
        p.alert = None;
        p.refs.notice = None;
        p.refs.stash_switch = None;
        p.refs.dialog = None;
        p.refs.status = Some(busy_text(&job));
        let task = cx.background_executor().spawn({
            let (dir, job) = (dir.clone(), job.clone());
            async move { run_job(&dir, &job) }
        });
        cx.spawn_in(window, async move |this, cx| {
            let done = task.await;
            this.update_in(cx, |this, window, cx| {
                this.finish_ref_job(project, job, dir, done, window, cx);
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn finish_ref_job(
        &mut self,
        project: i64,
        job: Job,
        dir: String,
        done: Result<Done, RefErr>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut force: Option<(Plan, Job)> = None;
        if let Some(p) = self.git.projects.get_mut(&project) {
            p.busy = false;
            p.refs.status = None;
            let prefix = failure_prefix(&job, &dir);
            match done {
                Ok(Done::Notice(n)) => p.refs.notice = n,
                Ok(Done::Deleted(o)) => {
                    if let Job::Delete { name, force: asked } = &job
                        && !o.deleted
                    {
                        if asked.is_none() {
                            let branch = p
                                .view()
                                .map(|(_, v)| v.status.branch.clone())
                                .unwrap_or_default();
                            force = Some((
                                force_delete_plan(name, &o, &dir, &branch),
                                Job::Delete {
                                    name: name.clone(),
                                    force: Some(o.hash.clone()),
                                },
                            ));
                        } else {
                            let more = o.refusal.map(|r| format!("\n{r}")).unwrap_or_default();
                            p.alert = Some((prefix, format!("{name} was not deleted.{more}")));
                        }
                    }
                }
                Err(e) => {
                    if let Job::Switch { name, stash: false } = &job
                        && offers_stash_switch(&e)
                    {
                        p.refs.stash_switch = Some(name.clone());
                    }
                    p.alert = Some((prefix, message_of(e)));
                }
            }
        }
        if let Some((plan, then)) = force {
            self.open_ref_confirm(project, plan, then, window, cx);
        }
        self.load_git(window, cx);
        cx.notify();
    }

    /// Switch to `name`; asks first from the main checkout or a detached HEAD.
    fn ref_switch(
        &mut self,
        project: i64,
        name: String,
        stash: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = self.git.projects.get(&project) else {
            return;
        };
        if !p.ref_idle() {
            return;
        }
        let Some((dir, ctx)) = p.ref_ctx() else {
            return;
        };
        let info = SwitchInfo {
            is_main: ctx.is_main,
            linked: ctx.linked,
            detached: ctx.detached,
        };
        let job = Job::Switch {
            name: name.clone(),
            stash,
        };
        match switch_plan(&name, info, stash, &dir, &ctx.branch) {
            Some(plan) => self.open_ref_confirm(project, plan, job, window, cx),
            None => self.start_ref_job(project, job, window, cx),
        }
    }

    /// Delete asks first, always.
    fn ref_delete(
        &mut self,
        project: i64,
        b: &GitBranch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = self.git.projects.get(&project) else {
            return;
        };
        if !p.ref_idle() {
            return;
        }
        let Some((dir, ctx)) = p.ref_ctx() else {
            return;
        };
        let plan = delete_branch_plan(&b.name, &b.hash, &dir, &ctx.branch);
        let job = Job::Delete {
            name: b.name.clone(),
            force: None,
        };
        self.open_ref_confirm(project, plan, job, window, cx);
    }

    /// Apply or pop read the worktree fresh and ask unless it is known clean;
    /// drop always asks. A yes is what lets core run it (`confirmed`).
    fn ref_entry(
        &mut self,
        project: i64,
        op: StashOp,
        stash: GitStash,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = self.git.projects.get(&project) else {
            return;
        };
        if !p.ref_idle() {
            return;
        }
        let Some((dir, ctx)) = p.ref_ctx() else {
            return;
        };
        if op == StashOp::Drop {
            let plan = drop_plan(&stash, &dir, &ctx.branch);
            let job = Job::Entry {
                op,
                stash,
                confirmed: true,
            };
            self.open_ref_confirm(project, plan, job, window, cx);
            return;
        }
        // The tab's view can be stale: decide from a read made now; a failed
        // read is "not known" and asks.
        let read = cx.background_executor().spawn({
            let dir = dir.clone();
            async move { view_of(&dir).map(|v| !v.files.is_empty()) }
        });
        cx.spawn_in(window, async move |this, cx| {
            let dirty = read.await;
            this.update_in(cx, |this, window, cx| {
                let idle = this
                    .git
                    .projects
                    .get(&project)
                    // Another repo since the click: the read is not its.
                    .is_some_and(|p| {
                        p.ref_idle() && p.view().is_some_and(|(d, _)| d == dir.as_str())
                    });
                if !idle {
                    return;
                }
                if dirty == Some(false) {
                    let job = Job::Entry {
                        op,
                        stash,
                        confirmed: false,
                    };
                    this.start_ref_job(project, job, window, cx);
                    return;
                }
                let plan = if op == StashOp::Pop {
                    pop_plan(&stash, dirty, &dir, &ctx.branch)
                } else {
                    apply_plan(&stash, dirty, &dir, &ctx.branch)
                };
                let job = Job::Entry {
                    op,
                    stash,
                    confirmed: true,
                };
                this.open_ref_confirm(project, plan, job, window, cx);
            })
            .ok();
        })
        .detach();
    }

    /// The confirm's answer: a yes runs the job it was raised for.
    fn answer_ref_confirm(
        &mut self,
        project: i64,
        ok: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = self.git.projects.get_mut(&project) else {
            return;
        };
        let Some(Dialog::Confirm(c)) = p.refs.dialog.take() else {
            return;
        };
        if ok {
            self.start_ref_job(project, c.then, window, cx);
        }
        cx.notify();
    }

    /// Opens the branch or stash form with its text field focused.
    fn open_ref_form(
        &mut self,
        project: i64,
        kind: FormKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = self.git.projects.get(&project) else {
            return;
        };
        if !p.ref_idle() {
            return;
        }
        let Some((_, ctx)) = p.ref_ctx() else {
            return;
        };
        let existing: Vec<String> = p
            .refs
            .data
            .branches
            .iter()
            .filter(|b| b.kind == GitBranchKind::Local)
            .map(|b| b.name.clone())
            .collect();
        let (title, note, value, placeholder) = match &kind {
            FormKind::Create { from_remote } => {
                let src = from_remote
                    .clone()
                    .map_or(NewBranchSource::Head, NewBranchSource::Remote);
                let from = match &src {
                    NewBranchSource::Head if ctx.detached => {
                        format!("From HEAD, detached at {}.", ctx.branch)
                    }
                    NewBranchSource::Head => format!("From the tip of {}.", ctx.branch),
                    NewBranchSource::Remote(n) => format!("From {n}."),
                };
                (
                    new_branch_title(&src, &ctx),
                    from,
                    String::new(),
                    "new-branch",
                )
            }
            FormKind::Rename { name, current } => (
                format!("Rename branch {name}"),
                if *current {
                    "Renaming the branch checked out here.".to_string()
                } else {
                    String::new()
                },
                name.clone(),
                "",
            ),
            FormKind::Stash => (
                format!("Stash changes in {}", ctx.branch),
                "Stashes are shared by all worktrees. This stashes the changes of this worktree."
                    .to_string(),
                String::new(),
                "message (optional)",
            ),
        };
        let src = match &kind {
            FormKind::Create { from_remote } => Some(
                from_remote
                    .clone()
                    .map_or(NewBranchSource::Head, NewBranchSource::Remote),
            ),
            _ => None,
        };
        let switch_off = src.as_ref().and_then(|_| switch_to_it_reason(&ctx));
        let switch = src.as_ref().is_some_and(|s| default_switch(s, &ctx));
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(placeholder)
                .default_value(value.clone())
        });
        input.update(cx, |s, cx| {
            s.focus(window, cx);
            s.set_selected_range(0..value.len(), cx);
        });
        let sub = cx.subscribe_in(
            &input,
            window,
            move |this, _, e: &InputEvent, window, cx| match e {
                InputEvent::PressEnter { .. } => this.submit_ref_form(project, window, cx),
                InputEvent::Change => cx.notify(),
                _ => {}
            },
        );
        if let Some(p) = self.git.projects.get_mut(&project) {
            p.alert = None;
            p.refs.notice = None;
            p.refs.dialog = Some(Dialog::Form(Form {
                kind,
                title,
                note,
                input,
                _sub: sub,
                switch,
                switch_off,
                untracked: false,
                existing,
            }));
        }
        cx.notify();
    }

    fn close_ref_form(&mut self, project: i64, cx: &mut Context<Self>) {
        if let Some(p) = self.git.projects.get_mut(&project)
            && matches!(p.refs.dialog, Some(Dialog::Form(_)))
        {
            p.refs.dialog = None;
            cx.notify();
        }
    }

    /// Flips the form's "Switch to it" or "Include untracked" box.
    fn toggle_ref_form(&mut self, project: i64, untracked: bool, cx: &mut Context<Self>) {
        if let Some(p) = self.git.projects.get_mut(&project)
            && let Some(Dialog::Form(f)) = &mut p.refs.dialog
        {
            if untracked {
                f.untracked = !f.untracked;
            } else if f.switch_off.is_none() {
                f.switch = !f.switch;
            }
            cx.notify();
        }
    }

    /// The form's problem with what is typed, `None` when it can be sent.
    fn form_state(f: &Form, text: &str) -> (Option<String>, bool) {
        match &f.kind {
            FormKind::Stash => (stash_message_problem(text), true),
            FormKind::Create { .. } => (
                branch_name_problem(text, &f.existing, None),
                !text.trim().is_empty(),
            ),
            FormKind::Rename { name, .. } => (
                branch_name_problem(text, &f.existing, Some(name)),
                !text.trim().is_empty(),
            ),
        }
    }

    /// Enter or the submit button: sends what the form holds when it is fine.
    fn submit_ref_form(&mut self, project: i64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.git.projects.get(&project) else {
            return;
        };
        if p.busy || p.pending.is_some() {
            return;
        }
        let Some(Dialog::Form(f)) = &p.refs.dialog else {
            return;
        };
        let Some((dir, ctx)) = p.ref_ctx() else {
            return;
        };
        let text = f.input.read(cx).value().to_string();
        let (problem, ready) = Self::form_state(f, &text);
        if problem.is_some() || !ready {
            return;
        }
        let name = text.trim().to_string();
        let job = match &f.kind {
            FormKind::Create { from_remote } => Job::Create {
                name,
                from_remote: from_remote.clone(),
                switch: f.switch && f.switch_off.is_none(),
            },
            FormKind::Rename { name: old, .. } => Job::Rename {
                name: old.clone(),
                to: name,
            },
            FormKind::Stash => Job::Push {
                message: check_stash_message(&text).ok().flatten(),
                untracked: f.untracked,
            },
        };
        if let Some(p) = self.git.projects.get_mut(&project) {
            p.refs.dialog = None;
        }
        if let Job::Create {
            name, switch: true, ..
        } = &job
        {
            let info = SwitchInfo {
                is_main: ctx.is_main,
                linked: ctx.linked,
                detached: ctx.detached,
            };
            if let Some(plan) = create_switch_plan(name, info, &dir, &ctx.branch) {
                self.open_ref_confirm(project, plan, job, window, cx);
                return;
            }
        }
        self.start_ref_job(project, job, window, cx);
    }

    fn dismiss_ref_notice(&mut self, project: i64, cx: &mut Context<Self>) {
        if let Some(p) = self.git.projects.get_mut(&project) {
            p.refs.notice = None;
            cx.notify();
        }
    }
}

// ---- rendering ----

/// A handler that runs `f` on `Main`.
fn on(
    main: &WeakEntity<Main>,
    f: impl Fn(&mut Main, &mut Window, &mut Context<Main>) + 'static,
) -> Handler {
    let main = main.clone();
    Box::new(move |window, cx| {
        main.update(cx, |m, cx| f(m, window, cx)).ok();
    })
}

/// A ref control: off with its reason in the label when `reason` is set.
fn control(
    id: String,
    label: String,
    text: &str,
    danger: bool,
    reason: Option<String>,
    handler: Handler,
    cx: &App,
) -> AnyElement {
    match reason {
        Some(r) => button_tip(id, format!("{label}: {r}"), text, danger, None, true, cx),
        None => button_tip(id, label, text, danger, Some(handler), true, cx),
    }
}

/// `.badge`: a small pill, `--muted` on a `--border` edge.
fn badge(text: &str, cx: &App) -> AnyElement {
    let pal = crate::theme::palette(cx);
    div()
        .flex_none()
        .px(px(6.))
        .rounded(crate::theme::tokens::RADIUS_PILL)
        .border_1()
        .border_color(pal.border)
        .text_size(px(11.2))
        .text_color(pal.muted)
        .child(text.to_string())
        .into_any_element()
}

/// `.git-side-headbar` / `button.git-side-head`: a 600-weight title over a
/// hairline, .45rem .6rem, its actions at the end.
fn heading(id: &str, title: String, actions: Option<AnyElement>, cx: &App) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap_2()
        .px(px(9.6))
        .py(px(7.2))
        .border_b_1()
        .border_color(crate::theme::palette(cx).hairline)
        .child(
            tagged(id.to_string(), title.clone())
                .role(Role::Heading)
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(title),
        )
        .children(actions)
        .into_any_element()
}

fn muted_line(text: String, cx: &App) -> AnyElement {
    div()
        .text_color(cx.theme().muted_foreground)
        .child(text)
        .into_any_element()
}

/// The ahead / behind of a branch against its upstream, as `↑1 ↓2`.
fn track_text(b: &GitBranch) -> String {
    if b.upstream_gone {
        return "upstream gone".into();
    }
    let mut out = String::new();
    if let Some(a) = b.ahead.filter(|a| *a > 0) {
        out.push_str(&format!("↑{a}"));
    }
    if let Some(d) = b.behind.filter(|d| *d > 0) {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(&format!("↓{d}"));
    }
    out
}

/// The panel's rows the list keys move through, in the order they are drawn:
/// local branches, remote ones, stashes, then the worktrees
/// (`nav::branch_key` / `stash_key` / `worktree_key`).
pub(super) fn ref_items(p: &ProjectGit) -> Vec<String> {
    let data = &p.refs.data;
    let mut out: Vec<String> = Vec::new();
    for kind in [GitBranchKind::Local, GitBranchKind::Remote] {
        out.extend(
            data.branches
                .iter()
                .filter(|b| b.kind == kind)
                .map(|b| nav::branch_key(&b.name)),
        );
    }
    out.extend(data.stashes.iter().map(|s| nav::stash_key(s.index)));
    out.extend(
        super::status::order_worktrees(&data.worktrees)
            .into_iter()
            .map(|w| nav::worktree_key(&w.path)),
    );
    out
}

/// The Refs panel and the dialog over the screen (a form or a confirm).
pub(super) fn render(
    main: &WeakEntity<Main>,
    project: i64,
    p: &ProjectGit,
    focus: Option<&FocusHandle>,
    cx: &App,
) -> Option<(AnyElement, Option<AnyElement>)> {
    if !p.refs.open {
        return None;
    }
    let (_, ctx) = p.ref_ctx()?;
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    let data = &p.refs.data;
    let unborn = is_unborn(Some(&data.branches), &ctx);
    // Why every write control is off right now (busy, a dialog), else none.
    let off = write_off_reason(
        &ctx,
        p.busy || p.pending.is_some() || p.refs.dialog.is_some(),
    );
    let mut panel = tagged("git-refs".to_string(), "Refs")
        .role(Role::Group)
        .w(px(360.))
        .flex_none()
        .min_h(px(0.))
        .track_scroll(&p.refs_scroll)
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap_2()
        // `.git-side`: a `--surface` card with a `--hairline` border at
        // `--r-md`, .85rem text. (360px, not the web's 19rem: the row actions
        // sit inline here where the web has a row menu.)
        .bg(crate::theme::palette(cx).surface)
        .border_1()
        .border_color(crate::theme::palette(cx).hairline)
        .rounded(crate::theme::tokens::RADIUS_MD)
        .text_size(crate::theme::tokens::TEXT_SM);

    if let Some(s) = &p.refs.status {
        panel = panel.child(
            tagged("git-refs-status".to_string(), s.clone())
                .role(Role::Label)
                .text_color(muted)
                .child(s.clone()),
        );
    }
    if let Some(name) = p.refs.stash_switch.clone().filter(|_| p.alert.is_some()) {
        let label = format!("Stash and switch to {name}");
        panel = panel.child(control(
            "git-ref-stash-switch".into(),
            label.clone(),
            "Stash and switch",
            false,
            off.clone(),
            on(main, move |m, w, cx| {
                m.ref_stash_switch(project, name.clone(), w, cx)
            }),
            cx,
        ));
    }
    if let Some(n) = &p.refs.notice {
        panel = panel.child(
            tagged("git-notice".to_string(), n.clone())
                .role(Role::Label)
                .flex()
                .gap_2()
                .items_start()
                .child(div().flex_1().min_w(px(0.)).child(n.clone()))
                .child(button(
                    "git-notice-close".into(),
                    "Dismiss".into(),
                    "×",
                    false,
                    Some(on(main, move |m, _, cx| m.dismiss_ref_notice(project, cx))),
                    cx,
                )),
        );
    }

    // Branches.
    let local: Vec<&GitBranch> = data
        .branches
        .iter()
        .filter(|b| b.kind == GitBranchKind::Local)
        .collect();
    let remote: Vec<&GitBranch> = data
        .branches
        .iter()
        .filter(|b| b.kind == GitBranchKind::Remote)
        .collect();
    let new_branch = control(
        "git-branch-new".into(),
        ref_label(RefVerb::NewBranch, "", &ctx),
        "+",
        false,
        off.clone().or_else(|| new_branch_reason(unborn)),
        on(main, move |m, w, cx| {
            m.open_ref_form(project, FormKind::Create { from_remote: None }, w, cx)
        }),
        cx,
    );
    panel = panel
        .child(heading(
            "git-refs-branches",
            format!("Branches ({})", data.branches.len()),
            Some(new_branch),
            cx,
        ))
        .child(muted_line(branch_target_line(&ctx), cx));
    if ctx.detached {
        panel = panel.child(muted_line(
            format!("HEAD is detached at {}", ctx.branch),
            cx,
        ));
    }
    if data.branches.is_empty() {
        panel = panel.child(muted_line("No branches yet.".into(), cx));
    }
    for b in local {
        let r_switch = off.clone().or_else(|| switch_reason(&ctx, b));
        let r_rename = off.clone().or_else(|| rename_reason(b));
        let r_delete = off.clone().or_else(|| delete_reason(b));
        let mut label = b.name.clone();
        if b.is_head {
            label.push_str(" (current)");
        }
        let held = held_elsewhere(b).map(String::from);
        let track = track_text(b);
        let (name_s, name_r, name_d) = (b.name.clone(), b.name.clone(), b.clone());
        let (cur, was_head) = (b.name.clone(), b.is_head);
        let key = nav::branch_key(&b.name);
        let at = p.nav.is(&Cur::Ref(key.clone()));
        let point = main.clone();
        panel = panel.child(
            tagged(format!("git-branch-row-{}", b.name), label)
                .role(Role::Row)
                .relative()
                .flex()
                .flex_col()
                .when(at, |d| d.shadow(vec![nav::ring(cx)]))
                .on_click(move |_, _, cx| {
                    point
                        .update(cx, |m, _| {
                            m.set_git_cursor(project, Some(Cur::Ref(key.clone())), false)
                        })
                        .ok();
                })
                .children(at.then(|| nav::reveal(&p.nav, &p.refs_scroll)))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .truncate()
                                .when(b.is_head, |d| d.font_weight(gpui::FontWeight::BOLD))
                                .child(b.name.clone()),
                        )
                        .when(b.is_head, |d| d.child(badge("current", cx)))
                        .when(held.is_some(), |d| d.child(badge("in worktree", cx)))
                        .when(b.merged == Some(true) && !b.is_head, |d| {
                            d.child(badge("merged", cx))
                        })
                        .when(!track.is_empty(), |d| {
                            d.child(div().flex_none().text_color(muted).child(track.clone()))
                        }),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .truncate()
                                .text_color(muted)
                                .child(b.subject.clone()),
                        )
                        .child(control(
                            format!("git-branch-switch-{}", b.name),
                            ref_label(RefVerb::Switch, &b.name, &ctx),
                            "→",
                            false,
                            r_switch,
                            on(main, move |m, w, cx| {
                                m.ref_switch(project, name_s.clone(), false, w, cx)
                            }),
                            cx,
                        ))
                        .child(control(
                            format!("git-branch-rename-{}", b.name),
                            ref_label(RefVerb::Rename, &b.name, &ctx),
                            "✎",
                            false,
                            r_rename,
                            on(main, move |m, w, cx| {
                                let kind = FormKind::Rename {
                                    name: name_r.clone(),
                                    current: was_head,
                                };
                                m.open_ref_form(project, kind, w, cx)
                            }),
                            cx,
                        ))
                        .child(control(
                            format!("git-branch-delete-{}", cur),
                            ref_label(RefVerb::Delete, &b.name, &ctx),
                            "✕",
                            true,
                            r_delete,
                            on(main, move |m, w, cx| m.ref_delete(project, &name_d, w, cx)),
                            cx,
                        )),
                ),
        );
    }
    for b in remote {
        let name = b.name.clone();
        let key = nav::branch_key(&b.name);
        let at = p.nav.is(&Cur::Ref(key.clone()));
        let point = main.clone();
        panel = panel.child(
            tagged(format!("git-branch-row-{}", b.name), b.name.clone())
                .role(Role::Row)
                .relative()
                .flex()
                .items_center()
                .gap_1()
                .when(at, |d| d.shadow(vec![nav::ring(cx)]))
                .on_click(move |_, _, cx| {
                    point
                        .update(cx, |m, _| {
                            m.set_git_cursor(project, Some(Cur::Ref(key.clone())), false)
                        })
                        .ok();
                })
                .children(at.then(|| nav::reveal(&p.nav, &p.refs_scroll)))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .truncate()
                        .text_color(muted)
                        .child(b.name.clone()),
                )
                .child(control(
                    format!("git-branch-from-remote-{}", b.name),
                    ref_label(RefVerb::BranchFromRemote, &b.name, &ctx),
                    "+",
                    false,
                    off.clone().or_else(|| new_branch_reason(unborn)),
                    on(main, move |m, w, cx| {
                        let kind = FormKind::Create {
                            from_remote: Some(name.clone()),
                        };
                        m.open_ref_form(project, kind, w, cx)
                    }),
                    cx,
                )),
        );
    }

    // Stashes.
    let push = control(
        "git-stash-push".into(),
        ref_label(RefVerb::Stash, "", &ctx),
        "+",
        false,
        off.clone().or_else(|| stash_push_reason(&ctx, unborn)),
        on(main, move |m, w, cx| {
            m.open_ref_form(project, FormKind::Stash, w, cx)
        }),
        cx,
    );
    panel = panel
        .child(heading(
            "git-refs-stashes",
            format!("Stashes ({})", data.stashes.len()),
            Some(push),
            cx,
        ))
        .child(muted_line(stash_target_line(&ctx), cx));
    if data.stashes.is_empty() {
        panel = panel.child(muted_line("No stashes".into(), cx));
    }
    let r_apply = off.clone().or_else(|| stash_apply_reason(&ctx));
    for s in &data.stashes {
        let text = if s.message.trim().is_empty() {
            "(no message)".to_string()
        } else {
            s.message.clone()
        };
        let one = |op: StashOp, verb: RefVerb, glyph: &str, word: &str, reason: Option<String>| {
            let stash = s.clone();
            control(
                format!("git-stash-{word}-{}", s.index),
                ref_label(verb, &s.name, &ctx),
                glyph,
                op == StashOp::Drop,
                reason,
                on(main, move |m, w, cx| {
                    m.ref_entry(project, op, stash.clone(), w, cx)
                }),
                cx,
            )
        };
        let key = nav::stash_key(s.index);
        let at = p.nav.is(&Cur::Ref(key.clone()));
        let point = main.clone();
        panel = panel.child(
            tagged(
                format!("git-stash-row-{}", s.index),
                format!("{} {text}", s.name),
            )
            .role(Role::Row)
            .relative()
            .flex()
            .flex_col()
            .when(at, |d| d.shadow(vec![nav::ring(cx)]))
            .on_click(move |_, _, cx| {
                point
                    .update(cx, |m, _| {
                        m.set_git_cursor(project, Some(Cur::Ref(key.clone())), false)
                    })
                    .ok();
            })
            .children(at.then(|| nav::reveal(&p.nav, &p.refs_scroll)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .flex_none()
                            .font_weight(gpui::FontWeight::BOLD)
                            .child(s.name.clone()),
                    )
                    .child(div().flex_1().min_w(px(0.)).truncate().child(text.clone()))
                    .when_some(s.branch.clone(), |d, b| {
                        d.child(div().flex_none().text_color(muted).child(b))
                    }),
            )
            .child(
                div()
                    .flex()
                    .gap_1()
                    .child(one(
                        StashOp::Apply,
                        RefVerb::Apply,
                        "↧",
                        "apply",
                        r_apply.clone(),
                    ))
                    .child(one(StashOp::Pop, RefVerb::Pop, "⤒", "pop", r_apply.clone()))
                    .child(one(StashOp::Drop, RefVerb::Drop, "✕", "drop", off.clone())),
            ),
        );
    }

    // Worktrees: the selector (`worktreeRow`). The per-worktree changed /
    // ahead / behind details are not ported.
    let ordered = super::status::order_worktrees(&data.worktrees);
    let active = super::status::active_worktree_path(&data.worktrees, p.worktree.as_deref());
    panel = panel.child(heading(
        "git-refs-worktrees",
        format!("Worktrees ({})", ordered.len()),
        None,
        cx,
    ));
    for w in ordered {
        let name = super::status::worktree_label(w);
        let reason = super::status::worktree_disabled_reason(w);
        let selected = active.as_deref() == Some(w.path.as_str());
        let mut marks: Vec<&str> = Vec::new();
        if w.is_main {
            marks.push("main");
        }
        if w.is_current {
            marks.push("current");
        }
        if w.detached {
            marks.push("detached");
        }
        if w.locked {
            marks.push("locked");
        }
        if w.prunable {
            marks.push("prunable");
        }
        if w.bare {
            marks.push("bare");
        }
        let mut label = format!("{name} {} {}", marks.join(" "), w.path);
        if selected {
            label.push_str(" (selected)");
        }
        if reason.is_some() {
            label.push_str(" (unavailable)");
        }
        let pick = reason.is_none().then(|| {
            let (main, path) = (main.clone(), w.path.clone());
            move |_: &gpui::ClickEvent, window: &mut Window, cx: &mut App| {
                let path = path.clone();
                main.update(cx, |m, cx| {
                    m.set_git_cursor(project, Some(Cur::Ref(nav::worktree_key(&path))), false);
                    m.pick_worktree(project, path, window, cx)
                })
                .ok();
            }
        });
        let at = p.nav.is(&Cur::Ref(nav::worktree_key(&w.path)));
        let pal = crate::theme::palette(cx);
        let hover = pal.surface_hover;
        panel = panel.child(
            tagged(format!("git-worktree-row-{}", w.path), label)
                .role(Role::Row)
                .relative()
                .flex()
                .flex_col()
                .when(selected, |d| d.bg(pal.surface_raised))
                .when(at, |d| d.shadow(vec![nav::ring(cx)]))
                .children(at.then(|| nav::reveal(&p.nav, &p.refs_scroll)))
                .when(pick.is_none(), |d| d.opacity(0.6))
                .when_some(pick, |d, f| {
                    d.cursor_pointer().hover(move |s| s.bg(hover)).on_click(f)
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(
                            div()
                                .flex_none()
                                .font_weight(gpui::FontWeight::BOLD)
                                .child(name),
                        )
                        .children(marks.iter().map(|m| badge(m, cx))),
                )
                .child(div().truncate().text_color(muted).child(w.path.clone()))
                .children(reason.map(|r| div().text_color(muted).child(r))),
        );
    }

    let dialog = match &p.refs.dialog {
        Some(Dialog::Form(f)) => Some(form_dialog(main, project, f, &ctx, cx)),
        Some(Dialog::Confirm(c)) => Some(confirm_dialog(main, project, &c.plan, focus, cx)),
        None => None,
    };
    Some((panel.into_any_element(), dialog))
}

impl Main {
    /// The alert's "Stash and switch" button.
    fn ref_stash_switch(
        &mut self,
        project: i64,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ref_switch(project, name, true, window, cx);
    }
}

/// The scrim over the screen every dialog sits in.
fn scrim(id: &'static str) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .bg(gpui::black().opacity(0.4))
}

/// The web's `GitFormDialog`: title, where, a note, the text field, the
/// problem with what is typed, the boxes, Cancel and the submit button.
fn form_dialog(
    main: &WeakEntity<Main>,
    project: i64,
    f: &Form,
    ctx: &RefCtx,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let text = f.input.read(cx).value().to_string();
    let (problem, ready) = Main::form_state(f, &text);
    let off = problem.is_some() || !ready;
    let (field, submit_text) = match &f.kind {
        FormKind::Stash => ("Message (optional)", "Stash changes"),
        FormKind::Rename { .. } => ("New name", "Rename"),
        FormKind::Create { .. } if f.switch && f.switch_off.is_none() => {
            ("Branch name", "Create and switch")
        }
        FormKind::Create { .. } => ("Branch name", "Create branch"),
    };
    let check = |id: &str, label: &str, on_: bool, reason: Option<String>, untracked: bool| {
        let main = main.clone();
        let text = format!("{} {label}", if on_ { "☑" } else { "☐" });
        let el = tagged(
            id.to_string(),
            format!(
                "{label} ({}){}",
                if on_ { "on" } else { "off" },
                reason
                    .as_ref()
                    .map(|r| format!(": {r}"))
                    .unwrap_or_default()
            ),
        )
        .flex_none()
        .child(text);
        if reason.is_some() {
            el.text_color(theme.muted_foreground).into_any_element()
        } else {
            el.cursor_pointer()
                .on_click(move |_, _, cx| {
                    main.update(cx, |m, cx| m.toggle_ref_form(project, untracked, cx))
                        .ok();
                })
                .into_any_element()
        }
    };
    let (esc, cancel, submit, scrim_main) =
        (main.clone(), main.clone(), main.clone(), main.clone());
    let boxed = tagged("git-form".to_string(), f.title.clone())
        .role(Role::Group)
        .key_context("GitRefForm")
        // Escape reaches here before the focused field swallows it.
        .capture_action(move |_: &Escape, _, cx| {
            esc.update(cx, |m, cx| m.close_ref_form(project, cx)).ok();
            cx.stop_propagation();
        })
        .w(px(440.))
        .p_4()
        .flex()
        .flex_col()
        .gap_2()
        .bg(theme.background)
        .border_1()
        .border_color(theme.border)
        .rounded(theme.radius)
        // A click inside is not the scrim's.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(
            div()
                .font_weight(gpui::FontWeight::BOLD)
                .child(f.title.clone()),
        )
        .child(format!(
            "In worktree {} on branch {}",
            ctx.worktree.as_deref().unwrap_or("an unknown worktree"),
            ctx.branch
        ))
        .when(!f.note.is_empty(), |d| {
            d.child(muted_line(f.note.clone(), cx))
        })
        .child(div().child(field.to_string()))
        .child(
            tagged("git-form-input".to_string(), field)
                .role(Role::Group)
                .child(Input::new(&f.input).aria_label(field.to_string())),
        )
        .children(problem.map(|m| {
            tagged("git-form-problem".to_string(), m.clone())
                .role(Role::Label)
                .text_color(theme.danger)
                .child(m)
        }))
        .when(f.kind == FormKind::Stash, |d| {
            d.child(check(
                "git-form-untracked",
                "Include untracked files",
                f.untracked,
                None,
                true,
            ))
        })
        .when(matches!(f.kind, FormKind::Create { .. }), |d| {
            d.child(check(
                "git-form-switch",
                "Switch to it",
                f.switch && f.switch_off.is_none(),
                f.switch_off.clone(),
                false,
            ))
        })
        .child(
            div()
                .flex()
                .justify_end()
                .gap_2()
                .child(button(
                    "git-form-cancel".into(),
                    "Cancel".into(),
                    "Cancel",
                    false,
                    Some(Box::new(move |_, cx| {
                        cancel
                            .update(cx, |m, cx| m.close_ref_form(project, cx))
                            .ok();
                    })),
                    cx,
                ))
                .child(button(
                    "git-form-submit".into(),
                    submit_text.into(),
                    submit_text,
                    false,
                    (!off).then(|| -> Handler {
                        Box::new(move |window, cx| {
                            submit
                                .update(cx, |m, cx| m.submit_ref_form(project, window, cx))
                                .ok();
                        })
                    }),
                    cx,
                )),
        );
    scrim("git-form-scrim")
        .on_mouse_down(MouseButton::Left, move |_, _, cx| {
            scrim_main
                .update(cx, |m, cx| m.close_ref_form(project, cx))
                .ok();
        })
        .child(boxed)
        .into_any_element()
}

/// The web's `GitConfirmDialog` for a ref write: title, where, the list, the
/// consequences, the irreversible line, Cancel and the confirm button. Cancel,
/// Escape and the scrim say no.
fn confirm_dialog(
    main: &WeakEntity<Main>,
    project: i64,
    plan: &Plan,
    focus: Option<&FocusHandle>,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let (no, yes, esc, scrim_main) = (main.clone(), main.clone(), main.clone(), main.clone());
    let mut list = div()
        .flex()
        .flex_col()
        .when(plan.mono, |d| d.font_family(theme.mono_font_family.clone()));
    for item in &plan.listed {
        list = list.child(item.clone());
    }
    if let Some(more) = &plan.more {
        list = list.child(div().text_color(theme.muted_foreground).child(more.clone()));
    }
    let boxed = tagged("git-ref-confirm".to_string(), plan.title.clone())
        .role(Role::Group)
        .w(px(440.))
        .p_4()
        .flex()
        .flex_col()
        .gap_2()
        .bg(theme.background)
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
        .child(
            div()
                .text_color(theme.muted_foreground)
                .child(plan.list_label.clone()),
        )
        .child(list)
        .children(plan.consequences.iter().map(|c| div().child(c.clone())))
        .when(!plan.irreversible.is_empty(), |d| {
            d.child(
                div()
                    .text_color(theme.danger)
                    .child(plan.irreversible.clone()),
            )
        })
        .child(
            div()
                .flex()
                .justify_end()
                .gap_2()
                .child(button(
                    "git-ref-confirm-cancel".into(),
                    "Cancel".into(),
                    "Cancel",
                    false,
                    Some(Box::new(move |window, cx| {
                        no.update(cx, |m, cx| m.answer_ref_confirm(project, false, window, cx))
                            .ok();
                    })),
                    cx,
                ))
                .child(button(
                    "git-ref-confirm-confirm".into(),
                    plan.confirm_label.clone(),
                    &plan.confirm_label,
                    true,
                    Some(Box::new(move |window, cx| {
                        yes.update(cx, |m, cx| m.answer_ref_confirm(project, true, window, cx))
                            .ok();
                    })),
                    cx,
                )),
        );
    scrim("git-ref-confirm-scrim")
        .when_some(focus, |d, f| d.track_focus(f))
        .on_key_down(move |e: &KeyDownEvent, window, cx| {
            if e.keystroke.key == "escape" {
                esc.update(cx, |m, cx| m.answer_ref_confirm(project, false, window, cx))
                    .ok();
            }
        })
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            scrim_main
                .update(cx, |m, cx| m.answer_ref_confirm(project, false, window, cx))
                .ok();
        })
        .child(boxed)
        .into_any_element()
}
