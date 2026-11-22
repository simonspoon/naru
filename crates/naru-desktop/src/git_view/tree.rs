//! The Git tab's working-tree list (task 2966), ported from the web's
//! `gitWorktree.ts` and `GitWorkingTree.tsx`: the Flat | Tree layout, the
//! collapsible sections and folders, the files filter, the 500-row cap with
//! "Show all N", and multi-select (cmd toggles, shift ranges over the
//! section's visible order) with its selection bar. The pure rules are
//! functions here (covered by `tests/git_worktree.rs`); the rest renders
//! them and keeps the state.
//!
//! Remembered, like the web's localStorage and so across projects: the
//! layout (`git-tree-mode`: `"tree"`, else flat) and which sections are open
//! (`git-wt-sections`: `{"<section key>": bool}`, default open), both in
//! `Layout::panels`. Not remembered, as the web: collapsed folders, "Show
//! all", the filter text and the selection.
//!
//! Ids: the filter `git-files-filter`; `git-wt-mode-flat` / `git-wt-mode-tree`;
//! the selection bar `git-selbar` with `git-selcount`, `git-sel-stage`,
//! `git-sel-unstage`, `git-sel-discard`, `git-sel-delete`, `git-sel-clear`;
//! per section `git-section-<key>` (the header, a toggle), `git-bulk-<key>`
//! and `git-showall-<key>`; per folder (Tree) `git-dir-<key>-<id>` with
//! `git-dir-stage-<key>-<id>` / `-unstage-` / `-discard-` / `-delete-`;
//! `git-files-empty` ("No changed files match.").

use super::diff::Selection;
use super::nav::{self, Cur};
use super::status::{Entry, Section, Target, plural};
use super::{Handler, ProjectGit, button};
use crate::panels::tagged;
use crate::{Main, theme};
use gpui::AppContext as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Context, Entity, InteractiveElement, IntoElement, Modifiers, ParentElement,
    Role, StatefulInteractiveElement, Styled, Subscription, WeakEntity, Window, div, px,
};
use gpui_component::ActiveTheme;
use gpui_component::input::{Input, InputEvent, InputState};
use naru::core::git::WriteOp;
use std::collections::{BTreeMap, HashSet};

/// Most rows one section renders before "Show all N".
pub const ROW_CAP: usize = 500;

/// Where the Flat | Tree pick lives in `Layout::panels` (`naru-git-tree-mode`).
pub const TREE_KEY: &str = "git-tree-mode";
/// Where the open sections live in `Layout::panels` (`naru-git-wt-sections`).
pub const SECTIONS_KEY: &str = "git-wt-sections";

/// Remembered Flat | Tree pick; flat unless it says "tree".
pub fn parse_tree_mode(raw: Option<&str>) -> bool {
    raw == Some("tree")
}

/// Whether `section` is open in the remembered flags (`parseOpenSections`):
/// open unless the object says `false` for it.
pub fn section_open(raw: Option<&serde_json::Value>, section: Section) -> bool {
    raw.and_then(|v| v.get(section.key()))
        .and_then(|v| v.as_bool())
        .unwrap_or(true)
}

// ---- the filter and the paths ----

/// Entries whose path (or rename source) contains `query`, case-insensitive.
pub fn filter_entries(entries: &[Entry], query: &str) -> Vec<Entry> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return entries.to_vec();
    }
    entries
        .iter()
        .filter(|e| {
            e.file.path.to_lowercase().contains(&q)
                || e.file
                    .orig_path
                    .as_deref()
                    .is_some_and(|o| o.to_lowercase().contains(&q))
        })
        .cloned()
        .collect()
}

/// `a/b/c.ts` -> dir `a/b/`, name `c.ts`; an untracked folder `a/b/` keeps
/// its trailing slash on the name (`b/`) and has dir `a/`.
pub fn split_path(path: &str) -> (String, String) {
    let is_dir = path.ends_with('/');
    let trimmed = if is_dir {
        &path[..path.len() - 1]
    } else {
        path
    };
    let (dir, name) = match trimmed.rfind('/') {
        None => ("", trimmed),
        Some(at) => (&trimmed[..=at], &trimmed[at + 1..]),
    };
    let name = if is_dir {
        format!("{name}/")
    } else {
        name.to_string()
    };
    (dir.to_string(), name)
}

/// `localeCompare` for path segments: case-insensitive first, then exact.
fn locale_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    a.to_lowercase()
        .cmp(&b.to_lowercase())
        .then_with(|| a.cmp(b))
}

// ---- the tree ----

#[derive(Clone, Debug, PartialEq)]
pub enum TreeNode {
    Dir {
        id: String,
        label: String,
        children: Vec<TreeNode>,
        entries: Vec<Entry>,
    },
    File(Entry),
}

#[derive(Default)]
struct Trie {
    dirs: BTreeMap<String, Trie>,
    files: Vec<Entry>,
}

