//! The pure rules of the Git tab's working tree (task 2928), ported from the
//! web: which section a porcelain-v2 entry belongs to, its badge and word
//! (`gitWorktree.ts`), the repo picker (`gitRepos.ts`), a section header's
//! bulk target (`bulkAction`) and the discard dialog's text (`discardPlan`
//! in `gitActions.ts`). No GPUI; covered by `tests/git.rs`.

use naru::core::{GitFile, GitRepo, GitWorktree};

/// The folder's own repo, as `discover_repos` names it.
pub const ROOT_REPO: &str = ".";

/// Paths the discard dialog lists before "and N more".
pub const PLAN_LIST_MAX: usize = 10;

/// The "?" sheet's rows (`GIT_KEYS` in `gitSearch.ts`), in the web's words:
/// only the rows the desktop honours. The two Refs panel rows are the web's
/// with the parts the desktop has no counterpart for cut (the branch filter,
/// a branch scoping History, a stash opening; docs/desktop.md, Git, Not
/// ported).
pub const GIT_KEYS: [(&str, &str); 10] = [
    (
        "↑ ↓  or  k j",
        "Move through the focused list (scrolls a focused diff)",
    ),
    ("Enter", "Open the focused commit or file"),
    ("Esc  or  ←", "Back a level"),
    ("/", "Search"),
    ("[  ]", "Previous / next changed file"),
    (
        "Click  ⌘/Ctrl-click  Shift-click",
        "Working tree: select one file, toggle one, or extend a range within a section",
    ),
    (
        "Esc",
        "In a working-tree diff with selected lines: clear the selection first",
    ),
    (
        "⌘/Ctrl+Enter",
        "In the commit subject or body: commit (or amend)",
    ),
    ("?", "Show or hide these keys"),
    (
        "Refs panel: Esc",
        "In the Refs panel: Esc returns to the content",
    ),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Section {
    Conflicts,
    Staged,
    Changes,
    Untracked,
}

pub const SECTION_ORDER: [Section; 4] = [
    Section::Conflicts,
    Section::Staged,
    Section::Changes,
    Section::Untracked,
];

impl Section {
    pub fn title(self) -> &'static str {
        match self {
            Section::Conflicts => "Conflicts",
            Section::Staged => "Staged",
            Section::Changes => "Changes",
            Section::Untracked => "Untracked",
        }
    }

    /// The id word (`git-file-<key>-<path>`).
    pub fn key(self) -> &'static str {
        match self {
            Section::Conflicts => "conflicts",
            Section::Staged => "staged",
            Section::Changes => "changes",
            Section::Untracked => "untracked",
        }
    }
}

/// One row of one section: the file as seen from that section.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub section: Section,
    pub file: GitFile,
    /// X for Staged, Y for Changes, `U` for untracked, `!` for a conflict.
    pub code: char,
}

pub fn is_conflict(status: &str) -> bool {
    status.contains('U') || status == "AA" || status == "DD"
}

fn unchanged(c: Option<char>) -> bool {
    matches!(c, None | Some('.') | Some(' '))
}

/// The sections a file shows in: a conflict only in Conflicts; a file changed
/// in both the index and the working tree in both Staged and Changes.
pub fn entries_of(file: &GitFile) -> Vec<Entry> {
    let s = file.status.as_str();
    let entry = |section, code| Entry {
        section,
        file: file.clone(),
        code,
    };
    if is_conflict(s) {
        return vec![entry(Section::Conflicts, '!')];
    }
    if s == "??" {
        return vec![entry(Section::Untracked, 'U')];
    }
    let mut c = s.chars();
    let (x, y) = (c.next(), c.next());
    let mut out = Vec::new();
    if !unchanged(x) {
        out.push(entry(Section::Staged, x.unwrap_or('?')));
    }
    if !unchanged(y) {
        out.push(entry(Section::Changes, y.unwrap_or('?')));
    }
    // A pair with nothing in either column: keep the file visible.
    if out.is_empty() {
        out.push(entry(Section::Changes, '?'));
    }
    out
}

