//! The Git tab's list keys (task 3000), ported from the web's `gitSearch.ts`
//! (`gitKeyAction`, `stepIndex`, `GIT_KEYS`) and `GitView.tsx`'s `onKeyDown`:
//! `↑ ↓` / `k j` move through the focused list, `Enter` opens its row, `Esc` /
//! `←` go back a level, `/` searches, `[` `]` step through the changed files.
//!
//! The web moves DOM focus from row to row; the desktop's rows are not
//! focusable, so a per-project **cursor** ([`Cur`]) names the row the keys
//! act on (drawn as a 1px `--cyan` ring) while keyboard focus stays on the
//! Git screen, or on the diff once a file was opened (the diff's own focus
//! handle, so its `↑ ↓` scroll it). A click on a row puts the cursor there.
//! The pure rules are functions here (covered by `tests/git_keys.rs`); the
//! rest is `Main`'s key handling and two one-shot paint hooks.

use super::tree::{self, Row};
use super::{ProjectGit, Repo, status};
use crate::Main;
use gpui::{
    App, Context, Entity, FocusHandle, Focusable as _, IntoElement, Keystroke, Modifiers, Styled,
    Window, canvas,
};
use gpui_component::diff::DiffState;
use status::Section;
use std::cell::Cell;
use std::rc::Rc;

/// What a bare key does inside the Git tab (`GitKeyAction`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Down,
    Up,
    Back,
    Search,
    PrevFile,
    NextFile,
    Help,
}

/// `gitKeyAction`: `None` = not ours.
pub fn key_action(key: &str) -> Option<Action> {
    match key {
        "ArrowDown" | "j" => Some(Action::Down),
        "ArrowUp" | "k" => Some(Action::Up),
        "Escape" | "ArrowLeft" => Some(Action::Back),
        "/" => Some(Action::Search),
        "[" => Some(Action::PrevFile),
        "]" => Some(Action::NextFile),
        "?" => Some(Action::Help),
        _ => None,
    }
}

/// `stepIndex`: the index after one step in a list of `n`, clamped at the
/// ends. From -1 (nothing focused or selected) a step down lands on the
/// first, up on the last; -1 when the list is empty.
pub fn step_index(current: isize, n: usize, dir: isize) -> isize {
    if n == 0 {
        return -1;
    }
    let last = n as isize - 1;
    if current < 0 {
        return if dir == 1 { 0 } else { last };
    }
    (current + dir).clamp(0, last)
}

/// The row the keys act on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cur {
    /// A working-tree section's header.
    Section(Section),
    /// A folder row (Tree layout): its section and id.
    Dir(Section, String),
    /// A changed file: its section and path.
    File(Section, String),
    Commit(String),
    /// A file of the open commit.
    CommitFile(String),
    /// A Refs panel row: `branch:<name>`, `stash:<index>`, `worktree:<path>`.
    Ref(String),
}

/// The lists the keys move through.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListKind {
    Tree,
    Commits,
    CommitFiles,
    Refs,
}

impl Cur {
    pub fn list(&self) -> ListKind {
        match self {
            Cur::Section(_) | Cur::Dir(..) | Cur::File(..) => ListKind::Tree,
            Cur::Commit(_) => ListKind::Commits,
            Cur::CommitFile(_) => ListKind::CommitFiles,
            Cur::Ref(_) => ListKind::Refs,
        }
    }

    /// A header (section or folder): an item for `↑ ↓`, not a file for `[` `]`.
    pub fn is_head(&self) -> bool {
        matches!(self, Cur::Section(_) | Cur::Dir(..))
    }
}

/// The working tree's items in order: each section's header, then, while it
/// is open, its folder and file rows. `groups` is the shown sections with
/// entries: `(section, open, rows)`.
pub fn tree_items(groups: &[(Section, bool, Vec<Row>)]) -> Vec<Cur> {
    let mut out = Vec::new();
    for (section, open, rows) in groups {
        out.push(Cur::Section(*section));
        if !*open {
            continue;
        }
        for r in rows {
            out.push(match r {
                Row::Dir { id, .. } => Cur::Dir(*section, id.clone()),
                Row::File { entry, .. } => Cur::File(*section, entry.file.path.clone()),
            });
        }
    }
    out
}

/// `[` `]`'s list: the items that are files.
pub fn file_items(items: &[Cur]) -> Vec<Cur> {
    items.iter().filter(|c| !c.is_head()).cloned().collect()
}