fn to_nodes(trie: &Trie, prefix: &str) -> Vec<TreeNode> {
    let mut dirs: Vec<(&String, &Trie)> = trie.dirs.iter().collect();
    dirs.sort_by(|a, b| locale_cmp(a.0, b.0));
    let mut nodes = Vec::new();
    for (name, sub) in dirs {
        // Compact a chain of folders that each hold only one folder: `a/b/c`.
        let mut label = name.clone();
        let mut cur = sub;
        while cur.files.is_empty() && cur.dirs.len() == 1 {
            let (n, next) = cur.dirs.iter().next().expect("one dir");
            label.push('/');
            label.push_str(n);
            cur = next;
        }
        let id = format!("{prefix}{label}/");
        let children = to_nodes(cur, &id);
        let entries = collect(&children);
        nodes.push(TreeNode::Dir {
            id,
            label,
            children,
            entries,
        });
    }
    let mut files: Vec<&Entry> = trie.files.iter().collect();
    files.sort_by(|a, b| locale_cmp(&split_path(&a.file.path).1, &split_path(&b.file.path).1));
    nodes.extend(files.into_iter().map(|e| TreeNode::File(e.clone())));
    nodes
}

fn collect(nodes: &[TreeNode]) -> Vec<Entry> {
    nodes
        .iter()
        .flat_map(|n| match n {
            TreeNode::File(e) => vec![e.clone()],
            TreeNode::Dir { entries, .. } => entries.clone(),
        })
        .collect()
}

/// Group one section's entries by folder: folders first, single-child chains
/// compacted. An untracked folder entry (`dir/`) is a file-like leaf.
pub fn build_tree(entries: &[Entry]) -> Vec<TreeNode> {
    let mut root = Trie::default();
    for e in entries {
        let (dir, _) = split_path(&e.file.path);
        let mut at = &mut root;
        for seg in dir.split('/').filter(|s| !s.is_empty()) {
            at = at.dirs.entry(seg.to_string()).or_default();
        }
        at.files.push(e.clone());
    }
    to_nodes(&root, "")
}

// ---- rows ----

#[derive(Clone, Debug, PartialEq)]
pub enum Row {
    Dir {
        id: String,
        label: String,
        depth: usize,
        entries: Vec<Entry>,
        open: bool,
    },
    File {
        entry: Entry,
        depth: usize,
    },
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SectionRows {
    pub rows: Vec<Row>,
    /// File rows left out by the cap.
    pub hidden: usize,
    /// Paths of the rendered file rows, in order (the range-select order).
    pub visible: Vec<String>,
}

/// The collapsed-folder key of a folder row.
pub fn dir_key(section: Section, id: &str) -> String {
    format!("{}\0{id}", section.key())
}

/// The rows one section renders. Flat keeps git's order; tree groups by
/// folder. At most `cap` file rows are produced unless `show_all`; a
/// collapsed folder's files are not rendered and not counted as hidden.
pub fn section_rows(
    section: Section,
    entries: &[Entry],
    tree: bool,
    collapsed: &HashSet<String>,
    show_all: bool,
    cap: usize,
) -> SectionRows {
    let mut out = SectionRows::default();
    let add_file = |out: &mut SectionRows, entry: &Entry, depth: usize| {
        if !(show_all || out.visible.len() < cap) {
            out.hidden += 1;
            return;
        }
        out.rows.push(Row::File {
            entry: entry.clone(),
            depth,
        });
        out.visible.push(entry.file.path.clone());
    };
    if !tree {
        for e in entries {
            add_file(&mut out, e, 0);
        }
        return out;
    }
    fn walk(
        section: Section,
        nodes: &[TreeNode],
        depth: usize,
        collapsed: &HashSet<String>,
        out: &mut SectionRows,
        add_file: &dyn Fn(&mut SectionRows, &Entry, usize),
    ) {
        for n in nodes {
            match n {
                TreeNode::File(e) => add_file(out, e, depth),
                TreeNode::Dir {
                    id,
                    label,
                    children,
                    entries,
                } => {
                    let open = !collapsed.contains(&dir_key(section, id));
                    out.rows.push(Row::Dir {
                        id: id.clone(),
                        label: label.clone(),
                        depth,
                        entries: entries.clone(),
                        open,
                    });
                    if open {
                        walk(section, children, depth + 1, collapsed, out, add_file);
                    }
                }
            }
        }
    }
    walk(
        section,
        &build_tree(entries),
        0,
        collapsed,
        &mut out,
        &add_file,
    );
    out
}

// ---- selection ----

/// A multi-select inside one section. Identity is (section, path): the same
/// path can be in Staged and in Changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sel {
    pub section: Section,
    pub paths: Vec<String>,
    pub anchor: String,
    /// The path whose diff is shown.
    pub primary: String,
}

