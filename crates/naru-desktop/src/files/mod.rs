//! The project's Files tab (`projects/<id>/files`, task 2919): the project's
//! folder (its `local_path`) as a lazily expanding tree on the left and the
//! open file, read-only and monospace, on the right. See `docs/desktop.md`,
//! "Files (phase 9)".
//!
//! The reads are the core functions behind the web's routes:
//! `core::files::tree_level` (what `GET /api/projects/<id>/files/tree` lists:
//! excluded directories left out, directories first, a per-directory cap) one
//! level per expand, and `core::files::read_file` for a file. Both touch the
//! disk, so they run on the background executor, never on the UI thread; the
//! project's `local_path` comes through the data thread.
//!
//! What a project's tab holds (its expanded directories, the open file) is
//! kept per project in [`Files`], so it survives a tab switch and a trip to
//! another project. The tree's width is one setting for every project (the
//! web's `filesTreeWidth.ts`), kept in the layout file.

pub mod editor;
pub mod find;
pub mod panes;
pub mod preview;
pub mod quick_open;
pub mod quit;
pub mod search;
pub mod syntax;
pub mod tabs;
pub mod tree;
pub mod tree_ops;
pub mod watch;

use crate::panels::tagged;
use crate::{Main, route};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Bounds, Context, ExternalPaths, FocusHandle,
    InteractiveElement, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    ParentElement, Pixels, Role, SharedString, StatefulInteractiveElement, Styled,
    UniformListScrollHandle, WeakEntity, Window, canvas, div, px, uniform_list,
};
use gpui_component::ActiveTheme;
use gpui_component::input::Escape;
use naru::core::files::{read_file, tree_level};
use naru::core::{FileContentView, Project, ProjectFileNames};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use tabs::{TabRect, TabsState};
use tree::{Level, Row};
use tree_ops::{DraggedEntry, EntryGhost, Line};

/// The route suffix of this tab.
pub const TAB: &str = "files";

/// Where the tree's width lives in `Layout::panels`.
const WIDTH_KEY: &str = "files-tree-width";

/// Where the editor's soft wrap lives in `Layout::panels` (one setting for
/// every project, like the web's `wordWrap.ts`).
const WRAP_KEY: &str = "files-word-wrap";

/// The room the file view keeps when the tree is dragged wide.
const VIEW_MIN_W: f32 = 320.;

/// The drag handle's width.
const HANDLE_W: f32 = 6.;

/// `.files-tree li`: .25rem padding around a .85rem line at 1.5.
const ROW_H: f32 = 28.;
const LINE_H: f32 = 18.;

/// How much of a file its accessibility label carries.
const LABEL_CHARS: usize = 2000;

/// Where a project's folder stands.
#[derive(Clone, Debug, PartialEq)]
enum Root {
    Loading,
    /// Reading the project failed.
    Failed(String),
    /// The project has no `local_path`.
    NoPath,
    /// `local_path` is set but is not a readable directory.
    Dead(String),
    Live(String),
}

/// The open file.
#[derive(Clone)]
enum View {
    Loading,
    Failed(String),
    Text {
        view: FileContentView,
        lines: Arc<Vec<SharedString>>,
    },
}

/// One open file (a path in some pane's strip): what was read of it, its
/// editor when it is editable (task 2920) and its read-only scroll. Kept per
/// path, so the same file open in both panes is one document.
struct Doc {
    view: View,
    editor: Option<editor::OpenEditor>,
    scroll: UniformListScrollHandle,
    /// The scroll of the read-only copy in the unfocused pane (its own, so
    /// two lists never share one handle).
    alt_scroll: UniformListScrollHandle,
    /// The editor's text as display lines for that mirror, with the editor's
    /// edit counter it was built at; rebuilt only when the counter moves.
    mirror: RefCell<Option<(u64, Arc<Vec<SharedString>>)>>,
    /// The preview's toggle, decoded image, zoom and caches (task 2926).
    preview: preview::DocPreview,
}

impl Doc {
    fn loading() -> Self {
        Doc {
            view: View::Loading,
            editor: None,
            scroll: UniformListScrollHandle::new(),
            alt_scroll: UniformListScrollHandle::new(),
            mirror: RefCell::new(None),
            preview: preview::DocPreview::default(),
        }
    }
}