/// Every file's entries, by section, in git's order.
pub fn split_sections(files: &[GitFile]) -> Vec<(Section, Vec<Entry>)> {
    let mut out: Vec<(Section, Vec<Entry>)> =
        SECTION_ORDER.iter().map(|s| (*s, Vec::new())).collect();
    for f in files {
        for e in entries_of(f) {
            let i = SECTION_ORDER.iter().position(|s| *s == e.section).unwrap();
            out[i].1.push(e);
        }
    }
    out
}

/// The plain status word ("modified", "deleted by them", …); an unknown char
/// is shown verbatim.
pub fn status_word(e: &Entry) -> String {
    match e.section {
        Section::Untracked => "untracked".into(),
        Section::Conflicts => match e.file.status.as_str() {
            "UU" => "both modified",
            "AA" => "both added",
            "DD" => "both deleted",
            "AU" => "added by us",
            "UA" => "added by them",
            "DU" => "deleted by us",
            "UD" => "deleted by them",
            _ => "conflict",
        }
        .into(),
        _ => match e.code {
            'M' => "modified".into(),
            'A' => "added".into(),
            'D' => "deleted".into(),
            'R' => "renamed".into(),
            'C' => "copied".into(),
            'T' => "type changed".into(),
            c => c.to_string(),
        },
    }
}

/// The single-letter badge.
pub fn badge_of(e: &Entry) -> char {
    match e.section {
        Section::Untracked => 'U',
        Section::Conflicts => '!',
        _ => e.code,
    }
}

/// The tone that colours a badge (`gitWorktree.ts` `BadgeTone`): the web maps
/// each to a theme colour (`.git-wt-badge.tone-*`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BadgeTone {
    Modified,
    Added,
    Deleted,
    Renamed,
    Copied,
    Typechange,
    Untracked,
    Conflict,
    Unknown,
}

/// `badgeOf`'s tone for a row.
pub fn tone_of(e: &Entry) -> BadgeTone {
    match e.section {
        Section::Untracked => BadgeTone::Untracked,
        Section::Conflicts => BadgeTone::Conflict,
        _ => match e.code {
            'M' => BadgeTone::Modified,
            'A' => BadgeTone::Added,
            'D' => BadgeTone::Deleted,
            'R' => BadgeTone::Renamed,
            'C' => BadgeTone::Copied,
            'T' => BadgeTone::Typechange,
            _ => BadgeTone::Unknown,
        },
    }
}

/// What a row shows as its name: `orig → path` for a rename, else the path.
pub fn file_label(f: &GitFile) -> String {
    match &f.orig_path {
        Some(o) => format!("{o} → {}", f.path),
        None => f.path.clone(),
    }
}

// ---- the repo picker (gitRepos.ts) ----

/// The repo shown when nothing is picked: the folder's own repo if it is one,
/// else the first found; `None` when there are none.
pub fn default_repo(repos: &[GitRepo]) -> Option<String> {
    repos
        .iter()
        .find(|r| r.path == ROOT_REPO)
        .or(repos.first())
        .map(|r| r.path.clone())
}

/// `requested` when it is one of `repos`, else the default (a stale pick
/// falls back).
pub fn effective_repo(repos: &[GitRepo], requested: Option<&str>) -> Option<String> {
    match requested {
        Some(r) if repos.iter().any(|x| x.path == r) => Some(r.to_string()),
        _ => default_repo(repos),
    }
}

/// The picker is offered only when there is something to choose between.
pub fn show_repo_picker(repos: &[GitRepo]) -> bool {
    repos.len() > 1
}

/// Picker chip text: relative path plus current branch.
pub fn repo_label(r: &GitRepo) -> String {
    match &r.branch {
        Some(b) => format!("{} ({b})", r.path),
        None => r.path.clone(),
    }
}

// ---- the worktree selector (gitPanel.ts) ----

/// The main checkout first, the rest in git's order (`orderWorktrees`).
pub fn order_worktrees(ws: &[GitWorktree]) -> Vec<&GitWorktree> {
    let mut out: Vec<&GitWorktree> = ws.iter().filter(|w| w.is_main).collect();
    out.extend(ws.iter().filter(|w| !w.is_main));
    out
}