pub fn select_one(section: Section, path: &str) -> Sel {
    Sel {
        section,
        paths: vec![path.to_string()],
        anchor: path.to_string(),
        primary: path.to_string(),
    }
}

/// What a click on a file row does. Plain selects one; `toggle` (cmd/ctrl)
/// adds or removes it; `range` (shift) extends from the anchor over
/// `visible`, the section's rendered order. A selection never spans sections:
/// anything from another section starts over.
pub fn click_select(
    sel: Option<&Sel>,
    section: Section,
    path: &str,
    visible: &[String],
    toggle: bool,
    range: bool,
) -> Option<Sel> {
    let same = sel.filter(|s| s.section == section);
    if range && let Some(s) = same {
        let a = visible.iter().position(|p| *p == s.anchor);
        let b = visible.iter().position(|p| p == path);
        return Some(match (a, b) {
            (Some(a), Some(b)) => {
                let (lo, hi) = if a < b { (a, b) } else { (b, a) };
                Sel {
                    section,
                    paths: visible[lo..=hi].to_vec(),
                    anchor: s.anchor.clone(),
                    primary: path.to_string(),
                }
            }
            _ => select_one(section, path),
        });
    }
    if toggle && let Some(s) = same {
        if s.paths.iter().any(|p| p == path) {
            let rest: Vec<String> = s.paths.iter().filter(|p| *p != path).cloned().collect();
            let last = rest.last()?.clone();
            let primary = if s.primary == path {
                last
            } else {
                s.primary.clone()
            };
            return Some(Sel {
                section,
                paths: rest,
                anchor: primary.clone(),
                primary,
            });
        }
        let mut paths = s.paths.clone();
        paths.push(path.to_string());
        return Some(Sel {
            section,
            paths,
            anchor: path.to_string(),
            primary: path.to_string(),
        });
    }
    Some(select_one(section, path))
}

fn entries_in(sections: &[(Section, Vec<Entry>)], s: Section) -> &[Entry] {
    sections
        .iter()
        .find(|(k, _)| *k == s)
        .map(|(_, e)| e.as_slice())
        .unwrap_or(&[])
}

/// The selection after the file list changed: paths that left the section are
/// dropped. A lone selected file that moved to another section is followed
/// there.
pub fn reconcile_selection(sel: Option<&Sel>, sections: &[(Section, Vec<Entry>)]) -> Option<Sel> {
    let sel = sel?;
    let here = entries_in(sections, sel.section);
    let kept: Vec<String> = sel
        .paths
        .iter()
        .filter(|p| here.iter().any(|e| &e.file.path == *p))
        .cloned()
        .collect();
    if kept.len() == sel.paths.len() {
        return Some(sel.clone());
    }
    if kept.is_empty() {
        if sel.paths.len() == 1 {
            let path = &sel.paths[0];
            let to = sections.iter().map(|(k, _)| *k).find(|k| {
                *k != sel.section
                    && entries_in(sections, *k)
                        .iter()
                        .any(|e| &e.file.path == path)
            });
            if let Some(to) = to {
                return Some(select_one(to, path));
            }
        }
        return None;
    }
    Some(narrow(sel, kept))
}

fn narrow(sel: &Sel, kept: Vec<String>) -> Sel {
    let primary = if kept.contains(&sel.primary) {
        sel.primary.clone()
    } else {
        kept.last().expect("not empty").clone()
    };
    let anchor = if kept.contains(&sel.anchor) {
        sel.anchor.clone()
    } else {
        primary.clone()
    };
    Sel {
        section: sel.section,
        paths: kept,
        anchor,
        primary,
    }
}

/// A multi-selection restricted to the rows on screen, so a bar count, a
/// button label, the confirm plan and the request all name the same files. A
/// lone selection is left alone.
pub fn prune_to_visible(
    sel: Option<&Sel>,
    visible: &dyn Fn(Section) -> Vec<String>,
) -> Option<Sel> {
    let sel = sel?;
    if sel.paths.len() < 2 {
        return Some(sel.clone());
    }
    let on = visible(sel.section);
    let kept: Vec<String> = sel
        .paths
        .iter()
        .filter(|p| on.contains(p))
        .cloned()
        .collect();
    if kept.len() == sel.paths.len() {
        return Some(sel.clone());
    }
    if kept.is_empty() {
        return None;
    }
    Some(narrow(sel, kept))
}

// ---- state ----

/// What one project's list holds besides the remembered layout.
#[derive(Default)]
pub(super) struct ListState {
    pub sel: Option<Sel>,
    pub collapsed: HashSet<String>,
    pub show_all: HashSet<Section>,
    pub query: String,
    pub filter: Option<Entity<InputState>>,
    _sub: Option<Subscription>,
}

/// One section's entries as shown (filtered), with its rows.
pub(super) struct Shown {
    pub section: Section,
    pub entries: Vec<Entry>,
    pub rows: SectionRows,
}