/// What one project's Files tab holds.
struct ProjectFiles {
    root: Root,
    /// Listings by directory path relative to the root (`""` is the root).
    levels: HashMap<String, Level>,
    expanded: BTreeSet<String>,
    /// The open tabs and the split (task 2922); kept in the layout file.
    tabs: TabsState,
    /// A document per `tabs::open_paths`; closing a path's last tab drops it.
    docs: HashMap<String, Doc>,
    /// Closing would lose a dirty file's draft: the guard is up for it.
    guard: Option<panes::Guard>,
    /// Whether a restored split has been checked against the room (the room
    /// is unknown until the screen has been painted).
    folded: bool,
    /// The tab context menu, while open.
    menu: Option<panes::TabMenu>,
    /// Bumped by every refresh; an answer for an earlier one is dropped.
    refresh: u64,
    tree_scroll: UniformListScrollHandle,
    /// The last file listing the quick open box read (task 2924).
    names: Option<ProjectFileNames>,
    /// The project search panel, once opened (task 2924).
    search: Option<search::SearchPanel>,
    /// A search result's file and 1-based line, waiting for its editor.
    landing: Option<(String, u32)>,
    /// The tree's operations (task 2923): the open inline row, the menu.
    ops: tree_ops::TreeOps,
}

impl ProjectFiles {
    fn new() -> Self {
        Self::restored(tabs::empty())
    }

    /// A tab with `tabs` open (read from the layout), every file still to be
    /// read.
    fn restored(tabs: TabsState) -> Self {
        let docs = tabs::open_paths(&tabs)
            .into_iter()
            .map(|path| (path, Doc::loading()))
            .collect();
        ProjectFiles {
            root: Root::Loading,
            levels: HashMap::new(),
            expanded: BTreeSet::new(),
            tabs,
            docs,
            guard: None,
            folded: false,
            menu: None,
            refresh: 0,
            tree_scroll: UniformListScrollHandle::new(),
            names: None,
            search: None,
            landing: None,
            ops: tree_ops::TreeOps::default(),
        }
    }

    /// The focused pane's active path.
    fn active_path(&self) -> Option<&str> {
        tabs::pane_of(&self.tabs, self.tabs.focused)?
            .active
            .as_deref()
    }

    /// The focused pane's active document.
    fn active_doc(&self) -> Option<&Doc> {
        self.docs.get(self.active_path()?)
    }

    /// The focused pane's active file's editor, when it is in one.
    fn active_editor(&self) -> Option<&editor::OpenEditor> {
        self.active_doc()?.editor.as_ref()
    }

    fn active_editor_mut(&mut self) -> Option<&mut editor::OpenEditor> {
        let path = self.active_path()?.to_string();
        self.docs.get_mut(&path)?.editor.as_mut()
    }

    /// Whether `path` has unsaved edits.
    fn is_dirty(&self, path: &str) -> bool {
        self.docs
            .get(path)
            .and_then(|d| d.editor.as_ref())
            .is_some_and(|ed| ed.dirty)
    }
}

/// What `Main` holds for the Files tab.
#[derive(Default)]
pub struct Files {
    /// A quit the guard let through (task 2967): the app is on its way out.
    quitting: bool,
    projects: HashMap<i64, ProjectFiles>,
    /// The tree's width; `None` until read from the layout.
    width: Option<f32>,
    /// A drag of the tree's edge: where the pointer went down and the width
    /// then.
    drag: Option<(f32, f32)>,
    /// The Files screen's own width as last painted (0 until the first
    /// paint): the tree may take all of it but the view's room.
    room: Rc<Cell<f32>>,
    /// The Files screen's bounds as last painted (the tab menu's frame).
    area: Rc<Cell<Bounds<Pixels>>>,
    /// The panes' area as last painted (the divider's frame).
    content: Rc<Cell<Bounds<Pixels>>>,
    /// Each strip's tabs as last painted, left to right (drop targets);
    /// indexed by [`panes::side_index`].
    rects: [Rc<RefCell<Vec<TabRect>>>; 2],
    /// Whether the panes' divider is being dragged.
    split_drag: bool,
    /// What the Files keys (Cmd-W, Ctrl-Tab) dispatch from.
    focus: Option<FocusHandle>,
    /// The html files' web view (task 2926).
    web: preview::Web,
    /// The Cmd-P box, while open.
    quick: Option<quick_open::QuickOpen>,
    /// Bumped per listing the box asks for; a stale answer is dropped.
    names_seq: u64,
    /// The open tab's folder watch (task 2925), and the core registry it
    /// subscribes through.
    watch: Option<watch::Watch>,
    registry: Option<naru::core::files_watch::WatchRegistry>,
    /// The tree column's (Escape for its inline rows, task 2923).
    tree_focus: Option<FocusHandle>,
}

impl Files {
    /// The tree's width in points.
    pub fn width(&self) -> f32 {
        tree::clamp_tree_width(
            self.width.unwrap_or(tree::DEFAULT_TREE_WIDTH),
            self.ceiling(),
        )
    }

    /// The widest the tree may be: the screen's width less the view's room
    /// and the handle; unbounded until the screen has been painted.
    fn ceiling(&self) -> f32 {
        match self.room.get() {
            r if r > 0. => r - VIEW_MIN_W - HANDLE_W,
            _ => f32::INFINITY,
        }
    }