/// The Refs panel's row keys.
pub fn branch_key(name: &str) -> String {
    format!("branch:{name}")
}
pub fn stash_key(index: u32) -> String {
    format!("stash:{index}")
}
pub fn worktree_key(path: &str) -> String {
    format!("worktree:{path}")
}

/// What one project's keys hold.
#[derive(Default)]
pub struct Nav {
    pub cursor: Option<Cur>,
    /// Scroll the cursor row into view at its next paint (one shot).
    pub(super) reveal: Rc<Cell<bool>>,
    /// Focus the diff at its next paint (one shot): Enter on a file.
    pub(super) focus_diff: Rc<Cell<bool>>,
    /// Enter on a commit: the cursor moves to its first file once read.
    pub(super) want_files: bool,
}

impl Nav {
    pub fn is(&self, c: &Cur) -> bool {
        self.cursor.as_ref() == Some(c)
    }
}

/// The cursor row's ring: 1px `--cyan`, inset.
pub fn ring(cx: &App) -> gpui::BoxShadow {
    let mut ring = gpui::BoxShadow::new(gpui::px(0.), gpui::px(0.), crate::theme::palette(cx).cyan);
    ring.spread_radius = gpui::px(1.);
    ring.inset()
}

/// An invisible child of the cursor row that, once, scrolls `scroll`'s
/// container so the row is in view (`scrollIntoView({ block: 'nearest' })`).
pub(super) fn reveal(nav: &Nav, scroll: &gpui::ScrollHandle) -> impl IntoElement + use<> {
    let flag = nav.reveal.clone();
    let handle = scroll.clone();
    canvas(
        |bounds, _, _| bounds,
        move |_, bounds, window, _| {
            if !flag.get() {
                return;
            }
            flag.set(false);
            let view = handle.bounds();
            let mut at = handle.offset();
            if bounds.top() < view.top() {
                at.y += view.top() - bounds.top();
            } else if bounds.bottom() > view.bottom() {
                at.y -= bounds.bottom() - view.bottom();
            } else {
                return;
            }
            handle.set_offset(at);
            window.refresh();
        },
    )
    .absolute()
    .size_full()
}

/// An invisible child of a diff that, once, takes keyboard focus for it
/// (the web hands focus to the diff after Enter on a file).
pub(super) fn focus_probe(nav: &Nav, state: &Entity<DiffState>) -> impl IntoElement + use<> {
    let flag = nav.focus_diff.clone();
    let state = state.clone();
    canvas(
        |_, _, _| (),
        move |_, _, window, cx| {
            if flag.replace(false) {
                let handle = state.read(cx).focus_handle(cx);
                window.defer(cx, move |window, cx| window.focus(&handle, cx));
            }
        },
    )
    .absolute()
    .size_full()
}

impl ProjectGit {
    /// The diff the keys scroll and give focus to: History's file diff in
    /// History, else the working tree's.
    fn nav_diff(&self) -> Option<&Entity<DiffState>> {
        if self.history.on {
            self.history.diff_state()
        } else {
            self.diff.view()
        }
    }
}

impl Main {
    /// The cursor of `project`'s tab.
    pub fn git_cursor(&self, project: i64) -> Option<&Cur> {
        self.git.projects.get(&project)?.nav.cursor.as_ref()
    }

    /// Puts the cursor on `cur` (a click on a row, or a key).
    pub(super) fn set_git_cursor(&mut self, project: i64, cur: Option<Cur>, reveal: bool) {
        if let Some(p) = self.git.projects.get_mut(&project) {
            p.nav.cursor = cur;
            p.nav.reveal.set(reveal);
            // A pending "hand focus to the diff / first file" belongs to the
            // Enter that set it, not to whatever moves the cursor next.
            p.nav.focus_diff.set(false);
            p.nav.want_files = false;
        }
    }

    fn focus_git_screen(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(f) = &self.git.keys_focus {
            window.focus(f, cx);
        }
    }

    /// The list the keys act on: the cursor's, if it is on screen, else the
    /// mode's own.
    fn nav_list(&self, project: i64) -> ListKind {
        let Some(p) = self.git.projects.get(&project) else {
            return ListKind::Tree;
        };
        let fallback = if p.history.on {
            ListKind::Commits
        } else {
            ListKind::Tree
        };
        match p.nav.cursor.as_ref().map(Cur::list) {
            Some(ListKind::Refs) if p.refs.open => ListKind::Refs,
            Some(ListKind::Tree) if !p.history.on => ListKind::Tree,
            Some(k @ (ListKind::Commits | ListKind::CommitFiles)) if p.history.on => k,
            _ => fallback,
        }
    }