/// Every section as the list shows it.
pub(super) fn shown(
    list: &ListState,
    tree: bool,
    sections: &[(Section, Vec<Entry>)],
) -> Vec<Shown> {
    sections
        .iter()
        .map(|(section, all)| {
            let entries = filter_entries(all, &list.query);
            let rows = section_rows(
                *section,
                &entries,
                tree,
                &list.collapsed,
                list.show_all.contains(section),
                ROW_CAP,
            );
            Shown {
                section: *section,
                entries,
                rows,
            }
        })
        .collect()
}

/// A selection pruned to the shown rows.
pub(super) fn pruned(sel: Option<&Sel>, shown: &[Shown]) -> Option<Sel> {
    prune_to_visible(sel, &|s| {
        shown
            .iter()
            .find(|x| x.section == s)
            .map(|x| x.rows.visible.clone())
            .unwrap_or_default()
    })
}

impl Main {
    /// Whether the list is the folder tree (the layout's pick).
    pub fn git_tree_mode(&self) -> bool {
        parse_tree_mode(self.layout.panels.get(TREE_KEY).and_then(|v| v.as_str()))
    }

    /// Whether `section` is open (the layout's flags).
    pub fn git_section_open(&self, section: Section) -> bool {
        section_open(self.layout.panels.get(SECTIONS_KEY), section)
    }

    /// The selection of `project`'s list (one path is the plain pick).
    pub fn git_list_selection(&self, project: i64) -> Option<&Sel> {
        self.git.projects.get(&project)?.list.sel.as_ref()
    }

    /// The paths `project`'s list renders in `section`, in order.
    pub fn git_visible_paths(&self, project: i64, section: Section) -> Vec<String> {
        let Some(p) = self.git.projects.get(&project) else {
            return Vec::new();
        };
        let Some((_, view)) = p.view() else {
            return Vec::new();
        };
        let sections = super::status::split_sections(&view.files);
        shown(&p.list, self.git_tree_mode(), &sections)
            .into_iter()
            .find(|s| s.section == section)
            .map(|s| s.rows.visible)
            .unwrap_or_default()
    }

    /// The files filter's text on `project`'s tab.
    pub fn git_filter(&self, project: i64) -> &str {
        self.git
            .projects
            .get(&project)
            .map_or("", |p| p.list.query.as_str())
    }

    /// Makes the filter box once (it needs a window).
    pub(super) fn ensure_filter(
        &mut self,
        project: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = self.git.projects.get_mut(&project) else {
            return;
        };
        if p.list.filter.is_some() {
            return;
        }
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Filter changed files"));
        p.list._sub = Some(
            cx.subscribe_in(&input, window, move |this, input, e, _, cx| {
                if matches!(e, InputEvent::Change) {
                    let text = input.read(cx).value().to_string();
                    this.set_filter(project, text, cx);
                }
            }),
        );
        p.list.filter = Some(input);
    }

    fn set_filter(&mut self, project: i64, text: String, cx: &mut Context<Self>) {
        let Some(p) = self.git.projects.get_mut(&project) else {
            return;
        };
        if p.list.query == text {
            return;
        }
        p.list.query = text;
        self.prune_selection(project, cx);
        cx.notify();
    }

    /// Drops a multi-selection's rows that are no longer on screen (filter,
    /// folder collapse, layout switch, row cap).
    pub(super) fn prune_selection(&mut self, project: i64, cx: &mut Context<Self>) {
        let tree = self.git_tree_mode();
        let Some(p) = self.git.projects.get(&project) else {
            return;
        };
        let Some((_, view)) = p.view() else {
            return;
        };
        let sections = super::status::split_sections(&view.files);
        let next = pruned(p.list.sel.as_ref(), &shown(&p.list, tree, &sections));
        if next != p.list.sel {
            self.set_list_sel(project, next, cx);
        }
    }

    /// Flat | Tree, remembered.
    fn set_tree_mode(&mut self, tree: bool, cx: &mut Context<Self>) {
        self.layout.panels.insert(
            TREE_KEY.to_string(),
            serde_json::Value::String(if tree { "tree" } else { "flat" }.into()),
        );
        self.save();
        let projects: Vec<i64> = self.git.projects.keys().copied().collect();
        for project in projects {
            self.prune_selection(project, cx);
        }
        cx.notify();
    }

    /// Opens or closes a section, remembered.
    pub(super) fn toggle_section(&mut self, section: Section, cx: &mut Context<Self>) {
        let open = !self.git_section_open(section);
        let map = self
            .layout
            .panels
            .entry(SECTIONS_KEY.to_string())
            .or_insert_with(|| serde_json::json!({}));
        if !map.is_object() {
            *map = serde_json::json!({});
        }
        map[section.key()] = serde_json::Value::Bool(open);
        self.save();
        cx.notify();
    }