    /// The file open in `project`'s tab (the focused pane's active one), as
    /// its path under the root.
    pub fn selected(&self, project: i64) -> Option<&str> {
        self.projects.get(&project)?.active_path()
    }

    /// `project`'s open tabs and split.
    pub fn tabs(&self, project: i64) -> Option<&TabsState> {
        Some(&self.projects.get(&project)?.tabs)
    }

    /// Whether `path` of `project` has a document (an open tab) now.
    pub fn has_doc(&self, project: i64, path: &str) -> bool {
        self.projects
            .get(&project)
            .is_some_and(|p| p.docs.contains_key(path))
    }

    /// The text shown for `project`'s open file, once it has been read.
    pub fn open_text(&self, project: i64) -> Option<String> {
        match &self.projects.get(&project)?.active_doc()?.view {
            View::Text { lines, .. } => Some(
                lines
                    .iter()
                    .map(|l| l.as_ref())
                    .collect::<Vec<_>>()
                    .join("\n"),
            ),
            _ => None,
        }
    }

    /// The notice shown with `project`'s open file (binary, too large, not
    /// UTF-8, or a failed read).
    pub fn open_notice(&self, project: i64) -> Option<String> {
        match &self.projects.get(&project)?.active_doc()?.view {
            View::Text { view, .. } => tree::notice(view),
            View::Failed(e) => Some(e.clone()),
            _ => None,
        }
    }

    /// Whether directory `path` of `project` is expanded.
    pub fn is_expanded(&self, project: i64, path: &str) -> bool {
        self.projects
            .get(&project)
            .is_some_and(|p| p.expanded.contains(path))
    }
}

/// What a refresh reads, taken from the state when it starts.
struct Plan {
    expanded: Vec<String>,
    /// Every open file, with its editor's save count when the read set out.
    opened: Vec<(String, u64)>,
}

/// What a refresh found.
struct Fetched {
    root: Root,
    levels: Vec<(String, Level)>,
    /// Each open file's view, with the plan's save count.
    views: Vec<(String, View, u64)>,
}

fn level_of(root: &str, dir: &str) -> Level {
    match tree_level(root, dir) {
        Some((entries, truncated)) => Level::Loaded { entries, truncated },
        None => Level::Failed,
    }
}

fn view_of(root: &str, path: &str) -> View {
    match read_file(root, path) {
        Some(view) => {
            let lines = tree::display_lines(&view.content)
                .into_iter()
                .map(SharedString::from)
                .collect();
            View::Text {
                view,
                lines: Arc::new(lines),
            }
        }
        None => View::Failed("Could not open the file.".to_string()),
    }
}

/// Reads the root, every expanded directory and every open file of a tab.
fn fetch(project: Result<Project, String>, plan: Plan) -> Fetched {
    let none = |root| Fetched {
        root,
        levels: Vec::new(),
        views: Vec::new(),
    };
    let project = match project {
        Ok(p) => p,
        Err(e) => return none(Root::Failed(e)),
    };
    let Some(path) = project.local_path else {
        return none(Root::NoPath);
    };
    if !Path::new(&path).is_dir() {
        return none(Root::Dead(path));
    }
    let mut levels = vec![(String::new(), level_of(&path, ""))];
    levels.extend(
        plan.expanded
            .iter()
            .map(|dir| (dir.clone(), level_of(&path, dir))),
    );
    let views = plan
        .opened
        .into_iter()
        .map(|(file, saves)| {
            let view = view_of(&path, &file);
            (file, view, saves)
        })
        .collect();
    Fetched {
        root: Root::Live(path),
        levels,
        views,
    }
}

impl Main {
    /// The project whose Files tab is open, if one is.
    pub(crate) fn files_project(&self) -> Option<i64> {
        let screen = self.screen();
        (route::project_tab(&screen) == Some(TAB))
            .then(|| route::project_id(&screen))
            .flatten()
    }

    /// The Files tab's state.
    pub fn files(&self) -> &Files {
        &self.files
    }