    /// `kind`'s items in order.
    fn nav_items(&self, project: i64, kind: ListKind) -> Vec<Cur> {
        let Some(p) = self.git.projects.get(&project) else {
            return Vec::new();
        };
        match kind {
            ListKind::Tree => {
                let Some((_, view)) = p.view() else {
                    return Vec::new();
                };
                let sections = status::split_sections(&view.files);
                let groups: Vec<(Section, bool, Vec<Row>)> =
                    tree::shown(&p.list, self.git_tree_mode(), &sections)
                        .into_iter()
                        .filter(|s| !s.entries.is_empty())
                        .map(|s| (s.section, self.git_section_open(s.section), s.rows.rows))
                        .collect();
                tree_items(&groups)
            }
            ListKind::Commits => self
                .git_history_hashes(project)
                .into_iter()
                .map(Cur::Commit)
                .collect(),
            ListKind::CommitFiles => self
                .git_history_files(project)
                .unwrap_or_default()
                .into_iter()
                .map(Cur::CommitFile)
                .collect(),
            ListKind::Refs => super::refs::ref_items(p)
                .into_iter()
                .map(Cur::Ref)
                .collect(),
        }
    }

    /// The row of `kind` that is open (picked): where focus starts.
    fn nav_selected(&self, project: i64, kind: ListKind) -> Option<Cur> {
        match kind {
            ListKind::Tree => self
                .git_list_selection(project)
                .map(|s| Cur::File(s.section, s.primary.clone())),
            ListKind::Commits => self
                .git_history_selected(project)
                .map(|h| Cur::Commit(h.to_string())),
            ListKind::CommitFiles => self
                .git_history_file(project)
                .map(|f| Cur::CommitFile(f.to_string())),
            ListKind::Refs => None,
        }
    }

    /// `focusList`: the cursor on `kind`'s open row, else its first.
    fn nav_focus_list(&mut self, project: i64, kind: ListKind) {
        let items = self.nav_items(project, kind);
        let at = self
            .nav_selected(project, kind)
            .and_then(|c| items.iter().position(|i| *i == c));
        let cur = at
            .map(|i| items[i].clone())
            .or_else(|| items.first().cloned());
        self.set_git_cursor(project, cur, true);
    }

    /// The Refs panel opened or closed: keys move through it while it shows.
    pub(super) fn nav_refs_toggled(&mut self, project: i64) {
        let Some(p) = self.git.projects.get(&project) else {
            return;
        };
        if p.refs.open {
            let active =
                status::active_worktree_path(&p.refs.data.worktrees, p.worktree.as_deref())
                    .map(|path| Cur::Ref(worktree_key(&path)));
            let cur = active.or_else(|| super::refs::ref_items(p).into_iter().next().map(Cur::Ref));
            // No scroll: opening the panel leaves it where it was.
            self.set_git_cursor(project, cur, false);
        } else if p.nav.cursor.as_ref().map(Cur::list) == Some(ListKind::Refs) {
            self.set_git_cursor(project, None, false);
        }
    }

    /// `↑ ↓` / `k j` in a list: one step with `stepIndex`'s clamping. With
    /// no cursor the first press lands on the open row, else the first (down)
    /// or last (up) one.
    fn nav_step(&mut self, project: i64, dir: isize) -> bool {
        let kind = self.nav_list(project);
        let items = self.nav_items(project, kind);
        if items.is_empty() {
            return true;
        }
        let here = self
            .git
            .projects
            .get(&project)
            .and_then(|p| p.nav.cursor.clone())
            .filter(|c| c.list() == kind)
            .and_then(|c| items.iter().position(|i| *i == c));
        let next = match here {
            Some(at) => step_index(at as isize, items.len(), dir),
            None => match self
                .nav_selected(project, kind)
                .and_then(|c| items.iter().position(|i| *i == c))
            {
                Some(at) => at as isize,
                None => step_index(-1, items.len(), dir),
            },
        };
        if next >= 0 {
            self.set_git_cursor(project, Some(items[next as usize].clone()), true);
        }
        true
    }