    pub(super) fn toggle_git_dir(
        &mut self,
        project: i64,
        section: Section,
        id: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = self.git.projects.get_mut(&project) else {
            return;
        };
        let key = dir_key(section, id);
        if !p.list.collapsed.remove(&key) {
            p.list.collapsed.insert(key);
        }
        self.prune_selection(project, cx);
        cx.notify();
    }

    fn show_all_rows(&mut self, project: i64, section: Section, cx: &mut Context<Self>) {
        if let Some(p) = self.git.projects.get_mut(&project) {
            p.list.show_all.insert(section);
            cx.notify();
        }
    }

    /// A click on a file row: pick, toggle (cmd / ctrl) or range (shift).
    pub(super) fn click_file(
        &mut self,
        project: i64,
        section: Section,
        path: &str,
        mods: Modifiers,
        cx: &mut Context<Self>,
    ) {
        let tree = self.git_tree_mode();
        let Some(p) = self.git.projects.get(&project) else {
            return;
        };
        let Some((_, view)) = p.view() else {
            return;
        };
        let sections = super::status::split_sections(&view.files);
        let all = shown(&p.list, tree, &sections);
        let visible = all
            .iter()
            .find(|s| s.section == section)
            .map(|s| s.rows.visible.as_slice())
            .unwrap_or(&[]);
        let next = click_select(
            p.list.sel.as_ref(),
            section,
            path,
            visible,
            mods.platform || mods.control,
            mods.shift,
        );
        self.set_list_sel(project, next, cx);
        self.set_git_cursor(project, Some(Cur::File(section, path.to_string())), false);
    }

    /// Clears the selection bar's selection (and the diff with it).
    pub(super) fn clear_selection(&mut self, project: i64, cx: &mut Context<Self>) {
        self.set_list_sel(project, None, cx);
    }
}

// ---- render ----

/// The Flat | Tree segment and the filter box (`.git-wt-toolbar`).
pub(super) fn toolbar(
    main: &WeakEntity<Main>,
    list: &ListState,
    tree: bool,
    cx: &App,
) -> AnyElement {
    let chip = |id: &'static str, text: &'static str, on: bool, to_tree: bool| {
        let main = main.clone();
        let label = if on {
            format!("{text} (selected)")
        } else {
            text.to_string()
        };
        let tag = tagged(id.to_string(), label);
        let el = if on {
            super::filled(theme::button(tag, false, false, cx), cx)
        } else {
            theme::button(tag, false, true, cx)
        };
        el.flex_none()
            .cursor_pointer()
            .on_click(move |_, _, cx| {
                main.update(cx, |m, cx| m.set_tree_mode(to_tree, cx)).ok();
            })
            .child(text)
    };
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap_2()
        .children(list.filter.as_ref().map(|input| {
            div()
                .flex_1()
                .min_w(px(0.))
                .debug_selector(|| "git-files-filter".to_string())
                .child(
                    Input::new(input)
                        .accessibility_id("git-files-filter")
                        .aria_label("Filter changed files"),
                )
        }))
        .child(
            div()
                .flex_none()
                .flex()
                .gap_1()
                .child(chip("git-wt-mode-flat", "Flat", !tree, false))
                .child(chip("git-wt-mode-tree", "Tree", tree, true)),
        )
        .into_any_element()
}

/// The verbs a section's rows carry: `(verb, glyph/word, op, danger)`.
fn verbs(section: Section) -> &'static [(&'static str, &'static str, WriteOp, bool)] {
    match section {
        Section::Staged => &[("Unstage", "−", WriteOp::Unstage, false)],
        Section::Changes => &[
            ("Stage", "+", WriteOp::Stage, false),
            ("Discard", "↶", WriteOp::Discard, true),
        ],
        Section::Untracked => &[
            ("Stage", "+", WriteOp::Stage, false),
            ("Delete", "✕", WriteOp::Discard, true),
        ],
        Section::Conflicts => &[],
    }
}

fn op_word(op: WriteOp) -> &'static str {
    match op {
        WriteOp::Stage => "stage",
        WriteOp::Unstage => "unstage",
        WriteOp::Discard => "discard",
    }
}

/// `subjectOf`: the path of one, else "N files".
fn subject_of(entries: &[Entry]) -> String {
    match entries {
        [one] => one.file.path.clone(),
        _ => plural(entries.len(), "file"),
    }
}

fn paths_of(entries: &[Entry]) -> Target {
    Target::Paths(entries.iter().map(|e| e.file.path.clone()).collect())
}

