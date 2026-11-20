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
pub mod tree;

use crate::panels::tagged;
use crate::{Main, route};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Context, InteractiveElement, IntoElement, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ParentElement, Role, SharedString, StatefulInteractiveElement,
    Styled, UniformListScrollHandle, WeakEntity, Window, canvas, div, px, uniform_list,
};
use gpui_component::ActiveTheme;
use naru::core::files::{read_file, tree_level};
use naru::core::{FileContentView, Project};
use std::cell::Cell;
use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use tree::{Level, Row};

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

const ROW_H: f32 = 24.;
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
    None,
    Loading,
    Failed(String),
    Text {
        view: FileContentView,
        lines: Arc<Vec<SharedString>>,
    },
}

/// What one project's Files tab holds.
struct ProjectFiles {
    root: Root,
    /// Listings by directory path relative to the root (`""` is the root).
    levels: HashMap<String, Level>,
    expanded: BTreeSet<String>,
    selected: Option<String>,
    view: View,
    /// The open file in the editor, when it is editable (task 2920).
    editor: Option<editor::OpenEditor>,
    /// Bumped by every refresh; an answer for an earlier one is dropped.
    refresh: u64,
    tree_scroll: UniformListScrollHandle,
    view_scroll: UniformListScrollHandle,
}

impl ProjectFiles {
    fn new() -> Self {
        ProjectFiles {
            root: Root::Loading,
            levels: HashMap::new(),
            expanded: BTreeSet::new(),
            selected: None,
            view: View::None,
            editor: None,
            refresh: 0,
            tree_scroll: UniformListScrollHandle::new(),
            view_scroll: UniformListScrollHandle::new(),
        }
    }
}

/// What `Main` holds for the Files tab.
#[derive(Default)]
pub struct Files {
    projects: HashMap<i64, ProjectFiles>,
    /// The tree's width; `None` until read from the layout.
    width: Option<f32>,
    /// A drag of the tree's edge: where the pointer went down and the width
    /// then.
    drag: Option<(f32, f32)>,
    /// The Files screen's own width as last painted (0 until the first
    /// paint): the tree may take all of it but the view's room.
    room: Rc<Cell<f32>>,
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

    /// The file open in `project`'s tab, as its path under the root.
    pub fn selected(&self, project: i64) -> Option<&str> {
        self.projects.get(&project)?.selected.as_deref()
    }

