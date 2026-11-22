//! The Git tab's History mode (task 2932): the paged commit log with its
//! branch graph lanes, the search filters, a picked commit's detail with its
//! changed files, the diff of a picked file (the diff pane's view, task
//! 2929), and one file's log. See `docs/desktop.md`, "Git (phase 9)".
//!
//! The pure rules are ports of the web's `gitGraph.ts` (the lane layout),
//! `gitHistory.ts` (page merging, refs, totals, labels) and `gitSearch.ts`
//! (filters), covered by `tests/git_history.rs`; the rest is the mode's state
//! and its render.
//!
//! The reads are the core functions behind the web's routes, on the
//! background executor: `core::git::commit_log_page` (a page of the log,
//! `--all` for All branches, the filters as a `LogFilter`),
//! `core::git::file_log_page` (one file's log), `commit_detail_of` and
//! `commit_files_of` (the picked commit) and `commit_file_diff_of` (one of
//! its files). An answer for an earlier read is dropped.

use super::nav::{self, Cur, Nav};
use super::{Handler, ProjectGit, diff};
use crate::Main;
use crate::panels::tagged;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, Hsla, InteractiveElement, IntoElement,
    ParentElement, PathBuilder, Pixels, Point, Role, ScrollHandle, StatefulInteractiveElement,
    Styled, Subscription, WeakEntity, Window, canvas, div, point, px,
};
use gpui_component::ActiveTheme;
use gpui_component::diff::{Diff, DiffState};
use gpui_component::input::{Input, InputEvent, InputState};
use naru::core::git::{
    LogFilter, commit_detail_of, commit_file_diff_of, commit_files_of, commit_log_page,
    file_log_page, valid_log_date, valid_log_path,
};
use naru::core::{GitCommit, GitCommitDetail, GitCommitFile, GitRef, GitRefKind};
use std::collections::HashSet;
use std::time::Duration;

// ---------------------------------------------------------------- the graph

/// Number of distinct colour indices; edge and node colours are 0..N-1.
pub const LANE_COLORS: usize = 8;

/// The lane cap of a row (the web's default).
pub const DEFAULT_MAX_LANES: usize = 8;

/// Which segment of a row an edge is (see `gitGraph.ts`'s header).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EdgeKind {
    /// A lane passing the row: (from, top) to (from, bottom).
    Through,
    /// Into the node: (from, top) to (to, middle).
    In,
    /// Out of the node: (from, middle) to (to, bottom).
    Out,
}

/// One line segment of a row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GraphEdge {
    pub kind: EdgeKind,
    /// Column at the top of the row (`Through` / `In`) or at the node (`Out`).
    pub from: usize,
    /// Column at the bottom (`Through` / `Out`) or at the node (`In`).
    pub to: usize,
    /// Colour index 0..LANE_COLORS-1; a lane keeps it for its whole life.
    pub color: usize,
}

/// Everything one row needs to draw its own graph cell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GraphRow {
    pub hash: String,
    /// Node column.
    pub col: usize,
    /// Node colour index.
    pub color: usize,
    /// Columns this row occupies, 1..=max_lanes.
    pub lanes: usize,
    pub edges: Vec<GraphEdge>,
    /// The node or an edge was folded into the last column.
    pub overflow: bool,
}

/// Lays out `commits` (newest first): `gitGraph.ts`'s `layout`, one forward
/// pass, so row i depends only on commits 0..=i. A parent already emitted
/// above its child is dropped; a repeated hash yields no row; a parent listed
/// twice, or a commit listing itself, is ignored. Columns at or past
/// `max_lanes` fold into the last column.
pub fn layout(commits: &[GitCommit], max_lanes: usize) -> Vec<GraphRow> {
    let cap = max_lanes.max(1);
    // lanes[i] = the hash the lane in column i is waiting for.
    let mut lanes: Vec<Option<String>> = Vec::new();
    let mut lane_color: Vec<usize> = Vec::new();
    let mut seen: HashSet<&str> = HashSet::new();
    let mut next_color = 0usize;
    let mut rows = Vec::new();

    let mut fresh_color = || {
        let c = next_color % LANE_COLORS;
        next_color += 1;
        c
    };
    let free_col = |lanes: &[Option<String>]| {
        lanes
            .iter()
            .position(Option::is_none)
            .unwrap_or(lanes.len())
    };
    let set_lane = |lanes: &mut Vec<Option<String>>,
                    lane_color: &mut Vec<usize>,
                    i: usize,
                    hash: &str,
                    color: usize| {
        if i == lanes.len() {
            lanes.push(Some(hash.to_string()));
            lane_color.push(color);
        } else {
            lanes[i] = Some(hash.to_string());
            lane_color[i] = color;
        }
    };

    for c in commits {
        if !seen.insert(c.hash.as_str()) {
            continue;
        }
        let top_len = lanes.len();
        let mut raw: Vec<GraphEdge> = Vec::new();
        let (col, color) = match lanes.iter().position(|l| l.as_deref() == Some(&c.hash)) {
            Some(i) => (i, lane_color[i]),
            None => (free_col(&lanes), fresh_color()),
        };
        for i in 0..top_len {
            let Some(waiting) = &lanes[i] else { continue };
            let kind = if *waiting == c.hash {
                EdgeKind::In
            } else {
                EdgeKind::Through
            };
            let to = if kind == EdgeKind::In { col } else { i };
            raw.push(GraphEdge {
                kind,
                from: i,
                to,
                color: lane_color[i],
            });
        }
        for l in lanes.iter_mut().take(top_len) {
            if l.as_deref() == Some(&c.hash) {
                *l = None;
            }
        }

        let mut first = true;
        let mut done: HashSet<&str> = HashSet::new();
        for p in &c.parents {
            if seen.contains(p.as_str()) || !done.insert(p.as_str()) {
                continue;
            }
            if let Some(j) = lanes.iter().position(|l| l.as_deref() == Some(p)) {
                raw.push(GraphEdge {
                    kind: EdgeKind::Out,
                    from: col,
                    to: j,
                    color: lane_color[j],
                });
            } else if first {
                set_lane(&mut lanes, &mut lane_color, col, p, color);
                raw.push(GraphEdge {
                    kind: EdgeKind::Out,
                    from: col,
                    to: col,
                    color,
                });
            } else {
                let k = free_col(&lanes);
                let kc = fresh_color();
                set_lane(&mut lanes, &mut lane_color, k, p, kc);
                raw.push(GraphEdge {
                    kind: EdgeKind::Out,
                    from: col,
                    to: k,
                    color: kc,
                });
            }
            first = false;
        }
        while lanes.last().is_some_and(Option::is_none) {
            lanes.pop();
            lane_color.pop();
        }

        // The cap: columns >= cap fold into the last column.
        let mut overflow = col >= cap;
        let mut max_col = col.min(cap - 1);
        let mut edges = Vec::new();
        let mut keys: HashSet<(EdgeKind, usize, usize)> = HashSet::new();
        for e in raw {
            if e.from >= cap || e.to >= cap {
                overflow = true;
            }
            let (f, t) = (e.from.min(cap - 1), e.to.min(cap - 1));
            if !keys.insert((e.kind, f, t)) {
                continue;
            }
            edges.push(GraphEdge {
                kind: e.kind,
                from: f,
                to: t,
                color: e.color,
            });
            max_col = max_col.max(f).max(t);
        }
        rows.push(GraphRow {
            hash: c.hash.clone(),
            col: col.min(cap - 1),
            color,
            lanes: max_col + 1,
            edges,
            overflow,
        });
    }
    rows
}