/// The selection bar: how many, the section's buttons on all of them, Clear.
fn selbar(
    main: &WeakEntity<Main>,
    project: i64,
    sel: &Sel,
    entries: &[Entry],
    act: &dyn Fn(WriteOp, Target) -> Option<Handler>,
    cx: &App,
) -> AnyElement {
    let pal = theme::palette(cx);
    let count = format!("{} selected", sel.paths.len());
    let subject = subject_of(entries);
    let clear = main.clone();
    tagged("git-selbar".to_string(), count.clone())
        .role(Role::Group)
        .flex_none()
        .flex()
        .items_center()
        .gap_2()
        .px(px(8.))
        .py(px(4.))
        .bg(pal.surface_raised)
        .border_1()
        .border_color(pal.border)
        .rounded(theme::tokens::RADIUS_SM)
        .child(
            tagged("git-selcount".to_string(), count.clone())
                .role(Role::Label)
                .text_size(theme::tokens::TEXT_SM)
                .child(count),
        )
        .children(verbs(sel.section).iter().map(|(verb, _, op, danger)| {
            button(
                format!("git-sel-{}", verb.to_lowercase()),
                format!("{verb} {subject}"),
                verb,
                *danger,
                act(*op, paths_of(entries)),
                cx,
            )
        }))
        .child(button(
            "git-sel-clear".into(),
            "Clear".into(),
            "Clear",
            false,
            Some(Box::new(move |_, cx| {
                clear
                    .update(cx, |m, cx| m.clear_selection(project, cx))
                    .ok();
            })),
            cx,
        ))
        .into_any_element()
}

/// What `render_list` needs of the tab.
pub(super) struct ListIn<'a> {
    pub main: &'a WeakEntity<Main>,
    pub project: i64,
    pub p: &'a ProjectGit,
    pub sections: &'a [(Section, Vec<Entry>)],
    pub tree: bool,
    pub has_conflicts: bool,
    pub operation: Option<&'a str>,
    /// The commit box, drawn under the Staged section.
    pub commit: Option<AnyElement>,
}

/// The toolbar, the selection bar and the scrolling list of sections.
pub(super) fn render_list(
    i: ListIn,
    state: &Main,
    act: &dyn Fn(WriteOp, Target) -> Option<Handler>,
    cx: &App,
) -> (AnyElement, Vec<AnyElement>) {
    let ListIn {
        main,
        project,
        p,
        sections,
        tree,
        has_conflicts,
        operation,
        mut commit,
    } = i;
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    let pal = theme::palette(cx);
    let all = shown(&p.list, tree, sections);
    let filter_active = !p.list.query.trim().is_empty();
    let sel = p.list.sel.as_ref();
    let multi = sel.filter(|s| s.paths.len() > 1);
    let multi_entries: Vec<Entry> = multi
        .map(|s| {
            let here = entries_in(sections, s.section);
            s.paths
                .iter()
                .filter_map(|path| here.iter().find(|e| &e.file.path == path).cloned())
                .collect()
        })
        .unwrap_or_default();

    let mut body = div()
        .id("git-files")
        .track_scroll(&p.scroll)
        .flex_1()
        .min_h(px(0.))
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap_2()
        // `.git-wt-scroll`: a `--surface` card with a hairline border.
        .bg(pal.surface)
        .border_1()
        .border_color(pal.hairline)
        .rounded(theme::tokens::RADIUS_MD);
    let note = |id: &'static str, text: &'static str| {
        tagged(id.to_string(), text)
            .role(Role::Label)
            .text_color(muted)
            .child(text)
    };
    let any_shown = all.iter().any(|s| !s.entries.is_empty());
    if sections.iter().all(|(_, e)| e.is_empty()) {
        body = body.child(note("git-clean", "Working tree clean — no changed files."));
    } else if !any_shown {
        body = body.child(note("git-files-empty", "No changed files match."));
    }
    for s in &all {
        // The commit box sits under the Staged section, shown or not.
        if s.section == Section::Changes {
            body = body.children(commit.take());
        }
        if s.entries.is_empty() {
            continue;
        }
        let key = s.section.key();
        let open = state.git_section_open(s.section);
        let paths: Vec<String> = s.entries.iter().map(|e| e.file.path.clone()).collect();
        let bulk =
            super::status::bulk_action_filtered(s.section, &paths, filter_active, has_conflicts)
                .map(|(label, target)| {
                    let op = if s.section == Section::Staged {
                        WriteOp::Unstage
                    } else {
                        WriteOp::Stage
                    };
                    // Bulk unstage mid-merge would drop cleanly merged files.
                    let mid = s.section == Section::Staged && operation.is_some();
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
        let title = format!("{} ({})", s.section.title(), s.entries.len());
        let toggle = main.clone();
        let section = s.section;
        let at_head = p.nav.is(&Cur::Section(section));
        let head_label = if open {
            title.clone()
        } else {
            format!("{title} (collapsed)")
        };
        let mut group = div().flex().flex_col().gap_1().child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    tagged(format!("git-section-{key}"), head_label)
                        .role(Role::Heading)
                        .relative()
                        .flex()
                        .gap_1()
                        .cursor_pointer()
                        .font_weight(gpui::FontWeight::BOLD)
                        .when(at_head, |d| d.shadow(vec![nav::ring(cx)]))
                        .on_click(move |_, _, cx| {
                            toggle
                                .update(cx, |m, cx| {
                                    m.set_git_cursor(project, Some(Cur::Section(section)), false);
                                    m.toggle_section(section, cx)
                                })
                                .ok();
                        })
                        .children(at_head.then(|| nav::reveal(&p.nav, &p.scroll)))
                        .child(
                            div()
                                .text_color(pal.muted)
                                .child(if open { "▾" } else { "▸" }),
                        )
                        .child(title),
                )
                .children(bulk),
        );
        if open {
            if s.section == Section::Conflicts {
                group = group.child(
                    div()
                        .text_color(muted)
                        .child("Resolve in the terminal, then stage."),
                );
            }
            for row in &s.rows.rows {
                group = group.child(match row {
                    Row::File { entry, depth } => {
                        let in_sel = sel.is_some_and(|x| {
                            x.section == entry.section && x.paths.contains(&entry.file.path)
                        });
                        let primary = sel.is_some_and(|x| {
                            x.section == entry.section && x.primary == entry.file.path
                        });
                        let many = multi.is_some() && in_sel;
                        let targets: Vec<Entry> = if many {
                            multi_entries.clone()
                        } else {
                            vec![entry.clone()]
                        };
                        let at = p.nav.is(&Cur::File(entry.section, entry.file.path.clone()));
                        file_row(
                            main,
                            project,
                            entry,
                            *depth,
                            tree,
                            primary || in_sel,
                            many,
                            &targets,
                            at.then(|| nav::reveal(&p.nav, &p.scroll).into_any_element()),
                            act,
                            cx,
                        )
                    }
                    Row::Dir {
                        id,
                        label,
                        depth,
                        entries,
                        open,
                    } => dir_row(
                        main,
                        project,
                        s.section,
                        id,
                        label,
                        *depth,
                        *open,
                        entries,
                        p.nav
                            .is(&Cur::Dir(s.section, id.clone()))
                            .then(|| nav::reveal(&p.nav, &p.scroll).into_any_element()),
                        act,
                        cx,
                    ),
                });
            }
            if s.rows.hidden > 0 {
                let more = main.clone();
                let n = s.entries.len();
                group = group.child(button(
                    format!("git-showall-{key}"),
                    format!("Show all {n}"),
                    &format!("Show all {n}"),
                    false,
                    Some(Box::new(move |_, cx| {
                        more.update(cx, |m, cx| m.show_all_rows(project, section, cx))
                            .ok();
                    })),
                    cx,
                ));
            }
        }
        body = body.child(group);
    }

    let bar = multi.map(|s| selbar(main, project, s, &multi_entries, act, cx));
    let mut head = vec![toolbar(main, &p.list, tree, cx)];
    head.extend(bar);
    (body.into_any_element(), head)
}