    /// Points the tab at the open project and reads its folder again: the
    /// project's `local_path`, then the root, the expanded directories and
    /// the open file off the UI thread. Nothing off the tab. Called when the
    /// tab opens, on every change from another process and on every change
    /// on disk the watch hears. Off the tab, the watch is dropped.
    pub(crate) fn load_files(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(project) = self.files_project() else {
            self.files.watch = None;
            return;
        };
        if self.files.width.is_none() {
            let stored = self.layout.panels.get(WIDTH_KEY);
            self.files.width = Some(tree::stored_tree_width(stored));
        }
        if self.files.focus.is_none() {
            self.files.focus = Some(cx.focus_handle());
        }
        if self.files.tree_focus.is_none() {
            self.files.tree_focus = Some(cx.focus_handle());
        }
        if !self.files.projects.contains_key(&project) {
            let tabs = tabs::load_open_files(&self.layout.panels, project, false);
            self.files
                .projects
                .insert(project, ProjectFiles::restored(tabs));
        }
        let p = self
            .files
            .projects
            .get_mut(&project)
            .expect("inserted above");
        p.refresh += 1;
        let generation = p.refresh;
        let read = self.data.call(move |store| store.get_project(project));
        let executor = cx.background_executor().clone();
        cx.spawn_in(window, async move |this, cx| {
            let read = read.await.map_err(|e| e.to_string());
            let plan = this
                .update(cx, |this, _| {
                    this.files.projects.get(&project).map(|p| Plan {
                        expanded: p.expanded.iter().cloned().collect(),
                        opened: p
                            .docs
                            .iter()
                            .map(|(path, d)| {
                                (path.clone(), d.editor.as_ref().map_or(0, |e| e.saves))
                            })
                            .collect(),
                    })
                })
                .ok()
                .flatten();
            let Some(plan) = plan else { return };
            let found = executor.spawn(async move { fetch(read, plan) }).await;
            this.update_in(cx, |this, window, cx| {
                let Some(p) = this.files.projects.get_mut(&project) else {
                    return;
                };
                if p.refresh != generation {
                    return;
                }
                // The project moved to another folder: what the state holds
                // belongs to the old one.
                let moved = matches!((&p.root, &found.root),
                    (Root::Live(old), Root::Live(new)) if old != new);
                if moved {
                    *p = ProjectFiles::new();
                    this.persist_tabs(project);
                }
                let Some(p) = this.files.projects.get_mut(&project) else {
                    return;
                };
                p.root = found.root;
                for (dir, level) in found.levels {
                    p.levels.insert(dir, level);
                }
                // A read that lands after the tab closed, or after another
                // project's tab opened, starts no watch.
                let live = match &p.root {
                    Root::Live(root) => Some(root.clone()),
                    _ => None,
                };
                if this.files_project() == Some(project) {
                    match live {
                        Some(root) => this.watch_files(project, root, window, cx),
                        None => this.files.watch = None,
                    }
                }
                this.fold_restored(project);
                // Only the files still open take their answers.
                for (path, view, saves) in found.views {
                    if this
                        .files
                        .projects
                        .get(&project)
                        .is_some_and(|p| p.docs.contains_key(&path))
                    {
                        this.show_view(project, &path, view, saves, window, cx);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Expands or collapses directory `path` of `project`; the first expand
    /// reads its level.
    fn toggle_dir(&mut self, project: i64, path: String, window: &Window, cx: &mut Context<Self>) {
        let Some(p) = self.files.projects.get_mut(&project) else {
            return;
        };
        if !p.expanded.remove(&path) {
            p.expanded.insert(path.clone());
            if let Root::Live(root) = &p.root
                && !matches!(p.levels.get(&path), Some(Level::Loaded { .. }))
            {
                p.levels.insert(path.clone(), Level::Loading);
                let (root, dir) = (root.clone(), path);
                let level = cx.background_executor().spawn({
                    let (root, dir) = (root.clone(), dir.clone());
                    async move { level_of(&root, &dir) }
                });
                cx.spawn_in(window, async move |this, cx| {
                    let level = level.await;
                    this.update(cx, |this, cx| {
                        if let Some(p) = this.files.projects.get_mut(&project)
                            && p.root == Root::Live(root)
                        {
                            p.levels.insert(dir, level);
                            cx.notify();
                        }
                    })
                    .ok();
                })
                .detach();
            }
        }
        cx.notify();
    }

    /// Reads the file of an open tab that has no read yet (a tab just
    /// opened); a tab whose root is still loading waits for the refresh.
    fn read_doc(&mut self, project: i64, path: String, window: &Window, cx: &mut Context<Self>) {
        let Some(p) = self.files.projects.get(&project) else {
            return;
        };
        let Root::Live(root) = p.root.clone() else {
            return;
        };
        let saves = p
            .docs
            .get(&path)
            .and_then(|d| d.editor.as_ref())
            .map_or(0, |e| e.saves);
        let read = cx.background_executor().spawn({
            let (root, path) = (root.clone(), path.clone());
            async move { view_of(&root, &path) }
        });
        cx.spawn_in(window, async move |this, cx| {
            let view = read.await;
            this.update_in(cx, |this, window, cx| {
                if let Some(p) = this.files.projects.get(&project)
                    && p.root == Root::Live(root)
                    && p.docs.contains_key(&path)
                {
                    this.show_view(project, &path, view, saves, window, cx);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Takes a read of `project`'s open file `path`: an editable file with no
    /// editor yet opens in one; an editor already on it is reconciled with
    /// the disk (`watch::disk_change`): a clean one reloads, unsaved edits
    /// stay and the "changed on disk" bar asks. `saves` is the editor's save
    /// count when the read set out.
    fn show_view(
        &mut self,
        project: i64,
        path: &str,
        view: View,
        saves: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(doc) = self
            .files
            .projects
            .get_mut(&project)
            .and_then(|p| p.docs.get_mut(path))
        else {
            return;
        };
        if let View::Text { view: v, .. } = &view
            && editor::editable(v)
        {
            if doc.editor.is_none() {
                self.open_editor(project, path.to_string(), v, window, cx);
            } else {
                self.reconcile_disk(project, path, &v.content, saves, window, cx);
            }
        }
        if let Some(doc) = self
            .files
            .projects
            .get_mut(&project)
            .and_then(|p| p.docs.get_mut(path))
        {
            doc.view = view;
            doc.preview.replaced();
        }
        if preview::is_image_path(path) {
            self.load_image(project, path, window, cx);
        }
        self.land(project, window, cx);
    }

    /// The pointer went down on the tree's edge: a second press resets the
    /// width (and forgets the stored one, so a later default is picked up).
    fn tree_edge_down(&mut self, x: f32, clicks: usize, cx: &mut Context<Self>) {
        if clicks >= 2 {
            self.files.drag = None;
            self.files.width = Some(tree::DEFAULT_TREE_WIDTH);
            self.layout.panels.remove(WIDTH_KEY);
            self.save();
        } else {
            self.files.drag = Some((x, self.files.width()));
        }
        cx.notify();
    }

    /// The pointer moved with the button down: the width follows it, within
    /// the floor and the room the view keeps.
    fn tree_edge_move(&mut self, x: f32, cx: &mut Context<Self>) {
        let Some((from, width)) = self.files.drag else {
            return;
        };
        self.files.width = Some(tree::clamp_tree_width(
            width + x - from,
            self.files.ceiling(),
        ));
        cx.notify();
    }

    /// The button came up: the width is kept.
    fn tree_edge_up(&mut self, cx: &mut Context<Self>) {
        if self.files.drag.take().is_some() {
            self.layout
                .panels
                .insert(WIDTH_KEY.to_string(), self.files.width().into());
            self.save();
            cx.notify();
        }
    }
}

/// One tree row.
fn tree_row(
    main: &WeakEntity<Main>,
    project: i64,
    row: &Row,
    selected: Option<&str>,
    rename: Option<AnyElement>,
    root: Option<&str>,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    match row {
        Row::Note { key, depth, text } => tagged(format!("files-tree-note-{key}"), *text)
            .role(Role::Label)
            .h(px(ROW_H))
            .flex_none()
            .flex()
            .items_center()
            .pl(px(8. + 14. * *depth as f32))
            .text_color(theme.muted_foreground)
            .child(*text)
            .into_any_element(),
        Row::Entry {
            path,
            name,
            is_dir,
            depth,
            open,
        } => {
            let on = !*is_dir && selected == Some(path.as_str());
            let aria = if on {
                format!("{name} (selected)")
            } else {
                name.clone()
            };
            let glyph = match (*is_dir, *open) {
                (true, true) => "▾ ",
                (true, false) => "▸ ",
                _ => "  ",
            };
            let (main, path, is_dir) = (main.clone(), path.clone(), *is_dir);
            let hot = theme.list_active;
            // `.files-tree li`: mono .85rem, a directory in `--text-h`, a file
            // in its language's accent, the selected row `--panel-raised` with
            // a 1px `--cyan-dim` ring; the toggle is `--muted`.
            let pal = crate::theme::palette(cx);
            let (raised, ring_colour, muted) = (pal.panel_raised, pal.cyan_dim, pal.muted);
            let ink = if is_dir {
                pal.text_h
            } else {
                syntax::accent_of_name(name, pal)
            };
            let mut ring = gpui::BoxShadow::new(px(0.), px(0.), ring_colour);
            ring.spread_radius = px(1.);
            let ring = ring.inset();
            let renaming = rename.is_some();
            // A drop on a folder row lands in it; on a file row, in its folder.
            let dest = tree_ops::upload_target_dir(Some((&path, is_dir)));
            let (menu, moved, dropped) = (main.clone(), main.clone(), main.clone());
            let out = root
                .filter(|_| !is_dir)
                .map(|r| (r.to_string(), path.clone()));
            let (menu_path, drag, dest_m) = (
                path.clone(),
                DraggedEntry { path: path.clone() },
                dest.clone(),
            );
            let ghost = SharedString::from(name.clone());
            tagged(format!("file-row-{path}"), aria)
                .h(px(ROW_H))
                .flex_none()
                .flex()
                .items_center()
                .truncate()
                .pl(px(8. + 14. * *depth as f32))
                .font_family(crate::theme::tokens::FONT_MONO)
                .text_size(crate::theme::tokens::TEXT_SM)
                .text_color(ink)
                .when(on, move |d| d.bg(raised).shadow(vec![ring]))
                .hover(move |s| s.bg(raised))
                .map(|d| match rename {
                    Some(input) => d
                        .child(div().w(px(16.)).flex_none().text_color(muted).child(glyph))
                        .child(input),
                    None => d
                        .child(div().w(px(16.)).flex_none().text_color(muted).child(glyph))
                        .child(name.clone()),
                })
                .on_mouse_down(MouseButton::Right, move |e: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    let at = (f32::from(e.position.x), f32::from(e.position.y));
                    let entry = Some((menu_path.clone(), is_dir));
                    menu.update(cx, |m, cx| m.open_tree_menu(project, entry, at, cx))
                        .ok();
                })
                .when(!renaming, |d| {
                    d.on_drag(drag, move |_, _, _, cx| {
                        cx.new(|_| EntryGhost(ghost.clone()))
                    })
                    // Leaving the window, the drag offers the file on disk to
                    // Finder (the web's `fileDragOut.ts`; task 2967).
                    .external_drag_payload(move |_: &DraggedEntry, _, _| {
                        let (root, path) = out.clone()?;
                        let real = naru::core::files::safe_path(&root, &path)?;
                        Some(gpui::ExternalDragPayload::Files(gpui::FileDragPaths::new(
                            [(real, false)],
                        )))
                    })
                })
                .drag_over::<DraggedEntry>(move |s, _, _, _| s.bg(hot))
                .on_drop(move |d: &DraggedEntry, window, cx| {
                    let (path, dest) = (d.path.clone(), dest_m.clone());
                    moved
                        .update(cx, |m, cx| {
                            m.move_entry(project, path, dest, false, window, cx)
                        })
                        .ok();
                })
                .drag_over::<ExternalPaths>(move |s, _, _, _| s.bg(hot))
                .on_drop(move |d: &ExternalPaths, window, cx| {
                    let (paths, dest) = (d.paths().to_vec(), dest.clone());
                    dropped
                        .update(cx, |m, cx| m.upload_paths(project, dest, paths, window, cx))
                        .ok();
                })
                .on_click(move |e, window, cx| {
                    if renaming {
                        return;
                    }
                    let path = path.clone();
                    // Cmd- or Alt-click opens the file beside the focused pane.
                    let beside = e.modifiers().platform || e.modifiers().alt;
                    main.update(cx, |m, cx| {
                        if is_dir {
                            m.toggle_dir(project, path, window, cx)
                        } else {
                            m.open_tab(project, path, beside, window, cx)
                        }
                    })
                    .ok();
                })
                .into_any_element()
        }
    }
}

/// The Files screen when its route is open.
pub fn render(main: &WeakEntity<Main>, state: &Main, cx: &App) -> Option<AnyElement> {
    let project = state.files_project()?;
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    let screen = || {
        tagged("files-screen".to_string(), "Files")
            .role(Role::Group)
            .flex_1()
            .min_h(px(0.))
            .min_w(px(0.))
            .flex()
    };
    let words = |id: &str, text: String| {
        screen().child(
            tagged(id.to_string(), text.clone())
                .role(Role::Label)
                .text_color(muted)
                .child(text),
        )
    };
    let Some(p) = state.files.projects.get(&project) else {
        return Some(words("files-loading", "Loading…".into()).into_any_element());
    };
    match &p.root {
        Root::Loading => return Some(words("files-loading", "Loading…".into()).into_any_element()),
        Root::Failed(e) => {
            return Some(
                words("files-empty", format!("Could not load the project: {e}")).into_any_element(),
            );
        }
        Root::NoPath => {
            // The web's wording, `mesa` commands included.
            return Some(
                words(
                    "files-empty",
                    format!(
                        "This project has no linked folder, so Naru cannot browse its files. Run `mesa project resolve` inside the repo, or `mesa project update {project} --path <dir>`, to link one."
                    ),
                )
                .into_any_element(),
            );
        }
        Root::Dead(path) => {
            return Some(
                words(
                    "files-empty",
                    format!("{path} no longer exists or is not readable."),
                )
                .into_any_element(),
            );
        }
        Root::Live(_) => {}
    }

    let lines = Arc::new(tree_ops::lines(
        tree::rows(&p.levels, &p.expanded),
        p.ops.action.as_ref(),
        p.ops.error.as_deref(),
    ));
    let inline = tree_ops::inline(p);
    let root_capped = matches!(
        p.levels.get(""),
        Some(Level::Loaded {
            truncated: true,
            ..
        })
    );
    let selected = p.active_path().map(String::from);
    let list = {
        let (main, lines, selected) = (main.clone(), lines.clone(), selected.clone());
        let root = match &p.root {
            Root::Live(r) => Some(r.clone()),
            _ => None,
        };
        uniform_list("files-tree-rows", lines.len(), move |range, _, cx| {
            range
                .map(|i| match &lines[i] {
                    Line::Row(row) => {
                        let rename = match row {
                            Row::Entry { path, .. } => tree_ops::rename_input(&inline, path),
                            Row::Note { .. } => None,
                        };
                        tree_row(
                            &main,
                            project,
                            row,
                            selected.as_deref(),
                            rename,
                            root.as_deref(),
                            cx,
                        )
                    }
                    other => tree_ops::line(&main, project, &inline, other, cx),
                })
                .collect::<Vec<_>>()
        })
        .size_full()
        .track_scroll(&p.tree_scroll)
    };
    let (down, mv, up, out) = (main.clone(), main.clone(), main.clone(), main.clone());
    let (esc, root_menu, root_move, root_drop) =
        (main.clone(), main.clone(), main.clone(), main.clone());
    let hot = theme.list_active;
    let tree_col = tagged("files-tree".to_string(), "File tree")
        .role(Role::Group)
        .key_context(tree_ops::CONTEXT)
        .when_some(state.files.tree_focus.as_ref(), |d, f| d.track_focus(f))
        // Escape reaches here before a focused field swallows it.
        .capture_action(move |_: &Escape, window, cx| {
            esc.update(cx, |m, cx| m.escape_tree(project, window, cx))
                .ok();
        })
        // The tree's empty area is the root: its menu, and drops into it.
        .on_mouse_down(MouseButton::Right, move |e: &MouseDownEvent, _, cx| {
            let at = (f32::from(e.position.x), f32::from(e.position.y));
            root_menu
                .update(cx, |m, cx| m.open_tree_menu(project, None, at, cx))
                .ok();
        })
        .drag_over::<DraggedEntry>(move |s, _, _, _| s.bg(hot))
        .on_drop(move |d: &DraggedEntry, window, cx| {
            let path = d.path.clone();
            root_move
                .update(cx, |m, cx| {
                    m.move_entry(project, path, String::new(), false, window, cx)
                })
                .ok();
        })
        .drag_over::<ExternalPaths>(move |s, _, _, _| s.bg(hot))
        .on_drop(move |d: &ExternalPaths, window, cx| {
            let paths = d.paths().to_vec();
            root_drop
                .update(cx, |m, cx| {
                    m.upload_paths(project, String::new(), paths, window, cx)
                })
                .ok();
        })
        .w(px(state.files.width()))
        .flex_none()
        .min_h(px(0.))
        .flex()
        .flex_col()
        .child(tree_ops::header(main, project, p, cx))
        .when(root_capped, |d| {
            d.child(
                tagged(
                    "files-tree-truncated".to_string(),
                    tree::TRUNCATED_ROOT_NOTE,
                )
                .role(Role::Label)
                .text_color(muted)
                .child(tree::TRUNCATED_ROOT_NOTE),
            )
        })
        .map(|d| match search::render(main, project, p, cx) {
            Some(panel) => d.child(panel),
            // `.files-tree`: the list on a `--surface` card.
            None => d.child(
                div()
                    .flex_1()
                    .min_h(px(0.))
                    .bg(crate::theme::palette(cx).surface)
                    .rounded(crate::theme::tokens::RADIUS_MD)
                    .overflow_hidden()
                    .child(list),
            ),
        });
    let handle = tagged("files-tree-resize".to_string(), "Resize the file tree")
        .w(px(6.))
        .flex_none()
        .h_full()
        .cursor_col_resize()
        // `.files-tree-resize-handle`: invisible until hovered or dragged.
        .hover(|s| s.bg(crate::theme::palette(cx).cyan_dim))
        .on_mouse_down(MouseButton::Left, move |e: &MouseDownEvent, _, cx| {
            let (x, clicks) = (f32::from(e.position.x), e.click_count);
            down.update(cx, |m, cx| m.tree_edge_down(x, clicks, cx))
                .ok();
        });
    let pane = panes::render(main, state, project, p, cx);
    let (room, area) = (state.files.room.clone(), state.files.area.clone());
    let menu = panes::menu(main, state, project, p, cx);
    let quick = quick_open::render(main, state, project, cx);
    let (on_quick, on_search) = (main.clone(), main.clone());
    let tree_menu = tree_ops::menu(main, project, p, cx);
    let (rename, delete) = (main.clone(), main.clone());
    Some(
        panes::keyed(screen(), main, project, state.files.focus.as_ref())
            .on_action(move |_: &quick_open::QuickOpenFile, window, cx| {
                on_quick
                    .update(cx, |m, cx| m.open_quick_open(project, window, cx))
                    .ok();
            })
            .on_action(move |_: &search::SearchProject, window, cx| {
                on_search
                    .update(cx, |m, cx| m.open_search(project, window, cx))
                    .ok();
            })
            .on_action(move |_: &tree_ops::RenameEntry, window, cx| {
                rename
                    .update(cx, |m, cx| m.key_tree_action(project, false, window, cx))
                    .ok();
            })
            .on_action(move |_: &tree_ops::DeleteEntry, window, cx| {
                delete
                    .update(cx, |m, cx| m.key_tree_action(project, true, window, cx))
                    .ok();
            })
            .on_mouse_move(move |e: &MouseMoveEvent, _, cx| {
                if e.pressed_button != Some(MouseButton::Left) {
                    return;
                }
                let x = f32::from(e.position.x);
                mv.update(cx, |m, cx| {
                    m.tree_edge_move(x, cx);
                    m.split_edge_move(x, cx);
                })
                .ok();
            })
            .on_mouse_up(MouseButton::Left, move |_: &MouseUpEvent, _, cx| {
                up.update(cx, |m, cx| {
                    m.tree_edge_up(cx);
                    m.split_edge_up(cx);
                })
                .ok();
            })
            .on_mouse_up_out(MouseButton::Left, move |_: &MouseUpEvent, _, cx| {
                out.update(cx, |m, cx| {
                    m.tree_edge_up(cx);
                    m.split_edge_up(cx);
                })
                .ok();
            })
            .relative()
            .child(
                canvas(
                    move |bounds, window, _| {
                        area.set(bounds);
                        let width = f32::from(bounds.size.width);
                        if (room.get() - width).abs() > 0.5 {
                            room.set(width);
                            window.refresh();
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .child(tree_col)
            .child(handle)
            .child(pane)
            .children(menu)
            .children(quick)
            .children(tree_menu)
            .into_any_element(),
    )
}

/// A pane's file when it is not in an editor: its path, its notice and its
/// text, read-only and monospace. `text` replaces the read's lines (the
/// editor's current text); `alt` suffixes the ids, for a pane that mirrors a
/// file the other one edits.
fn view_pane(
    path: &str,
    doc: Option<&Doc>,
    text: Option<Arc<Vec<SharedString>>>,
    alt: bool,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let (muted, danger, border) = (theme.muted_foreground, theme.danger, theme.border);
    let mono = theme.mono_font_family.clone();
    let id = |base: &str| {
        if alt {
            format!("{base}-alt")
        } else {
            base.to_string()
        }
    };
    let pane = div()
        .flex_1()
        .min_w(px(0.))
        .min_h(px(0.))
        .flex()
        .flex_col()
        .gap_1()
        .pl_2();
    let head = tagged(id("file-view-path"), path.to_string())
        .role(Role::Label)
        .child(path.to_string());
    let Some(doc) = doc else {
        return pane
            .child(head)
            .child(div().text_color(muted).child("Loading…"))
            .into_any_element();
    };
    match &doc.view {
        View::Loading => pane
            .child(head)
            .child(div().text_color(muted).child("Loading…"))
            .into_any_element(),
        View::Failed(e) => pane
            .child(head)
            .child(
                tagged(id("file-view-notice"), e.clone())
                    .role(Role::Label)
                    .text_color(danger)
                    .child(e.clone()),
            )
            .into_any_element(),
        View::Text { view, lines } => {
            let lines = match text {
                Some(t) => t,
                None => lines.clone(),
            };
            let label = tree::head(&view.content, LABEL_CHARS);
            let list_id = id("file-view-lines");
            let body = uniform_list(
                SharedString::from(list_id),
                lines.len(),
                move |range, _, _| {
                    range
                        .map(|i| {
                            div()
                                .h(px(LINE_H))
                                .flex_none()
                                .whitespace_nowrap()
                                .child(lines[i].clone())
                        })
                        .collect::<Vec<_>>()
                },
            )
            .size_full()
            .track_scroll(if alt { &doc.alt_scroll } else { &doc.scroll });
            pane.child(head)
                .when_some(tree::notice(view), |d, text| {
                    d.child(
                        tagged(id("file-view-notice"), text.clone())
                            .role(Role::Label)
                            .text_color(muted)
                            .child(text),
                    )
                })
                .child(
                    tagged(id("file-view"), label)
                        .role(Role::Group)
                        .flex_1()
                        .min_h(px(0.))
                        .rounded(theme.radius)
                        .border_1()
                        .border_color(border)
                        .font_family(mono)
                        .text_sm()
                        .child(body),
                )
                .into_any_element()
        }
    }
}