/// Show at most `max` refs; the second is how many were left out ("+N").
pub fn collapse_refs<T: Clone>(refs: &[T], max: usize) -> (Vec<T>, usize) {
    let shown: Vec<T> = refs.iter().take(max).cloned().collect();
    let hidden = refs.len() - shown.len();
    (shown, hidden)
}

// ------------------------------------------------------------ gitHistory.ts

/// Appends a page, dropping hashes already loaded (a commit landing between
/// two page reads shifts the offset and repeats one).
pub fn merge_page(existing: &[GitCommit], incoming: Vec<GitCommit>) -> Vec<GitCommit> {
    let mut seen: HashSet<String> = existing.iter().map(|c| c.hash.clone()).collect();
    let mut out = existing.to_vec();
    for c in incoming {
        if seen.insert(c.hash.clone()) {
            out.push(c);
        }
    }
    out
}

fn kind_order(k: GitRefKind) -> u8 {
    match k {
        GitRefKind::Head => 0,
        GitRefKind::Branch => 1,
        GitRefKind::Remote => 2,
        GitRefKind::Tag => 3,
        GitRefKind::Other => 4,
    }
}

/// HEAD / the current branch first, then local branches, remotes, tags,
/// others (stable within a kind).
pub fn order_refs(refs: &[GitRef]) -> Vec<GitRef> {
    let mut out = refs.to_vec();
    out.sort_by_key(|r| (!r.is_head, kind_order(r.kind)));
    out
}

/// The visible text of one ref badge.
pub fn ref_text(r: &GitRef) -> String {
    if r.kind == GitRefKind::Head {
        "HEAD (detached)".into()
    } else if r.is_head {
        format!("HEAD → {}", r.name)
    } else if r.kind == GitRefKind::Tag {
        format!("◇ {}", r.name)
    } else {
        r.name.clone()
    }
}

/// Summed counts of a commit's files: `(files, added, deleted, binary)`;
/// `binary` counts files whose numbers are unknown.
pub fn stat_totals(files: &[GitCommitFile]) -> (usize, u32, u32, usize) {
    let (mut added, mut deleted, mut binary) = (0, 0, 0);
    for f in files {
        match (f.added, f.deleted) {
            (Some(a), Some(d)) => {
                added += a;
                deleted += d;
            }
            _ => binary += 1,
        }
    }
    (files.len(), added, deleted, binary)
}

/// "3 files, +10 −2" (", 1 binary" appended when any).
pub fn totals_label((files, added, deleted, binary): (usize, u32, u32, usize)) -> String {
    let noun = if files == 1 { "file" } else { "files" };
    let base = format!("{files} {noun}, +{added} −{deleted}");
    if binary > 0 {
        format!("{base}, {binary} binary")
    } else {
        base
    }
}

/// The subject for display; a blank one is a muted placeholder (`true`).
pub fn subject_or_placeholder(subject: &str) -> (String, bool) {
    if subject.trim().is_empty() {
        ("(no message)".into(), true)
    } else {
        (subject.to_string(), false)
    }
}

/// The label of one commit row (the web's screen-reader label).
pub fn row_label(c: &GitCommit, when: &str) -> String {
    let mut parts = vec![
        subject_or_placeholder(&c.subject).0,
        c.author.clone(),
        when.to_string(),
        c.short_hash.clone(),
    ];
    if c.parents.len() > 1 {
        parts.push("merge commit".into());
    }
    if !c.refs.is_empty() {
        let names: Vec<&str> = c.refs.iter().map(|r| r.name.as_str()).collect();
        parts.push(format!("refs: {}", names.join(", ")));
    }
    parts.join(", ")
}

/// The word for a commit file's name-status token (`R100` is renamed).
pub fn commit_status_word(status: &str) -> String {
    match status.chars().next() {
        Some('M') => "modified",
        Some('A') => "added",
        Some('D') => "deleted",
        Some('R') => "renamed",
        Some('C') => "copied",
        Some('T') => "type-changed",
        Some('U') => "conflict",
        _ => return status.to_string(),
    }
    .to_string()
}

/// A commit file's name: `orig → path` for a rename.
pub fn commit_file_label(f: &GitCommitFile) -> String {
    match &f.orig_path {
        Some(o) => format!("{o} → {}", f.path),
        None => f.path.clone(),
    }
}

// ------------------------------------------------------------- gitSearch.ts

/// The History filters as typed. Blank is not filtering on it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Filters {
    pub q: String,
    pub author: String,
    pub path: String,
    pub since: String,
    pub until: String,
}

/// The five fields, in the bar's order: `(key, placeholder)`.
pub const FIELDS: [(&str, &str); 5] = [
    ("q", "Search messages"),
    ("author", "Author"),
    ("path", "Path"),
    ("since", "Since YYYY-MM-DD"),
    ("until", "Until YYYY-MM-DD"),
];

impl Filters {
    fn get(&self, key: &str) -> &str {
        match key {
            "q" => &self.q,
            "author" => &self.author,
            "path" => &self.path,
            "since" => &self.since,
            _ => &self.until,
        }
    }

    fn set(&mut self, key: &str, v: String) {
        match key {
            "q" => self.q = v,
            "author" => self.author = v,
            "path" => self.path = v,
            "since" => self.since = v,
            _ => self.until = v,
        }
    }