/// One changed file in one section: badge, name, status word and its
/// buttons. Its label is the path and the word, which loki reads. A row in a
/// multi-selection acts on the whole selection (`targets`).
#[allow(clippy::too_many_arguments)]
fn file_row(
    main: &WeakEntity<Main>,
    project: i64,
    e: &Entry,
    depth: usize,
    tree: bool,
    picked: bool,
    many: bool,
    targets: &[Entry],
    cursor: Option<AnyElement>,
    act: &dyn Fn(WriteOp, Target) -> Option<Handler>,
    cx: &App,
) -> AnyElement {
    use super::status;
    let theme = cx.theme();
    let key = e.section.key();
    let path = e.file.path.clone();
    let word = status::status_word(e);
    let word = if e.section == Section::Conflicts {
        format!("conflict · {word}")
    } else {
        word
    };
    // Tree rows show the name under their folder; a rename shows both ends.
    let name = if tree && e.file.orig_path.is_none() {
        split_path(&path).1
    } else {
        status::file_label(&e.file)
    };
    let subject = subject_of(targets);
    let mut buttons: Vec<AnyElement> = Vec::new();
    for (verb, glyph, op, danger) in verbs(e.section) {
        buttons.push(button(
            format!("git-{}-{key}-{path}", op_word(*op)),
            format!("{verb} {subject}"),
            glyph,
            *danger,
            act(*op, paths_of(targets)),
            cx,
        ));
    }
    let pal = theme::palette(cx);
    let tone = match status::tone_of(e) {
        status::BadgeTone::Modified => pal.amber,
        status::BadgeTone::Added | status::BadgeTone::Untracked => pal.green,
        status::BadgeTone::Deleted | status::BadgeTone::Conflict => pal.red,
        status::BadgeTone::Renamed | status::BadgeTone::Copied => pal.cyan,
        status::BadgeTone::Typechange => pal.violet,
        status::BadgeTone::Unknown => pal.muted,
    };
    let (raised, hover) = (pal.surface_raised, pal.surface_hover);
    // `.git-wt-badge`: a 1.3rem mono box outlined in its own colour (dashed for
    // an untracked file); `.git-wt-name` mono in `--text-h`; `.git-wt-word`
    // .72rem muted.
    let badge = div()
        .w(px(20.8))
        .flex_none()
        .flex()
        .justify_center()
        .rounded(theme::tokens::RADIUS_SM)
        .border_1()
        .border_color(tone)
        .when(e.section == Section::Untracked, |d| d.border_dashed())
        .font_family(theme::tokens::FONT_MONO)
        .text_size(px(12.5))
        .font_weight(gpui::FontWeight::BOLD)
        .text_color(tone)
        .child(status::badge_of(e).to_string());
    let label = format!("{name} {word}");
    let label = if many {
        format!("{label} (selected)")
    } else {
        label
    };
    let (section, click_path) = (e.section, path.clone());
    let main = main.clone();
    tagged(format!("git-file-{key}-{path}"), label)
        .role(Role::Row)
        .flex()
        .items_center()
        .gap(px(7.))
        .pl(px(8. + 14. * depth as f32))
        .pr(px(8.))
        .py(px(3.5))
        .text_size(theme::tokens::TEXT_SM)
        .relative()
        .when(picked, move |d| d.bg(raised))
        .when(cursor.is_some(), |d| d.shadow(vec![nav::ring(cx)]))
        .hover(move |s| s.bg(hover))
        .cursor_pointer()
        .children(cursor)
        .on_click(move |ev, _, cx| {
            let mods = ev.modifiers();
            main.update(cx, |m, cx| {
                m.click_file(project, section, &click_path, mods, cx)
            })
            .ok();
        })
        .child(badge)
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .truncate()
                .font_family(theme::tokens::FONT_MONO)
                .text_color(pal.text_h)
                .child(name),
        )
        .when(e.file.submodule, |d| {
            d.child(div().text_color(theme.muted_foreground).child("submodule"))
        })
        .child(
            div()
                .flex_none()
                .text_size(px(11.5))
                .text_color(theme.muted_foreground)
                .child(word),
        )
        .child(div().flex_none().flex().gap_1().children(buttons))
        .into_any_element()
}