    /// The text shown for `project`'s open file, once it has been read.
    pub fn open_text(&self, project: i64) -> Option<String> {
        match &self.projects.get(&project)?.view {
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
        match &self.projects.get(&project)?.view {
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
    selected: Option<String>,
}

/// What a refresh found.
struct Fetched {
    root: Root,
    levels: Vec<(String, Level)>,
    /// The open file's view; `None` when nothing was open.
    view: Option<View>,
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

/// Reads the root, every expanded directory and the open file of a tab.
fn fetch(project: Result<Project, String>, plan: Plan) -> Fetched {
    let none = |root| Fetched {
        root,
        levels: Vec::new(),
        view: None,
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
    let view = plan.selected.as_deref().map(|file| view_of(&path, file));
    Fetched {
        root: Root::Live(path),
        levels,
        view,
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
    /// tab opens and on every change from another process.
    pub(crate) fn load_files(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(project) = self.files_project() else {
            return;
        };
        if self.files.width.is_none() {
            let stored = self.layout.panels.get(WIDTH_KEY);
            self.files.width = Some(tree::stored_tree_width(stored));
        }
        let p = self
            .files
            .projects
            .entry(project)
            .or_insert_with(ProjectFiles::new);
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
                        selected: p.selected.clone(),
                    })
                })
                .ok()
                .flatten();
            let Some(plan) = plan else { return };
            let asked = plan.selected.clone();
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
                if let (Root::Live(old), Root::Live(new)) = (&p.root, &found.root)
                    && old != new
                {
                    *p = ProjectFiles::new();
                }
                p.root = found.root;
                for (dir, level) in found.levels {
                    p.levels.insert(dir, level);
                }
                // Only the file still open takes the answer.
                if let Some(view) = found.view
                    && let Some(path) = asked
                    && p.selected.as_ref() == Some(&path)
                {
                    this.show_view(project, &path, view, window, cx);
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

    /// Opens file `path` of `project` in the view.
    fn select_file(&mut self, project: i64, path: String, window: &Window, cx: &mut Context<Self>) {
        let Some(p) = self.files.projects.get_mut(&project) else {
            return;
        };
        let Root::Live(root) = p.root.clone() else {
            return;
        };
        if let Some(ed) = p.editor.as_mut() {
            // The file is already in the editor: nothing to read.
            if ed.path == path {
                return;
            }
            // Unsaved work is never replaced without asking.
            if ed.dirty {
                ed.pending = Some(path);
                cx.notify();
                return;
            }
        }
        p.editor = None;
        p.selected = Some(path.clone());
        p.view = View::Loading;
        p.view_scroll = UniformListScrollHandle::new();
        let read = cx.background_executor().spawn({
            let (root, path) = (root.clone(), path.clone());
            async move { view_of(&root, &path) }
        });
        cx.spawn_in(window, async move |this, cx| {
            let view = read.await;
            this.update_in(cx, |this, window, cx| {
                if let Some(p) = this.files.projects.get(&project)
                    && p.root == Root::Live(root)
                    && p.selected.as_deref() == Some(path.as_str())
                {
                    this.show_view(project, &path, view, window, cx);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Takes a read of `project`'s open file `path`: an editable file with no
    /// editor yet opens in one; an editor already on it keeps its draft (a
    /// change on disk is not reloaded into it).
    fn show_view(
        &mut self,
        project: i64,
        path: &str,
        view: View,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = self.files.projects.get_mut(&project) else {
            return;
        };
        if p.editor.as_ref().is_none_or(|ed| ed.path != path) {
            p.editor = None;
            if let View::Text { view: v, .. } = &view
                && editor::editable(v)
            {
                self.open_editor(project, path.to_string(), v, window, cx);
            }
        }
        if let Some(p) = self.files.projects.get_mut(&project) {
            p.view = view;
        }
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
            tagged(format!("file-row-{path}"), aria)
                .h(px(ROW_H))
                .flex_none()
                .flex()
                .items_center()
                .truncate()
                .pl(px(8. + 14. * *depth as f32))
                .when(on, |d| d.bg(hot))
                .hover(move |s| s.bg(hot))
                .child(format!("{glyph}{name}"))
                .on_click(move |_, window, cx| {
                    let path = path.clone();
                    main.update(cx, |m, cx| {
                        if is_dir {
                            m.toggle_dir(project, path, window, cx)
                        } else {
                            m.select_file(project, path, window, cx)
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

    let rows = Arc::new(tree::rows(&p.levels, &p.expanded));
    let root_capped = matches!(
        p.levels.get(""),
        Some(Level::Loaded {
            truncated: true,
            ..
        })
    );
    let selected = p.selected.clone();
    let list = {
        let (main, rows, selected) = (main.clone(), rows.clone(), selected.clone());
        uniform_list("files-tree-rows", rows.len(), move |range, _, cx| {
            range
                .map(|i| tree_row(&main, project, &rows[i], selected.as_deref(), cx))
                .collect::<Vec<_>>()
        })
        .size_full()
        .track_scroll(&p.tree_scroll)
    };
    let (down, mv, up, out) = (main.clone(), main.clone(), main.clone(), main.clone());
    let tree_col = tagged("files-tree".to_string(), "File tree")
        .role(Role::Group)
        .w(px(state.files.width()))
        .flex_none()
        .min_h(px(0.))
        .flex()
        .flex_col()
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
        .child(div().flex_1().min_h(px(0.)).child(list));
    let handle = tagged("files-tree-resize".to_string(), "Resize the file tree")
        .w(px(6.))
        .flex_none()
        .h_full()
        .cursor_col_resize()
        .bg(theme.border)
        .on_mouse_down(MouseButton::Left, move |e: &MouseDownEvent, _, cx| {
            let (x, clicks) = (f32::from(e.position.x), e.click_count);
            down.update(cx, |m, cx| m.tree_edge_down(x, clicks, cx))
                .ok();
        });
    let pane = match &p.editor {
        Some(ed) => {
            let wrap = editor::stored_wrap(state.layout.panels.get(WRAP_KEY));
            editor::render(main, project, ed, wrap, cx)
        }
        None => view_pane(p, cx),
    };
    let room = state.files.room.clone();
    Some(
        screen()
            .on_mouse_move(move |e: &MouseMoveEvent, _, cx| {
                if e.pressed_button != Some(MouseButton::Left) {
                    return;
                }
                let x = f32::from(e.position.x);
                mv.update(cx, |m, cx| m.tree_edge_move(x, cx)).ok();
            })
            .on_mouse_up(MouseButton::Left, move |_: &MouseUpEvent, _, cx| {
                up.update(cx, |m, cx| m.tree_edge_up(cx)).ok();
            })
            .on_mouse_up_out(MouseButton::Left, move |_: &MouseUpEvent, _, cx| {
                out.update(cx, |m, cx| m.tree_edge_up(cx)).ok();
            })
            .relative()
            .child(
                canvas(
                    move |bounds, window, _| {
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
            .into_any_element(),
    )
}

/// The right half: the open file's path, its notice and its text.
fn view_pane(p: &ProjectFiles, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let (muted, danger, border) = (theme.muted_foreground, theme.danger, theme.border);
    let mono = theme.mono_font_family.clone();
    let pane = div()
        .flex_1()
        .min_w(px(0.))
        .min_h(px(0.))
        .flex()
        .flex_col()
        .gap_1()
        .pl_2();
    let Some(path) = p.selected.clone() else {
        return pane
            .child(
                tagged("file-view-empty".to_string(), tree::SELECT_A_FILE)
                    .role(Role::Label)
                    .text_color(muted)
                    .child(tree::SELECT_A_FILE),
            )
            .into_any_element();
    };
    let head = tagged("file-view-path".to_string(), path.clone())
        .role(Role::Label)
        .child(path);
    match &p.view {
        View::None | View::Loading => pane
            .child(head)
            .child(div().text_color(muted).child("Loading…"))
            .into_any_element(),
        View::Failed(e) => pane
            .child(head)
            .child(
                tagged("file-view-notice".to_string(), e.clone())
                    .role(Role::Label)
                    .text_color(danger)
                    .child(e.clone()),
            )
            .into_any_element(),
        View::Text { view, lines } => {
            let lines = lines.clone();
            let label = tree::head(&view.content, LABEL_CHARS);
            let body = uniform_list("file-view-lines", lines.len(), move |range, _, _| {
                range
                    .map(|i| {
                        div()
                            .h(px(LINE_H))
                            .flex_none()
                            .whitespace_nowrap()
                            .child(lines[i].clone())
                    })
                    .collect::<Vec<_>>()
            })
            .size_full()
            .track_scroll(&p.view_scroll);
            pane.child(head)
                .when_some(tree::notice(view), |d, text| {
                    d.child(
                        tagged("file-view-notice".to_string(), text.clone())
                            .role(Role::Label)
                            .text_color(muted)
                            .child(text),
                    )
                })
                .child(
                    tagged("file-view".to_string(), label)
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