    /// Enter on the cursor row: open it. A file hands focus to its diff; a
    /// commit, a folder, a section and a Refs row do not.
    fn nav_enter(&mut self, project: i64, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(cur) = self.git_cursor(project).cloned() else {
            return false;
        };
        if cur.list() != self.nav_list(project) {
            return false;
        }
        match cur {
            Cur::Section(s) => self.toggle_section(s, cx),
            Cur::Dir(s, id) => self.toggle_git_dir(project, s, &id, cx),
            Cur::File(s, path) => {
                self.click_file(project, s, &path, Modifiers::default(), cx);
                self.git_focus_diff(project, cx);
            }
            Cur::Commit(hash) => {
                if !self.open_commit_hash(project, &hash, cx) {
                    return false;
                }
                // Focus moves to its first file, once they are read.
                match self.git_history_files(project) {
                    Some(files) if self.git_history_selected(project) == Some(hash.as_str()) => {
                        let first = files.into_iter().next().map(Cur::CommitFile);
                        self.set_git_cursor(project, first, true);
                    }
                    _ => {
                        if let Some(p) = self.git.projects.get_mut(&project) {
                            p.nav.want_files = true;
                        }
                    }
                }
            }
            Cur::CommitFile(path) => {
                self.select_commit_file(project, path, cx);
                self.git_focus_diff(project, cx);
            }
            Cur::Ref(key) => {
                if let Some(path) = key.strip_prefix("worktree:") {
                    let ok = self.git.projects.get(&project).is_some_and(|p| {
                        p.refs
                            .data
                            .worktrees
                            .iter()
                            .find(|w| w.path == path)
                            .is_some_and(|w| status::worktree_disabled_reason(w).is_none())
                    });
                    if ok {
                        self.pick_worktree(project, path.to_string(), window, cx);
                    }
                }
            }
        }
        cx.notify();
        true
    }

    fn git_focus_diff(&mut self, project: i64, cx: &mut Context<Self>) {
        if let Some(p) = self.git.projects.get(&project) {
            p.nav.focus_diff.set(true);
        }
        cx.notify();
    }

    /// `/`: the working tree's filter, or History's search box.
    fn nav_search(&mut self, project: i64, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.nav_list(project) == ListKind::Refs {
            return false;
        }
        let Some(p) = self.git.projects.get(&project) else {
            return false;
        };
        let input = if p.history.on {
            self.history_input(project, "q")
        } else {
            p.list.filter.clone()
        };
        let Some(input) = input else {
            return false;
        };
        input.update(cx, |s, cx| s.focus(window, cx));
        true
    }