/// A folder row (Tree layout): chevron, name, file count, and the section's
/// buttons on the folder's entries, labelled `folder <id> (N files)`.
#[allow(clippy::too_many_arguments)]
fn dir_row(
    main: &WeakEntity<Main>,
    project: i64,
    section: Section,
    id: &str,
    label: &str,
    depth: usize,
    open: bool,
    entries: &[Entry],
    cursor: Option<AnyElement>,
    act: &dyn Fn(WriteOp, Target) -> Option<Handler>,
    cx: &App,
) -> AnyElement {
    let pal = theme::palette(cx);
    let key = section.key();
    let subject = format!("folder {id} ({})", plural(entries.len(), "file"));
    let buttons = verbs(section).iter().map(|(verb, glyph, op, danger)| {
        button(
            format!("git-dir-{}-{key}-{id}", op_word(*op)),
            format!("{verb} {subject}"),
            glyph,
            *danger,
            act(*op, paths_of(entries)),
            cx,
        )
    });
    let (main, toggle_id) = (main.clone(), id.to_string());
    let hover = pal.surface_hover;
    let text = format!("{label}/");
    tagged(
        format!("git-dir-{key}-{id}"),
        format!("{text} {}", if open { "(expanded)" } else { "(collapsed)" }),
    )
    .role(Role::Row)
    .flex()
    .items_center()
    .gap(px(7.))
    .pl(px(8. + 14. * depth as f32))
    .pr(px(8.))
    .py(px(3.5))
    .text_size(theme::tokens::TEXT_SM)
    .relative()
    .when(cursor.is_some(), |d| d.shadow(vec![nav::ring(cx)]))
    .hover(move |s| s.bg(hover))
    .cursor_pointer()
    .children(cursor)
    .on_click(move |_, _, cx| {
        main.update(cx, |m, cx| {
            m.set_git_cursor(project, Some(Cur::Dir(section, toggle_id.clone())), false);
            m.toggle_git_dir(project, section, &toggle_id, cx)
        })
        .ok();
    })
    .child(
        div()
            .flex_none()
            .text_color(pal.muted)
            .child(if open { "▾" } else { "▸" }),
    )
    .child(
        div()
            .flex_1()
            .min_w(px(0.))
            .truncate()
            .font_family(theme::tokens::FONT_MONO)
            .text_color(pal.text_h)
            .child(text),
    )
    .child(
        div()
            .flex_none()
            .text_size(px(11.5))
            .text_color(pal.muted)
            .child(entries.len().to_string()),
    )
    .child(div().flex_none().flex().gap_1().children(buttons))
    .into_any_element()
}

/// The diff's `Selection` of a list selection: its primary.
pub(super) fn primary_of(sel: Option<&Sel>) -> Option<Selection> {
    sel.map(|s| Selection {
        section: s.section,
        path: s.primary.clone(),
    })
}