    /// The trimmed copy (what is sent).
    pub fn normalized(&self) -> Filters {
        Filters {
            q: self.q.trim().into(),
            author: self.author.trim().into(),
            path: self.path.trim().into(),
            since: self.since.trim().into(),
            until: self.until.trim().into(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.normalized() == Filters::default()
    }

    /// Why the typed filters cannot be sent yet (a bad path or date), if so.
    pub fn problem(&self) -> Option<String> {
        let n = self.normalized();
        if let Err(e) = valid_log_path(&n.path) {
            return Some(format!("Path: {e}"));
        }
        for (k, d) in [("Since", &n.since), ("Until", &n.until)] {
            if !d.is_empty() && !valid_log_date(d) {
                return Some(format!("{k}: a date is YYYY-MM-DD"));
            }
        }
        None
    }

    /// The core's filter, `None` while [`Filters::problem`] says why not.
    pub fn to_log_filter(&self) -> Option<LogFilter> {
        if self.problem().is_some() {
            return None;
        }
        let n = self.normalized();
        let some = |s: String| (!s.is_empty()).then_some(s);
        Some(LogFilter {
            text: some(n.q),
            author: some(n.author),
            path: valid_log_path(&n.path).ok().flatten(),
            since: some(n.since),
            until: some(n.until),
        })
    }
}

/// What the result line says under an active filter.
pub fn result_label(count: usize, has_more: bool, timed_out: bool) -> String {
    if timed_out {
        return format!(
            "Search stopped after 10 s: {count} found so far. Narrow the filters to see the rest."
        );
    }
    let noun = if count == 1 && !has_more {
        "commit"
    } else {
        "commits"
    };
    let plus = if has_more { "+" } else { "" };
    format!("{count}{plus} {noun}")
}

// ------------------------------------------------------------------- state

/// The loaded log of one scope.
struct Log {
    /// What it was read for: (dir, all, filter, file).
    key: Key,
    commits: Vec<GitCommit>,
    rows: Vec<GraphRow>,
    /// Rows received so far, counted before dedupe (the next page's skip).
    raw_count: usize,
    pages: usize,
    has_more: bool,
    timed_out: bool,
    loading_more: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Key {
    dir: String,
    all: bool,
    filter: LogFilter,
    file: Option<String>,
}

/// The picked commit's detail and files, once read.
struct Detail {
    hash: String,
    /// `None` until read; `Some(None)` when git had no such commit.
    detail: Option<Option<GitCommitDetail>>,
    files: Option<Option<Vec<GitCommitFile>>>,
}

/// The diff of one file of the picked commit.
struct FileDiff {
    path: String,
    /// Once read.
    shown: Option<diff::Parsed>,
}

/// What History mode holds for one project.
#[derive(Default)]
pub(super) struct HistorySlot {
    /// History (not the working tree) is showing.
    pub on: bool,
    /// All branches, not just HEAD's.
    all: bool,
    /// One file's log instead of the repo's.
    file: Option<String>,
    inputs: Vec<(&'static str, Entity<InputState>)>,
    typed: Filters,
    applied: Filters,
    log: Option<Log>,
    generation: u64,
    /// Bumped by every keystroke; a debounce for an earlier one is dropped.
    typing: u64,
    selected: Option<GitCommit>,
    detail: Option<Detail>,
    detail_generation: u64,
    file_diff: Option<FileDiff>,
    diff_state: Option<Entity<DiffState>>,
    diff_generation: u64,
    scroll: ScrollHandle,
    /// The open commit's detail card (the list keys scroll its file rows).
    detail_scroll: ScrollHandle,
    _subs: Vec<Subscription>,
}

impl HistorySlot {
    fn key(&self, dir: &str) -> Option<Key> {
        // One file's log reads neither the branch scope nor the filters.
        if self.file.is_some() {
            return Some(Key {
                dir: dir.to_string(),
                all: false,
                filter: LogFilter::default(),
                file: self.file.clone(),
            });
        }
        Some(Key {
            dir: dir.to_string(),
            all: self.all,
            filter: self.applied.to_log_filter()?,
            file: self.file.clone(),
        })
    }

    /// The diff view, for the mode toggle.
    pub fn diff_state(&self) -> Option<&Entity<DiffState>> {
        self.diff_state.as_ref()
    }
}

/// Reads one page of `key`'s log: `(commits, has_more, timed_out)`.
fn read_page(key: &Key, skip: usize) -> (Vec<GitCommit>, bool, bool) {
    match &key.file {
        // One file's log is one page of at most 100 (the Files tab's
        // history read): no Load more, since `file_log_page` has no skip.
        Some(rel) => {
            if skip > 0 {
                return (Vec::new(), false, false);
            }
            (file_log_page(&key.dir, rel).0, false, false)
        }
        None => {
            let p = commit_log_page(&key.dir, key.all, skip, &key.filter);
            (p.commits, p.has_more, p.timed_out)
        }
    }
}

/// The debounce before typed filters are sent.
const DEBOUNCE: Duration = Duration::from_millis(300);

/// The height of one commit row, which is also its graph cell's.
const ROW_H: f32 = 26.;
const COL_W: f32 = 14.;
const NODE_R: f32 = 4.;

impl Main {
    fn history(&mut self, project: i64) -> Option<&mut HistorySlot> {
        Some(&mut self.git.projects.get_mut(&project)?.history)
    }

    /// Whether `project`'s tab shows History.
    pub fn git_history_on(&self, project: i64) -> bool {
        self.git
            .projects
            .get(&project)
            .is_some_and(|p| p.history.on)
    }

    /// The hashes of `project`'s loaded log, in display order.
    pub fn git_history_hashes(&self, project: i64) -> Vec<String> {
        self.git
            .projects
            .get(&project)
            .and_then(|p| p.history.log.as_ref())
            .map(|l| l.commits.iter().map(|c| c.hash.clone()).collect())
            .unwrap_or_default()
    }

    /// The graph rows of `project`'s loaded log.
    pub fn git_history_rows(&self, project: i64) -> Vec<GraphRow> {
        self.git
            .projects
            .get(&project)
            .and_then(|p| p.history.log.as_ref())
            .map(|l| l.rows.clone())
            .unwrap_or_default()
    }

    /// Whether `project`'s log has more pages.
    pub fn git_history_has_more(&self, project: i64) -> bool {
        self.git
            .projects
            .get(&project)
            .and_then(|p| p.history.log.as_ref())
            .is_some_and(|l| l.has_more)
    }

    /// The paths of the picked commit's files, once read.
    pub fn git_history_files(&self, project: i64) -> Option<Vec<String>> {
        let d = self.git.projects.get(&project)?.history.detail.as_ref()?;
        let files = d.files.as_ref()?.as_ref()?;
        Some(files.iter().map(|f| f.path.clone()).collect())
    }

    /// The picked commit's hash.
    pub fn git_history_selected(&self, project: i64) -> Option<&str> {
        Some(
            self.git
                .projects
                .get(&project)?
                .history
                .selected
                .as_ref()?
                .hash
                .as_str(),
        )
    }

    /// The text of the picked commit file's diff, once read.
    pub fn git_history_diff_text(&self, project: i64) -> Option<&str> {
        let f = self
            .git
            .projects
            .get(&project)?
            .history
            .file_diff
            .as_ref()?;
        Some(f.shown.as_ref()?.text.as_str())
    }

    /// The picked commit file's path.
    pub fn git_history_file(&self, project: i64) -> Option<&str> {
        Some(
            self.git
                .projects
                .get(&project)?
                .history
                .file_diff
                .as_ref()?
                .path
                .as_str(),
        )
    }

    /// The filter field `key` (`FIELDS`), once made.
    pub(super) fn history_input(&self, project: i64, key: &str) -> Option<Entity<InputState>> {
        let h = &self.git.projects.get(&project)?.history;
        h.inputs
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, i)| i.clone())
    }

    /// Every filter field.
    pub(super) fn history_inputs(&self, project: i64) -> Vec<Entity<InputState>> {
        self.git
            .projects
            .get(&project)
            .map(|p| p.history.inputs.iter().map(|(_, i)| i.clone()).collect())
            .unwrap_or_default()
    }

    /// Picks the loaded commit `hash` (Enter on its row).
    pub(super) fn open_commit_hash(
        &mut self,
        project: i64,
        hash: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        let commit = self
            .git
            .projects
            .get(&project)
            .and_then(|p| p.history.log.as_ref())
            .and_then(|l| l.commits.iter().find(|c| c.hash == hash))
            .cloned();
        let Some(commit) = commit else {
            return false;
        };
        self.select_commit(project, commit, cx);
        true
    }

    /// Closes the picked commit file's diff, keeping the commit open.
    pub(super) fn close_commit_file(&mut self, project: i64, cx: &mut Context<Self>) {
        if let Some(h) = self.history(project) {
            h.file_diff = None;
            h.diff_generation += 1;
            cx.notify();
        }
    }

    /// Working tree (`false`) or History (`true`).
    pub(super) fn set_history_mode(
        &mut self,
        project: i64,
        on: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(h) = self.history(project) else {
            return;
        };
        if h.on == on {
            return;
        }
        h.on = on;
        if let Some(p) = self.git.projects.get_mut(&project) {
            p.nav.cursor = None;
        }
        if on {
            self.make_history_inputs(project, window, cx);
            self.load_history(project, cx);
        }
        cx.notify();
    }

    /// The filter fields, once per project.
    fn make_history_inputs(&mut self, project: i64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(h) = self.history(project) else {
            return;
        };
        if !h.inputs.is_empty() {
            return;
        }
        let mut inputs = Vec::new();
        let mut subs = Vec::new();
        for (key, placeholder) in FIELDS {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
            subs.push(
                cx.subscribe_in(&input, window, move |this, _, e, _, cx| match e {
                    InputEvent::Change => this.history_typed(project, cx),
                    InputEvent::PressEnter { .. } => this.apply_history_filters(project, cx),
                    _ => {}
                }),
            );
            inputs.push((key, input));
        }
        let Some(h) = self.history(project) else {
            return;
        };
        h.inputs = inputs;
        h._subs = subs;
    }

    /// A filter field changed: what was typed is sent after the debounce, or
    /// at once when a field was cleared.
    fn history_typed(&mut self, project: i64, cx: &mut Context<Self>) {
        let Some(h) = self.git.projects.get_mut(&project).map(|p| &mut p.history) else {
            return;
        };
        let mut typed = Filters::default();
        for (key, input) in &h.inputs {
            typed.set(key, input.read(cx).value().to_string());
        }
        let cleared = FIELDS
            .iter()
            .any(|(k, _)| typed.get(k).trim().is_empty() && !h.applied.get(k).is_empty());
        h.typed = typed;
        h.typing += 1;
        let typing = h.typing;
        cx.notify();
        if cleared {
            self.apply_history_filters(project, cx);
            return;
        }
        let timer = cx.background_executor().timer(DEBOUNCE);
        cx.spawn(async move |this, cx| {
            timer.await;
            this.update(cx, |this, cx| {
                if this.history(project).is_some_and(|h| h.typing == typing) {
                    this.apply_history_filters(project, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// Sends the typed filters when they are valid and new.
    fn apply_history_filters(&mut self, project: i64, cx: &mut Context<Self>) {
        let Some(h) = self.history(project) else {
            return;
        };
        let next = h.typed.normalized();
        if next.problem().is_some() || next == h.applied {
            cx.notify();
            return;
        }
        h.applied = next;
        self.reset_history_scope(project, cx);
    }

    /// Current branch / All branches.
    fn set_history_all(&mut self, project: i64, all: bool, cx: &mut Context<Self>) {
        let Some(h) = self.history(project) else {
            return;
        };
        if h.all == all {
            return;
        }
        h.all = all;
        self.reset_history_scope(project, cx);
    }

    /// One file's log, or (`None`) the repo's again.
    fn set_history_file(&mut self, project: i64, file: Option<String>, cx: &mut Context<Self>) {
        let Some(h) = self.history(project) else {
            return;
        };
        if h.file == file {
            return;
        }
        h.file = file;
        self.reset_history_scope(project, cx);
    }

    /// Another scope: the pick goes and page 1 is read.
    fn reset_history_scope(&mut self, project: i64, cx: &mut Context<Self>) {
        let Some(h) = self.history(project) else {
            return;
        };
        h.selected = None;
        h.detail = None;
        h.file_diff = None;
        h.diff_generation += 1;
        h.log = None;
        self.load_history(project, cx);
    }

    /// After the tab read the repo again: another directory resets History;
    /// the same one reads page 1 again while it is the only page loaded (a
    /// refresh must not throw pages 2+ away).
    pub(super) fn history_after_read(&mut self, project: i64, cx: &mut Context<Self>) {
        let Some(p) = self.git.projects.get_mut(&project) else {
            return;
        };
        if !p.history.on {
            return;
        }
        let dir = p.view().map(|(d, _)| d.to_string());
        let h = &mut p.history;
        // A read that found no live repo keeps what is shown.
        let Some(dir) = dir else {
            return;
        };
        let loaded = h.log.as_ref().map(|l| l.key.dir.clone());
        if loaded.is_some_and(|l| l != dir) {
            self.reset_history_scope(project, cx);
            return;
        }
        if h.log
            .as_ref()
            .is_none_or(|l| l.pages == 1 && !l.loading_more)
        {
            self.load_history(project, cx);
        }
    }

    /// Reads page 1 of the current scope off the UI thread.
    fn load_history(&mut self, project: i64, cx: &mut Context<Self>) {
        let Some(p) = self.git.projects.get_mut(&project) else {
            return;
        };
        let Some(dir) = p.view().map(|(d, _)| d.to_string()) else {
            return;
        };
        let h = &mut p.history;
        let Some(key) = h.key(&dir) else {
            return;
        };
        h.generation += 1;
        let generation = h.generation;
        let job = cx.background_executor().spawn({
            let key = key.clone();
            async move { read_page(&key, 0) }
        });
        cx.spawn(async move |this, cx| {
            let (commits, has_more, timed_out) = job.await;
            this.update(cx, |this, cx| {
                let Some(h) = this.history(project) else {
                    return;
                };
                if h.generation != generation {
                    return;
                }
                let raw_count = commits.len();
                let commits = merge_page(&[], commits);
                let rows = layout(&commits, DEFAULT_MAX_LANES);
                h.log = Some(Log {
                    key,
                    commits,
                    rows,
                    raw_count,
                    pages: 1,
                    has_more,
                    timed_out,
                    loading_more: false,
                });
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Load more: the next page, appended (deduped), drawn rows untouched.
    fn load_more_history(&mut self, project: i64, cx: &mut Context<Self>) {
        let Some(h) = self.history(project) else {
            return;
        };
        let generation = h.generation;
        let Some(log) = h.log.as_mut().filter(|l| l.has_more && !l.loading_more) else {
            return;
        };
        log.loading_more = true;
        let (key, skip) = (log.key.clone(), log.raw_count);
        let job = cx.background_executor().spawn({
            let key = key.clone();
            async move { read_page(&key, skip) }
        });
        cx.spawn(async move |this, cx| {
            let (page, has_more, timed_out) = job.await;
            this.update(cx, |this, cx| {
                let Some(h) = this.history(project) else {
                    return;
                };
                if h.generation != generation {
                    return;
                }
                let Some(log) = h
                    .log
                    .as_mut()
                    .filter(|l| l.key == key && l.raw_count == skip)
                else {
                    return;
                };
                let n = page.len();
                log.commits = merge_page(&log.commits, page);
                log.rows = layout(&log.commits, DEFAULT_MAX_LANES);
                log.raw_count += n;
                log.pages += 1;
                // An empty page ends the walk whatever git said (no spin).
                log.has_more = has_more && n > 0;
                log.timed_out = timed_out;
                log.loading_more = false;
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Picks a commit: its detail and files are read.
    pub(super) fn select_commit(
        &mut self,
        project: i64,
        commit: GitCommit,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = self.git.projects.get_mut(&project) else {
            return;
        };
        let Some(dir) = p.view().map(|(d, _)| d.to_string()) else {
            return;
        };
        let h = &mut p.history;
        if h.selected.as_ref().is_some_and(|c| c.hash == commit.hash) {
            return;
        }
        p.nav.want_files = false;
        let h = &mut p.history;
        let hash = commit.hash.clone();
        h.selected = Some(commit);
        h.file_diff = None;
        h.diff_generation += 1;
        h.detail = Some(Detail {
            hash: hash.clone(),
            detail: None,
            files: None,
        });
        h.detail_generation += 1;
        let generation = h.detail_generation;
        let job = cx.background_executor().spawn({
            let hash = hash.clone();
            async move { (commit_detail_of(&dir, &hash), commit_files_of(&dir, &hash)) }
        });
        cx.spawn(async move |this, cx| {
            let (detail, files) = job.await;
            this.update(cx, |this, cx| {
                let Some(h) = this.history(project) else {
                    return;
                };
                if h.detail_generation != generation {
                    return;
                }
                if let Some(d) = h.detail.as_mut().filter(|d| d.hash == hash) {
                    d.detail = Some(detail);
                    d.files = Some(files);
                }
                // Enter on the commit: focus moves to its first file.
                if let Some(p) = this.git.projects.get_mut(&project)
                    && std::mem::take(&mut p.nav.want_files)
                {
                    let first = this
                        .git_history_files(project)
                        .and_then(|f| f.into_iter().next());
                    this.set_git_cursor(project, first.map(super::nav::Cur::CommitFile), true);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Back to the list.
    pub(super) fn close_commit(&mut self, project: i64, cx: &mut Context<Self>) {
        if let Some(h) = self.history(project) {
            h.selected = None;
            h.detail = None;
            h.file_diff = None;
            h.diff_generation += 1;
            cx.notify();
        }
    }

    /// Picks one of the commit's files: its diff as the commit made it.
    pub(super) fn select_commit_file(
        &mut self,
        project: i64,
        path: String,
        cx: &mut Context<Self>,
    ) {
        let mode = self.diff_mode();
        let Some(p) = self.git.projects.get_mut(&project) else {
            return;
        };
        let Some(dir) = p.view().map(|(d, _)| d.to_string()) else {
            return;
        };
        let h = &mut p.history;
        let Some(hash) = h.selected.as_ref().map(|c| c.hash.clone()) else {
            return;
        };
        if h.file_diff.as_ref().is_some_and(|f| f.path == path) {
            return;
        }
        h.file_diff = Some(FileDiff {
            path: path.clone(),
            shown: None,
        });
        h.diff_generation += 1;
        let generation = h.diff_generation;
        let job = cx.background_executor().spawn({
            let path = path.clone();
            async move {
                match commit_file_diff_of(&dir, &hash, &path) {
                    Some(text) => diff::analyze(&text),
                    None => diff::Parsed {
                        text: String::new(),
                        note: Some("Could not read this diff.".into()),
                        truncated: false,
                        files: Vec::new(),
                    },
                }
            }
        });
        cx.spawn(async move |this, cx| {
            let parsed = job.await;
            this.update(cx, |this, cx| {
                let Some(h) = this.history(project) else {
                    return;
                };
                if h.diff_generation != generation {
                    return;
                }
                let files = parsed.files.clone();
                match h.diff_state.clone() {
                    Some(s) => s.update(cx, |s, cx| {
                        s.set_files(files, cx);
                        s.set_mode(mode.diff_mode(), cx);
                    }),
                    None => {
                        let s = cx.new(|cx| {
                            let mut s = DiffState::new(files, cx);
                            s.set_mode(mode.diff_mode(), cx);
                            s
                        });
                        h.diff_state = Some(s);
                    }
                }
                if let Some(f) = h.file_diff.as_mut().filter(|f| f.path == path) {
                    f.shown = Some(parsed);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }
}

// ------------------------------------------------------------------ render

/// The lane colours (`--lane-0..7`).
fn lane_colors(cx: &App) -> [Hsla; LANE_COLORS] {
    let p = crate::theme::palette(cx);
    [
        p.cyan,
        p.amber,
        p.violet,
        p.green,
        p.magenta,
        p.red,
        p.violet_deep,
        p.text_h,
    ]
}

fn lane_x(col: usize) -> f32 {
    COL_W / 2. + COL_W * col as f32
}

/// One row's graph cell, painted from its own record (`edgePath`).
fn graph_cell(row: &GraphRow, cx: &App) -> AnyElement {
    let colors = lane_colors(cx);
    let bg = crate::theme::palette(cx).bg;
    let row = row.clone();
    let width = row.lanes as f32 * COL_W + 6.;
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let o = bounds.origin;
            let at = |x: f32, y: f32| -> Point<Pixels> { point(o.x + px(x), o.y + px(y)) };
            let (h, mid) = (ROW_H, ROW_H / 2.);
            for e in &row.edges {
                let (xf, xt) = (lane_x(e.from), lane_x(e.to));
                let mut path = PathBuilder::stroke(px(2.));
                match e.kind {
                    EdgeKind::Through => {
                        path.move_to(at(xf, 0.));
                        path.line_to(at(xf, h));
                    }
                    EdgeKind::In => {
                        path.move_to(at(xf, 0.));
                        if xf == xt {
                            path.line_to(at(xf, mid));
                        } else {
                            path.cubic_bezier_to(at(xt, mid), at(xf, mid * 0.6), at(xt, mid * 0.4));
                        }
                    }
                    EdgeKind::Out => {
                        path.move_to(at(xf, mid));
                        if xf == xt {
                            path.line_to(at(xf, h));
                        } else {
                            path.cubic_bezier_to(
                                at(xt, h),
                                at(xf, mid + mid * 0.6),
                                at(xt, mid + mid * 0.4),
                            );
                        }
                    }
                }
                if let Ok(path) = path.build() {
                    window.paint_path(path, colors[e.color % LANE_COLORS]);
                }
            }
            // The node: a filled dot (a merge's has a hole, as the web's).
            let (cx_, cy) = (lane_x(row.col), mid);
            let dot = |r: f32| {
                let pts: Vec<Point<Pixels>> = (0..16)
                    .map(|i| {
                        let a = i as f32 / 16. * std::f32::consts::TAU;
                        at(cx_ + r * a.cos(), cy + r * a.sin())
                    })
                    .collect();
                let mut b = PathBuilder::fill();
                b.add_polygon(&pts, true);
                b.build().ok()
            };
            if let Some(d) = dot(NODE_R) {
                window.paint_path(d, colors[row.color % LANE_COLORS]);
            }
            if row.edges.iter().filter(|e| e.kind == EdgeKind::Out).count() > 1
                && let Some(d) = dot(NODE_R - 2.)
            {
                window.paint_path(d, bg);
            }
        },
    )
    .flex_none()
    .w(px(width))
    .h(px(ROW_H))
    .into_any_element()
}

/// The date part of an ISO timestamp, for the row.
fn day(iso: &str) -> String {
    iso.get(..10).unwrap_or(iso).to_string()
}

/// A small chip (the mode and scope toggles).
fn chip(
    id: String,
    text: &str,
    on: bool,
    click: Option<Handler>,
    cx: &App,
) -> gpui::Stateful<gpui::Div> {
    let label = if on {
        format!("{text} (selected)")
    } else {
        text.to_string()
    };
    let el = if on {
        super::filled(
            crate::theme::button(tagged(id, label), false, false, cx),
            cx,
        )
    } else {
        crate::theme::button(tagged(id, label), false, true, cx)
    };
    el.flex_none()
        .when_some(click, |d, f| {
            d.cursor_pointer().on_click(move |_, window, cx| {
                cx.stop_propagation();
                f(window, cx)
            })
        })
        .child(text.to_string())
}

fn handler(
    main: &WeakEntity<Main>,
    f: impl Fn(&mut Main, &mut Window, &mut Context<Main>) + 'static,
) -> Handler {
    let main = main.clone();
    Box::new(move |window, cx| {
        main.update(cx, |m, cx| f(m, window, cx)).ok();
    })
}

/// The Working tree | History toggle above the tab's content.
pub(super) fn mode_toggle(main: &WeakEntity<Main>, project: i64, on: bool, cx: &App) -> AnyElement {
    div()
        .flex()
        .gap_1()
        .child(chip(
            "git-mode-tree".into(),
            "Working tree",
            !on,
            Some(handler(main, move |m, w, cx| {
                m.set_history_mode(project, false, w, cx)
            })),
            cx,
        ))
        .child(chip(
            "git-mode-history".into(),
            "History",
            on,
            Some(handler(main, move |m, w, cx| {
                m.set_history_mode(project, true, w, cx)
            })),
            cx,
        ))
        .into_any_element()
}

/// History mode's content: the filters and scope, the result line, the
/// commit list beside the picked commit's detail and diff.
pub(super) fn render(
    main: &WeakEntity<Main>,
    project: i64,
    p: &ProjectGit,
    mode: diff::Mode,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    let h = &p.history;
    let words = |id: &str, text: String| {
        tagged(id.to_string(), text.clone())
            .role(Role::Label)
            .text_color(muted)
            .child(text)
    };

    // The filter bar, then the scope chips; a file's log has neither, only
    // its own chip.
    let by_file = h.file.is_some();
    let fields = h.inputs.iter().filter(|_| !by_file).map(|(key, input)| {
        let id = format!("git-history-filter-{key}");
        let label = FIELDS.iter().find(|(k, _)| k == key).map_or("", |(_, l)| l);
        let w = if *key == "q" { 180. } else { 120. };
        div()
            .flex_none()
            .w(px(w))
            .debug_selector({
                let id = id.clone();
                move || id
            })
            .child(Input::new(input).accessibility_id(id).aria_label(label))
    });
    let mut scope = div().flex().flex_wrap().items_center().gap_1();
    if !by_file {
        scope = scope
            .child(chip(
                "git-history-current".into(),
                "Current branch",
                !h.all,
                Some(handler(main, move |m, _, cx| {
                    m.set_history_all(project, false, cx)
                })),
                cx,
            ))
            .child(chip(
                "git-history-all".into(),
                "All branches",
                h.all,
                Some(handler(main, move |m, _, cx| {
                    m.set_history_all(project, true, cx)
                })),
                cx,
            ));
    }
    if let Some(file) = &h.file {
        scope = scope.child(chip(
            "git-history-file-scope".into(),
            &format!("file: {file} ×"),
            true,
            Some(handler(main, move |m, _, cx| {
                m.set_history_file(project, None, cx)
            })),
            cx,
        ));
    }
    let toolbar = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_2()
        .children(fields)
        .child(scope);
    let problem = h
        .typed
        .problem()
        .filter(|_| !by_file)
        .map(|t| words("git-history-filter-problem", t).text_color(theme.warning));

    let filtered = !by_file && !h.applied.is_empty();
    let count = h.log.as_ref().and_then(|l| {
        ((filtered || l.timed_out) && !l.commits.is_empty()).then(|| {
            words(
                "git-history-count",
                result_label(l.commits.len(), l.has_more, l.timed_out),
            )
        })
    });

    let body: AnyElement = match &h.log {
        None => words("git-history-loading", "Loading…".into()).into_any_element(),
        Some(l) if l.commits.is_empty() => {
            let text = if l.timed_out {
                result_label(0, false, true)
            } else if filtered {
                "No commits match these filters.".into()
            } else if let Some(f) = &h.file {
                format!("No commits touch {f}.")
            } else if h.all {
                "No commits yet.".into()
            } else {
                let branch = p.view().map(|(_, v)| v.status.branch.clone());
                format!("No commits yet on {}.", branch.unwrap_or_default())
            };
            words("git-history-none", text).into_any_element()
        }
        Some(l) => {
            let list = commit_list(main, project, h, l, &p.nav, cx);
            let right = match &h.selected {
                None => words(
                    "git-history-empty",
                    "Select a commit to see its details.".into(),
                )
                .into_any_element(),
                Some(c) => detail_pane(main, project, h, c, l, mode, &p.nav, cx),
            };
            div()
                .flex_1()
                .min_h(px(0.))
                .flex()
                .gap_2()
                .child(list)
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .min_h(px(0.))
                        .flex()
                        .flex_col()
                        .child(right),
                )
                .into_any_element()
        }
    };

    tagged("git-history".to_string(), "History")
        .role(Role::Group)
        .flex_1()
        .min_h(px(0.))
        .flex()
        .flex_col()
        .gap_2()
        .child(toolbar)
        .children(problem)
        .children(count)
        .child(body)
        .into_any_element()
}

/// The commit rows with their graph cells, and Load more.
fn commit_list(
    main: &WeakEntity<Main>,
    project: i64,
    h: &HistorySlot,
    l: &Log,
    nav: &Nav,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    let selected = h.selected.as_ref().map(|c| c.hash.as_str());
    let raised = crate::theme::palette(cx).surface_raised;
    let mut ring = gpui::BoxShadow::new(px(0.), px(0.), crate::theme::palette(cx).cyan);
    ring.spread_radius = px(1.);
    let ring = ring.inset();
    let mut glow = gpui::BoxShadow::new(px(0.), px(0.), crate::theme::palette(cx).cyan_dim);
    glow.blur_radius = px(10.);
    let mut list = div()
        .id("git-history-list")
        .debug_selector(|| "git-history-list".to_string())
        .track_scroll(&h.scroll)
        .flex_none()
        .w(px(480.))
        .min_h(px(0.))
        .overflow_y_scroll()
        .flex()
        .flex_col();
    for (c, row) in l.commits.iter().zip(&l.rows) {
        let when = day(&c.date);
        let (subject, empty) = subject_or_placeholder(&c.subject);
        let refs = order_refs(&c.refs);
        let (shown, hidden) = collapse_refs(&refs, 3);
        // `.badge.git-ref` and its kinds (`.git-ref-head` .. `.git-ref-other`).
        let pal = crate::theme::palette(cx);
        let badges = shown.iter().map(|r| {
            let (fill, ink, edge) = if r.is_head {
                (pal.cyan, pal.on_accent, pal.cyan)
            } else {
                match r.kind {
                    GitRefKind::Head => (pal.amber, pal.on_accent, pal.amber),
                    GitRefKind::Branch => (pal.surface_raised, pal.cyan, pal.cyan_dim),
                    GitRefKind::Remote => (pal.violet_dim, pal.violet, pal.violet_edge),
                    GitRefKind::Tag => (
                        pal.amber.opacity(0.12),
                        pal.amber,
                        gpui::transparent_black(),
                    ),
                    GitRefKind::Other => (pal.surface, pal.muted, gpui::transparent_black()),
                }
            };
            div()
                .flex_none()
                .px(px(6.))
                .rounded(crate::theme::tokens::RADIUS_PILL)
                .border_1()
                .border_color(edge)
                .bg(fill)
                .text_color(ink)
                .text_size(px(11.2))
                .child(ref_text(r))
        });
        let commit = c.clone();
        let pick = handler(main, move |m, _, cx| {
            m.set_git_cursor(project, Some(Cur::Commit(commit.hash.clone())), false);
            m.select_commit(project, commit.clone(), cx)
        });
        let picked = selected == Some(c.hash.as_str());
        let at = nav.is(&Cur::Commit(c.hash.clone()));
        let el = tagged(format!("git-commit-{}", c.hash), row_label(c, &when))
            .role(Role::Row)
            .flex_none()
            .h(px(ROW_H))
            .flex()
            .items_center()
            .gap_2()
            .pr_2()
            // `button.git-commit-row`: hover `--surface-hover`, selected
            // `--surface-raised` with a 1px `--cyan` ring and a 10px glow.
            .relative()
            .when(picked, |d| {
                d.bg(raised).shadow(vec![ring.clone(), glow.clone()])
            })
            // The list keys' cursor: a cyan ring, glowing too when picked.
            .when(at, |d| {
                d.shadow(if picked {
                    vec![ring.clone(), glow.clone()]
                } else {
                    vec![ring.clone()]
                })
            })
            .hover(move |s| s.bg(pal.surface_hover))
            .cursor_pointer()
            .on_click(move |_, window, cx| pick(window, cx))
            .children(at.then(|| nav::reveal(nav, &h.scroll)))
            .child(graph_cell(row, cx))
            .children(badges)
            .when(hidden > 0, |d| {
                d.child(
                    div()
                        .text_xs()
                        .text_color(muted)
                        .child(format!("+{hidden}")),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .truncate()
                    .when(empty, |d| d.text_color(muted))
                    .child(subject),
            )
            // `.git-commit-author` / `.git-sha` / `.git-commit-date`: mono
            // .75rem, the hash in `--cyan`.
            .child(
                div()
                    .flex_none()
                    .max_w(px(112.))
                    .truncate()
                    .font_family(crate::theme::tokens::FONT_MONO)
                    .text_size(px(12.))
                    .text_color(muted)
                    .child(c.author.clone()),
            )
            .child(
                div()
                    .flex_none()
                    .font_family(crate::theme::tokens::FONT_MONO)
                    .text_size(px(12.))
                    .text_color(pal.cyan)
                    .child(c.short_hash.clone()),
            )
            .child(
                div()
                    .flex_none()
                    .font_family(crate::theme::tokens::FONT_MONO)
                    .text_size(px(12.))
                    .text_color(muted)
                    .child(when),
            );
        list = list.child(el);
    }
    if l.has_more {
        let text = if l.loading_more {
            "Loading…"
        } else {
            "Load more"
        };
        let on = (!l.loading_more)
            .then(|| handler(main, move |m, _, cx| m.load_more_history(project, cx)));
        list = list.child(div().p_1().child(super::button(
            "git-history-more".into(),
            "Load more".into(),
            text,
            false,
            on,
            cx,
        )));
    }
    list.into_any_element()
}

/// The picked commit: back, subject, body, author and committer, hash,
/// parents, the merge note, the totals and files, then the picked file's
/// diff.
#[allow(clippy::too_many_arguments)]
fn detail_pane(
    main: &WeakEntity<Main>,
    project: i64,
    h: &HistorySlot,
    c: &GitCommit,
    l: &Log,
    mode: diff::Mode,
    nav: &Nav,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    let line = |id: &str, text: String| {
        tagged(id.to_string(), text.clone())
            .role(Role::Label)
            .child(text)
    };
    let d = h.detail.as_ref().filter(|d| d.hash == c.hash);
    let detail = d.and_then(|d| d.detail.as_ref());
    let (subject, empty) = subject_or_placeholder(&c.subject);
    // `.git-commit-detail`: a `--surface` card, `--border`, `--r-md`, .5rem
    // .75rem padding.
    let pal = crate::theme::palette(cx);
    // Shrinks (it scrolls) so a short window still leaves the diff below it
    // room (naru task 2961: at 1000x712 the card took it all).
    let mut col = tagged("git-history-detail".to_string(), "Commit details")
        .role(Role::Group)
        .flex_shrink(1.)
        .min_h(px(80.))
        .max_h(px(360.))
        .track_scroll(&h.detail_scroll)
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap_1()
        .bg(pal.surface)
        .border_1()
        .border_color(pal.border)
        .rounded(crate::theme::tokens::RADIUS_MD)
        .px(px(12.))
        .py(px(8.))
        .child(div().flex().child(super::button(
            "git-history-back".into(),
            "Back to commits".into(),
            "← Commits",
            false,
            Some(handler(main, move |m, _, cx| m.close_commit(project, cx))),
            cx,
        )))
        .child(
            line("git-history-subject", subject)
                .font_weight(gpui::FontWeight::BOLD)
                .when(empty, |d| d.text_color(muted)),
        );
    match detail {
        Some(None) => {
            col = col.child(
                line(
                    "git-history-error",
                    format!("No commit {} in this repo.", c.short_hash),
                )
                .text_color(theme.danger),
            )
        }
        Some(Some(dt)) => {
            if !dt.body.trim().is_empty() {
                col = col.child(line("git-history-body", dt.body.clone()));
            }
            col = col.child(
                line(
                    "git-history-author",
                    format!("{} <{}> · {}", dt.author, dt.author_email, dt.author_date),
                )
                .text_color(muted),
            );
            if dt.committer != dt.author
                || dt.committer_email != dt.author_email
                || dt.committer_date != dt.author_date
            {
                col = col.child(
                    line(
                        "git-history-committer",
                        format!("Committed by {} · {}", dt.committer, dt.committer_date),
                    )
                    .text_color(muted),
                );
            }
        }
        None => {
            col = col.child(
                line("git-history-author", format!("{} · {}", c.author, c.date)).text_color(muted),
            )
        }
    }
    col = col.child(
        line("git-history-hash", c.hash.clone()).font_family(theme.mono_font_family.clone()),
    );
    // Parents: a loaded one opens; one not loaded yet is off.
    let mut parents = div().flex().flex_wrap().items_center().gap_1();
    if c.parents.is_empty() {
        parents = parents.child(div().text_color(muted).child("Root commit"));
    } else {
        let word = if c.parents.len() > 1 {
            "Parents"
        } else {
            "Parent"
        };
        parents = parents.child(div().text_color(muted).child(word));
        for ph in &c.parents {
            let short: String = ph.chars().take(7).collect();
            let loaded = l.commits.iter().find(|x| &x.hash == ph).cloned();
            let on = loaded.map(|pc| {
                handler(main, move |m, _, cx| {
                    m.select_commit(project, pc.clone(), cx)
                })
            });
            parents = parents.child(super::button(
                format!("git-history-parent-{ph}"),
                format!("Parent {short}"),
                &short,
                false,
                on,
                cx,
            ));
        }
    }
    col = col.child(parents);
    if c.parents.len() > 1 {
        let first: String = c.parents[0].chars().take(7).collect();
        col = col.child(
            line(
                "git-history-merge-note",
                format!("Merge commit: changes shown against first parent {first}"),
            )
            .text_color(muted),
        );
    }
    let picked_file = h.file_diff.as_ref().map(|f| f.path.as_str());
    match d.and_then(|d| d.files.as_ref()) {
        None => {
            col = col.child(line("git-history-files-loading", "Loading…".into()).text_color(muted))
        }
        Some(None) => {}
        Some(Some(files)) if files.is_empty() => {
            col = col.child(
                line(
                    "git-history-nofiles",
                    "This commit changed no files.".into(),
                )
                .text_color(muted),
            )
        }
        Some(Some(files)) => {
            col = col.child(
                line("git-history-total", totals_label(stat_totals(files))).text_color(muted),
            );
            for f in files {
                let at = nav.is(&Cur::CommitFile(f.path.clone()));
                col = col.child(file_row(
                    main,
                    project,
                    f,
                    picked_file == Some(f.path.as_str()),
                    at.then(|| nav::reveal(nav, &h.detail_scroll).into_any_element()),
                    cx,
                ));
            }
        }
    }

    let diff = h
        .file_diff
        .as_ref()
        .map(|f| render_file_diff(main, f, &h.diff_state, mode, nav, cx));
    div()
        .flex_1()
        .min_h(px(0.))
        .flex()
        .flex_col()
        .gap_2()
        .child(col)
        .children(diff)
        .into_any_element()
}

/// One file of the picked commit: badge, name, counts, and its Log button.
fn file_row(
    main: &WeakEntity<Main>,
    project: i64,
    f: &GitCommitFile,
    picked: bool,
    cursor: Option<AnyElement>,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let name = commit_file_label(f);
    let word = commit_status_word(&f.status);
    let stat = match (f.added, f.deleted) {
        (Some(a), Some(d)) => format!("+{a} −{d}"),
        _ => "-".to_string(),
    };
    let tone = match f.status.chars().next() {
        Some('A') => theme.success,
        Some('D') => theme.danger,
        _ => theme.warning,
    };
    let pal = crate::theme::palette(cx);
    let (cyan, hover) = (pal.cyan, pal.surface_hover);
    let mut glow = gpui::BoxShadow::new(px(0.), px(0.), pal.cyan_dim);
    glow.blur_radius = px(10.);
    let path = f.path.clone();
    let pick = handler(main, {
        let path = path.clone();
        move |m, _, cx| {
            m.set_git_cursor(project, Some(Cur::CommitFile(path.clone())), false);
            m.select_commit_file(project, path.clone(), cx)
        }
    });
    let log = handler(main, {
        let path = path.clone();
        move |m, _, cx| m.set_history_file(project, Some(path.clone()), cx)
    });
    tagged(
        format!("git-history-file-{path}"),
        format!("{name} {word} {stat}"),
    )
    .role(Role::Row)
    .flex()
    .items_center()
    .gap_2()
    // `button.git-file-row`: .25rem .4rem, a transparent 1px border that turns
    // `--cyan` with a 10px glow when picked; `.git-file-path` mono `--text-h`;
    // `.git-file-stat` mono .75rem, `--green` added and `--red` removed.
    .px(px(6.4))
    .py(px(4.))
    .border_1()
    .border_color(gpui::transparent_black())
    .relative()
    .when(picked, move |d| d.border_color(cyan).shadow(vec![glow]))
    .when(cursor.is_some(), |d| {
        d.border_color(cyan).shadow(vec![super::nav::ring(cx)])
    })
    .hover(move |s| s.bg(hover))
    .cursor_pointer()
    .on_click(move |_, window, cx| pick(window, cx))
    .children(cursor)
    .child(
        div()
            .w(px(36.))
            .flex_none()
            .text_color(tone)
            .child(f.status.clone()),
    )
    .child(
        div()
            .flex_1()
            .min_w(px(0.))
            .truncate()
            .font_family(crate::theme::tokens::FONT_MONO)
            .text_color(pal.text_h)
            .child(name),
    )
    .child(
        div()
            .flex_none()
            .font_family(crate::theme::tokens::FONT_MONO)
            .text_size(px(12.))
            .text_color(match (f.added, f.deleted) {
                (Some(_), Some(0)) => pal.green,
                (Some(0), Some(_)) => pal.red,
                _ => theme.muted_foreground,
            })
            .child(stat),
    )
    .child(super::button(
        format!("git-history-log-{path}"),
        format!("History of {path}"),
        "Log",
        false,
        Some(log),
        cx,
    ))
    .into_any_element()
}

/// The picked file's diff: the path, Split | Inline, then the note or the
/// diff view, and the truncation warning.
fn render_file_diff(
    main: &WeakEntity<Main>,
    f: &FileDiff,
    state: &Option<Entity<DiffState>>,
    mode: diff::Mode,
    nav: &Nav,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    let note = match &f.shown {
        None => Some(diff::LOADING.to_string()),
        Some(s) => s.note.clone(),
    };
    let header = div()
        .flex()
        .items_center()
        .gap_2()
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .truncate()
                .font_family(theme.mono_font_family.clone())
                .child(f.path.clone()),
        )
        .child(diff::mode_chips(main, mode, cx));
    let body = match (&note, state) {
        (None, Some(state)) => {
            let id = match mode {
                diff::Mode::Split => "git-diff-split",
                diff::Mode::Inline => "git-diff-unified",
            };
            tagged(id.to_string(), format!("{} diff", mode.title()))
                .role(Role::Group)
                .flex_1()
                .min_h(px(0.))
                .relative()
                .child(Diff::new(state).header_visible(false).size_full())
                .child(nav::focus_probe(nav, state))
                .into_any_element()
        }
        _ => {
            let t = note.unwrap_or_else(|| diff::LOADING.to_string());
            tagged("git-diff-note".to_string(), t.clone())
                .role(Role::Label)
                .text_color(muted)
                .child(t)
                .into_any_element()
        }
    };
    let truncated = f.shown.as_ref().is_some_and(|s| s.truncated).then(|| {
        tagged("git-diff-truncated".to_string(), diff::TRUNCATED_WARNING)
            .role(Role::Label)
            .text_color(theme.warning)
            .child(diff::TRUNCATED_WARNING)
    });
    tagged(
        "git-diff".to_string(),
        format!("Diff of {} (commit)", f.path),
    )
    .role(Role::Group)
    .flex_1()
    .min_w(px(0.))
    .min_h(px(160.))
    .flex()
    .flex_col()
    .gap_1()
    .child(header)
    .children(truncated)
    .child(body)
    .into_any_element()
}