/// A bare or prunable worktree has nothing to look at.
pub fn worktree_selectable(w: &GitWorktree) -> bool {
    !w.bare && !w.prunable
}

/// Branch name, or the first 8 chars of HEAD when detached.
pub fn worktree_label(w: &GitWorktree) -> String {
    w.branch
        .clone()
        .unwrap_or_else(|| w.head.chars().take(8).collect())
}

/// Path of the highlighted worktree: the picked one, else `is_current`.
pub fn active_worktree_path(ws: &[GitWorktree], picked: Option<&str>) -> Option<String> {
    match picked {
        Some(p) => Some(p.to_string()),
        None => ws.iter().find(|w| w.is_current).map(|w| w.path.clone()),
    }
}

/// Why a row is disabled, or `None` when it can be picked.
pub fn worktree_disabled_reason(w: &GitWorktree) -> Option<String> {
    if w.bare {
        return Some("Bare repository: it has no working tree to show".into());
    }
    if w.prunable {
        return Some(format!(
            "Prunable: its folder is gone{}",
            match w.prunable_reason.as_deref() {
                Some(r) if !r.is_empty() => format!(" ({r})"),
                _ => String::new(),
            }
        ));
    }
    None
}

/// The directory a worktree pick reads: `picked` only when it is byte-equal
/// to one of `ws`' own paths (the server's allowlist, `resolve_git_dir`) and
/// selectable; anything else (a stale or forged path) is `None`, so the tab
/// reads the repo's own directory.
pub fn worktree_dir(ws: &[GitWorktree], picked: Option<&str>) -> Option<String> {
    let p = picked?;
    ws.iter()
        .find(|w| w.path == p && worktree_selectable(w))
        .map(|w| w.path.clone())
}

// ---- writes (gitWorktree.ts bulkAction, gitActions.ts discardPlan) ----

pub fn plural(n: usize, word: &str) -> String {
    format!("{n} {word}{}", if n == 1 { "" } else { "s" })
}

/// What a write acts on: every eligible file (`core::git::eligible_for_all`
/// on a fresh status) or exactly these paths.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    All,
    Paths(Vec<String>),
}

/// A section header's bulk button: its label and target. Only Staged
/// ("Unstage all") and Changes ("Stage all", untracked files included, as the
/// web) speak for the whole repo, and never with a conflict around;
/// otherwise the section's own paths. Conflicts have none.
pub fn bulk_action(
    section: Section,
    paths: &[String],
    has_conflicts: bool,
) -> Option<(String, Target)> {
    bulk_action_filtered(section, paths, false, has_conflicts)
}

/// `bulkAction` with the files filter: while one is active the button says
/// "shown" and sends exactly the shown paths.
pub fn bulk_action_filtered(
    section: Section,
    paths: &[String],
    filter_active: bool,
    has_conflicts: bool,
) -> Option<(String, Target)> {
    let verb = match section {
        Section::Staged => "Unstage",
        Section::Changes | Section::Untracked => "Stage",
        Section::Conflicts => return None,
    };
    let label = format!("{verb} {}", if filter_active { "shown" } else { "all" });
    let whole = matches!(section, Section::Staged | Section::Changes);
    let target = if whole && !has_conflicts && !filter_active {
        Target::All
    } else {
        Target::Paths(paths.to_vec())
    };
    Some((label, target))
}

/// What a discard is about to do to one entry.
#[derive(Clone, Debug, PartialEq)]
pub struct DiscardItem {
    pub path: String,
    pub untracked: bool,
    /// An untracked folder (`dir/`).
    pub folder: bool,
    /// A tracked file that also has staged changes.
    pub also_staged: bool,
}

/// The confirm dialog's whole text.
#[derive(Clone, Debug, PartialEq)]
pub struct DiscardPlan {
    pub title: String,
    pub worktree: String,
    pub branch: String,
    /// Every path that will be sent.
    pub paths: Vec<String>,
    /// The first [`PLAN_LIST_MAX`] of them.
    pub listed: Vec<String>,
    pub more: usize,
    pub consequences: Vec<String>,
    pub confirm_label: String,
    pub irreversible: String,
}