    /// Esc or ↓ in a filter box: back to its list. `false` when focus is not
    /// in one of the tab's filter boxes.
    pub(super) fn git_leave_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(project) = self.git_project() else {
            return false;
        };
        let Some(p) = self.git.projects.get(&project) else {
            return false;
        };
        let in_files = !p.history.on
            && p.list
                .filter
                .as_ref()
                .is_some_and(|i| i.read(cx).focus_handle(cx).is_focused(window));
        let in_history = p.history.on
            && self
                .history_inputs(project)
                .iter()
                .any(|i| i.read(cx).focus_handle(cx).is_focused(window));
        if !in_files && !in_history {
            return false;
        }
        self.focus_git_screen(window, cx);
        self.nav_focus_list(
            project,
            if in_files {
                ListKind::Tree
            } else {
                ListKind::Commits
            },
        );
        cx.notify();
        true
    }

    /// `[` `]`: the previous / next changed file of the open list, opened.
    /// Focus stays where it is (the cursor follows only inside the list).
    fn nav_file_step(
        &mut self,
        project: i64,
        dir: isize,
        in_diff: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(p) = self.git.projects.get(&project) else {
            return false;
        };
        if p.nav.cursor.as_ref().map(Cur::list) == Some(ListKind::Refs) && p.refs.open {
            return false;
        }
        let history = p.history.on;
        let in_list = !in_diff;
        if history {
            let files = self.nav_items(project, ListKind::CommitFiles);
            if files.is_empty() {
                return false;
            }
            let at = self
                .nav_selected(project, ListKind::CommitFiles)
                .and_then(|c| files.iter().position(|i| *i == c))
                .map_or(-1, |i| i as isize);
            let next = step_index(at, files.len(), dir);
            if next != at
                && let Cur::CommitFile(path) = files[next as usize].clone()
            {
                self.select_commit_file(project, path, cx);
                if in_list && self.nav_list(project) == ListKind::CommitFiles {
                    self.set_git_cursor(project, Some(files[next as usize].clone()), true);
                }
            }
            return true;
        }
        let files = file_items(&self.nav_items(project, ListKind::Tree));
        if files.is_empty() {
            return false;
        }
        let at = self
            .nav_selected(project, ListKind::Tree)
            .and_then(|c| files.iter().position(|i| *i == c))
            .map_or(-1, |i| i as isize);
        let next = step_index(at, files.len(), dir);
        if next != at
            && let Cur::File(section, path) = files[next as usize].clone()
        {
            self.click_file(project, section, &path, Modifiers::default(), cx);
            if in_list
                && self.nav_list(project) == ListKind::Tree
                && self.git_cursor(project).is_some()
            {
                self.set_git_cursor(project, Some(files[next as usize].clone()), true);
            }
        }
        true
    }

    /// Esc / `←`: back a level. In a diff only Esc (← is the diff's own).
    fn nav_back(
        &mut self,
        project: i64,
        left: bool,
        in_diff: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if in_diff && left {
            return false;
        }
        let Some(p) = self.git.projects.get(&project) else {
            return false;
        };
        // Esc in the Refs panel: back to the content.
        if !in_diff && p.refs.open && p.nav.cursor.as_ref().map(Cur::list) == Some(ListKind::Refs) {
            if left {
                return false;
            }
            self.set_git_cursor(project, None, false);
            cx.notify();
            return true;
        }
        if p.history.on {
            let file = self.git_history_file(project).map(str::to_string);
            let commit = self.git_history_selected(project).map(str::to_string);
            let in_detail = matches!(self.git_cursor(project), Some(Cur::CommitFile(_)));
            let handled = match (in_diff, file, commit) {
                // The diff: back to its file row.
                (true, Some(path), Some(_)) => {
                    self.close_commit_file(project, cx);
                    self.set_git_cursor(project, Some(Cur::CommitFile(path)), true);
                    true
                }
                // The detail (or a diff with no file): back to the commit row.
                (true, None, Some(hash)) | (false, _, Some(hash)) if in_diff || in_detail => {
                    self.close_commit(project, cx);
                    self.set_git_cursor(project, Some(Cur::Commit(hash)), true);
                    true
                }
                _ => false,
            };
            if handled {
                self.focus_git_screen(window, cx);
            }
            return handled;
        }
        if !in_diff {
            return false;
        }
        // The working tree's diff: selected lines clear first, then the diff
        // closes and focus goes back to its file row.
        if !self.git_picked_lines(project, cx).is_empty() {
            if let Some(p) = self.git.projects.get(&project) {
                p.diff.clear_lines(cx);
            }
            return true;
        }
        let Some(sel) = self.git_list_selection(project).cloned() else {
            return false;
        };
        self.set_git_cursor(project, Some(Cur::File(sel.section, sel.primary)), true);
        self.clear_selection(project, cx);
        self.focus_git_screen(window, cx);
        true
    }

    /// The tab's keys: `true` = handled (the caller stops the event). Only
    /// while focus is on the Git screen or its diff, never in a text box.
    pub(super) fn git_key(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(project) = self.git_project() else {
            return false;
        };
        let screen = self
            .git
            .keys_focus
            .as_ref()
            .is_some_and(|f| f.is_focused(window));
        let diff_focus: Option<FocusHandle> = self
            .git
            .projects
            .get(&project)
            .and_then(|p| p.nav_diff())
            .map(|s| s.read(cx).focus_handle(cx))
            .filter(|h| h.is_focused(window));
        if !screen && diff_focus.is_none() {
            return false;
        }
        let in_diff = diff_focus.is_some();
        // The sheet's Escape comes before the lists' (`showKeys`).
        if key == "Escape" && self.git.keys {
            self.toggle_git_keys(cx);
            self.focus_git_screen(window, cx);
            return true;
        }
        let live = self
            .git
            .projects
            .get(&project)
            .is_some_and(|p| matches!(p.state, Some(Repo::Live { .. })));
        if key == "Enter" {
            return live && !in_diff && self.nav_enter(project, window, cx);
        }
        let Some(action) = key_action(key) else {
            return false;
        };
        match action {
            Action::Help => {
                self.toggle_git_keys(cx);
                true
            }
            _ if !live => false,
            Action::Search => self.nav_search(project, window, cx),
            Action::Down | Action::Up => {
                let dir = if action == Action::Down { 1 } else { -1 };
                if in_diff {
                    // The diff's own ↑ ↓ scroll it; j / k send them.
                    let name = if dir == 1 { "down" } else { "up" };
                    if let Ok(k) = Keystroke::parse(name) {
                        window.dispatch_keystroke(k, cx);
                    }
                    return true;
                }
                let moved = self.nav_step(project, dir);
                cx.notify();
                moved
            }
            Action::PrevFile | Action::NextFile => {
                let dir = if action == Action::NextFile { 1 } else { -1 };
                let handled = self.nav_file_step(project, dir, in_diff, cx);
                cx.notify();
                handled
            }
            Action::Back => {
                let handled = self.nav_back(project, key == "ArrowLeft", in_diff, window, cx);
                cx.notify();
                handled
            }
        }
    }
}