/// `discardPlan`, word for word.
pub fn discard_plan(items: &[DiscardItem], worktree: &str, branch: &str) -> DiscardPlan {
    let mut paths: Vec<String> = Vec::new();
    for i in items {
        if !paths.contains(&i.path) {
            paths.push(i.path.clone());
        }
    }
    let n = paths.len();
    let tracked: Vec<&DiscardItem> = items.iter().filter(|i| !i.untracked).collect();
    let files = items.iter().filter(|i| i.untracked && !i.folder).count();
    let folders = items.iter().filter(|i| i.untracked && i.folder).count();
    let (title, confirm_label) = if tracked.len() == items.len() {
        (
            format!("Discard changes to {}?", plural(n, "file")),
            if n == 1 {
                "Discard file".to_string()
            } else {
                format!("Discard {}", plural(n, "file"))
            },
        )
    } else if files == items.len() {
        if n == 1 {
            ("Delete untracked file?".into(), "Delete file".into())
        } else {
            (
                format!("Delete {n} untracked files?"),
                format!("Delete {}", plural(n, "file")),
            )
        }
    } else if folders == items.len() {
        if n == 1 {
            ("Delete untracked folder?".into(), "Delete folder".into())
        } else {
            (
                format!("Delete {n} untracked folders?"),
                format!("Delete {}", plural(n, "folder")),
            )
        }
    } else {
        (
            format!("Discard {}?", plural(n, "item")),
            format!("Discard {}", plural(n, "item")),
        )
    };
    let mut consequences = Vec::new();
    if !tracked.is_empty() {
        consequences.push(format!(
            "{} reset to the staged version. Staged changes are kept.",
            if tracked.len() == 1 {
                "The working tree copy is"
            } else {
                "The working tree copies are"
            }
        ));
        let both = tracked.iter().filter(|i| i.also_staged).count();
        if both > 0 {
            consequences.push(if both == tracked.len() && both == 1 {
                "This file also has staged changes: only its unstaged edits are lost; the staged ones are kept.".into()
            } else {
                format!(
                    "{} also {} staged changes: only the unstaged edits are lost; the staged ones are kept.",
                    plural(both, "file"),
                    if both == 1 { "has" } else { "have" }
                )
            });
        }
    }
    if files > 0 {
        consequences.push(if files == 1 {
            "The untracked file is deleted from disk.".into()
        } else {
            format!("{files} untracked files are deleted from disk.")
        });
    }
    if folders > 0 {
        consequences.push(if folders == 1 {
            "The untracked folder and everything in it is deleted from disk.".into()
        } else {
            format!("{folders} untracked folders and everything in them are deleted from disk.")
        });
    }
    DiscardPlan {
        title,
        worktree: worktree.into(),
        branch: branch.into(),
        listed: paths.iter().take(PLAN_LIST_MAX).cloned().collect(),
        more: n.saturating_sub(PLAN_LIST_MAX),
        paths,
        consequences,
        confirm_label,
        irreversible: "This cannot be undone.".into(),
    }
}

/// The discard item of an entry; `staged` holds the paths in Staged.
pub fn discard_item(e: &Entry, staged: &[String]) -> DiscardItem {
    DiscardItem {
        path: e.file.path.clone(),
        untracked: e.section == Section::Untracked,
        folder: e.file.path.ends_with('/'),
        also_staged: e.section == Section::Changes && staged.contains(&e.file.path),
    }
}

/// The alert a write that found a path gone from the list shows (the web's
/// `alertText` for a 404).
pub const GONE_MESSAGE: &str =
    "Some of these files are no longer in the list. It was refreshed; nothing was changed.";

/// "Could not stage 3 files in /path:" (`failurePrefix`).
pub fn failure_prefix(verb: &str, target: &Target, worktree: &str) -> String {
    let what = match target {
        Target::All if verb == "stage" => "all changes".to_string(),
        Target::All => "all staged files".to_string(),
        Target::Paths(p) if verb == "delete" => plural(p.len(), "item"),
        Target::Paths(p) => plural(p.len(), "file"),
    };
    let doing = if verb == "discard" {
        "discard changes to"
    } else {
        verb
    };
    format!("Could not {doing} {what} in {worktree}:")
}
