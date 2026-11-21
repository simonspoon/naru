//! The Files tab's open-file tabs and one-level split (task 2922): a strip of
//! tabs over each pane, the divider between two panes, the tab context menu,
//! the keys and the drags. The transitions are `tabs.rs` (the web's
//! `fileTabs.ts`); this is the host that applies them to a project's
//! documents and paints them. See `docs/desktop.md`, "Files (phase 9)".
//!
//! Ids: panes `files-pane-left` / `files-pane-right`; a strip's tab
//! `file-tab-<path>` (right pane: `file-tab-right-<path>`) with its close
//! button `file-tab-close-<path>` (`file-tab-close-right-<path>`); the divider
//! `files-split-resize`; the split button `files-split` (`files-unsplit` while
//! split); the menu's `file-tab-menu-{close,others,right,all}`.
//!
//! One gpui `Editor` may render a given `EditorState`, so a file open in both
//! panes has its editor in the focused one and a read-only mirror of the
//! current text in the other; so does a split's unfocused pane in general.

use super::{Doc, HANDLE_W, ProjectFiles, Root, WRAP_KEY, editor, preview, tree, view_pane};
use crate::Main;
use crate::panels::tagged;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Context, Div, FocusHandle, InteractiveElement, IntoElement,
    MouseButton, MouseDownEvent, ParentElement, Render, Role, SharedString, Stateful,
    StatefulInteractiveElement, Styled, WeakEntity, Window, actions, canvas, div, px, relative,
};
use gpui_component::ActiveTheme;
use std::collections::BTreeSet;
use std::sync::Arc;

use super::tabs::{self, BulkClose, PaneSide, TabRect, TabSource, TabsState};

actions!(naru_files_tabs, [CloseActiveTab, NextTab, PrevTab]);

/// The key context of the Files screen, where Cmd-W and Ctrl-Tab bind.
pub const CONTEXT: &str = "FilesTabs";

/// The least a pane may have for a split to be offered: the web's one-level
/// split has no such floor but its narrow tier, and VIEW_MIN_W (the single
/// view's room) would refuse a split on a screen that fits two useful panes.
const PANE_MIN_W: f32 = 180.;

/// The tab menu's width and the height it is clamped with.
const MENU_W: f32 = 180.;
const MENU_ROW_H: f32 = 26.;
const STRIP_H: f32 = 28.;
/// How much of the content area's right edge takes a tab dropped to split.
const EDGE_W: f32 = 96.;

/// One key binding per tab action, bound with the editor's.
pub fn key_bindings() -> Vec<gpui::KeyBinding> {
    vec![
        gpui::KeyBinding::new("cmd-w", CloseActiveTab, Some(CONTEXT)),
        gpui::KeyBinding::new("ctrl-tab", NextTab, Some(CONTEXT)),
        gpui::KeyBinding::new("ctrl-shift-tab", PrevTab, Some(CONTEXT)),
    ]
}

/// The index of a pane's strip in `Files::rects`.
pub(super) fn side_index(side: PaneSide) -> usize {
    match side {
        PaneSide::Left => 0,
        PaneSide::Right => 1,
    }
}

/// The open tab context menu: the tab it was raised on and where it sits
/// (relative to the Files screen).
#[derive(Clone)]
pub(super) struct TabMenu {
    side: PaneSide,
    path: String,
    x: f32,
    y: f32,
}

/// What a guard is holding back.
#[derive(Clone)]
pub(super) enum Action {
    /// Closing `path`'s tab in `side`.
    Close { side: PaneSide, path: String },
    /// Folding the split onto the focused pane.
    Unsplit,
    /// Closing these tabs of `side`.
    Bulk { side: PaneSide, paths: Vec<String> },
    /// Quitting the app (`quit.rs`).
    Quit,
}

/// The guard over a dirty file `path`: the `action` that would drop its draft
/// and the drafts already given up for it.
pub(super) struct Guard {
    pub(super) path: String,
    pub(super) action: Action,
    /// The drafts already given up, as (project id, path).
    pub(super) discarded: Vec<(i64, String)>,
}

/// A tab being dragged.
#[derive(Clone)]
struct DraggedTab {
    side: PaneSide,
    path: String,
}

/// What follows the pointer while a tab is dragged.
struct TabGhost(SharedString);

impl Render for TabGhost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .rounded(cx.theme().radius)
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().popover)
            .child(self.0.clone())
    }
}

/// `screen` with the Files keys: Cmd-W closes the focused pane's active
/// tab, Ctrl-Tab / Ctrl-Shift-Tab step it.
pub(super) fn keyed(
    screen: Stateful<Div>,
    main: &WeakEntity<Main>,
    project: i64,
    focus: Option<&FocusHandle>,
) -> Stateful<Div> {
    let (close, next, prev) = (main.clone(), main.clone(), main.clone());
    screen
        .key_context(CONTEXT)
        .when_some(focus, |d, f| d.track_focus(f))
        .on_action(move |_: &CloseActiveTab, window, cx| {
            close
                .update(cx, |m, cx| m.close_active_tab(project, window, cx))
                .ok();
        })
        .on_action(move |_: &NextTab, window, cx| {
            next.update(cx, |m, cx| m.cycle_active_tab(project, true, window, cx))
                .ok();
        })
        .on_action(move |_: &PrevTab, window, cx| {
            prev.update(cx, |m, cx| m.cycle_active_tab(project, false, window, cx))
                .ok();
        })
}

/// The file's name as its tab shows it.
fn tab_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn tab_id(prefix: &str, side: PaneSide, path: &str) -> String {
    match side {
        PaneSide::Left => format!("{prefix}-{path}"),
        PaneSide::Right => format!("{prefix}-right-{path}"),
    }
}

impl Main {
    /// Whether the panes' area has room for two views.
    fn can_split(&self) -> bool {
        let room = self.files.room.get();
        room <= 0. || room - self.files.width() - HANDLE_W >= 2. * PANE_MIN_W
    }

    /// Applies `next` to `project`'s tabs: documents for new paths are read,
    /// those of closed ones dropped, the state kept in the layout file.
    pub(super) fn set_tabs(
        &mut self,
        project: i64,
        next: TabsState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = self.files.projects.get_mut(&project) else {
            return;
        };
        if p.menu.take().is_some() {
            cx.notify();
        }
        if p.tabs == next {
            return;
        }
        let before = (p.tabs.focused, p.active_path().map(String::from));
        p.tabs = next;
        let open = tabs::open_paths(&p.tabs);
        p.docs.retain(|path, _| open.contains(path));
        let fresh: Vec<String> = open
            .into_iter()
            .filter(|path| !p.docs.contains_key(path))
            .collect();
        for path in &fresh {
            p.docs.insert(path.clone(), Doc::loading());
        }
        if p.guard
            .as_ref()
            .is_some_and(|g| !p.docs.contains_key(&g.path))
        {
            p.guard = None;
        }
        let now = (p.tabs.focused, p.active_path().map(String::from));
        let shown = now != before;
        let editor = p.active_editor().map(|ed| ed.state.clone());
        // What was looked at, for the quick open box's empty query; kept with
        // the tabs in one write.
        let recent = match (shown, &now.1) {
            (true, Some(path)) => self.note_recent(project, path),
            _ => false,
        };
        let state = self.files.projects[&project].tabs.clone();
        if tabs::save_open_files(&mut self.layout.panels, project, &state) || recent {
            self.save();
        }
        for path in fresh {
            self.read_doc(project, path, window, cx);
        }
        // Another file is up: the keys follow it, into its editor when it has
        // one, else onto the screen.
        if shown {
            match (editor, &self.files.focus) {
                (Some(state), _) => state.update(cx, |s, cx| s.focus(window, cx)),
                (None, Some(focus)) => window.focus(focus, cx),
                _ => {}
            }
        }
        cx.notify();
    }

    /// Keeps `project`'s tabs in the layout file.
    pub(super) fn persist_tabs(&mut self, project: i64) {
        let Some(p) = self.files.projects.get(&project) else {
            return;
        };
        let state = p.tabs.clone();
        if tabs::save_open_files(&mut self.layout.panels, project, &state) {
            self.save();
        }
    }

    /// A tree row opens its file as a tab; `beside` (Cmd- or Alt-click) in
    /// the pane beside the focused one, splitting when there is room.
    pub(super) fn open_tab(
        &mut self,
        project: i64,
        path: String,
        beside: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let can_split = self.can_split();
        let Some(p) = self.files.projects.get(&project) else {
            return;
        };
        if !matches!(p.root, Root::Live(_)) {
            return;
        }
        let next = if beside {
            tabs::open_file_beside(&p.tabs, &path, can_split)
        } else {
            tabs::open_file(&p.tabs, &path)
        };
        self.set_tabs(project, next, window, cx);
    }

    fn tabs_of(&self, project: i64) -> Option<&TabsState> {
        Some(&self.files.projects.get(&project)?.tabs)
    }

    /// A click in a pane focuses it.
    fn focus_side(
        &mut self,
        project: i64,
        side: PaneSide,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(t) = self.tabs_of(project) {
            let next = tabs::focus_pane(t, side);
            self.set_tabs(project, next, window, cx);
        }
    }

    fn activate(
        &mut self,
        project: i64,
        side: PaneSide,
        path: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(t) = self.tabs_of(project) {
            let next = tabs::activate_tab(t, side, path);
            self.set_tabs(project, next, window, cx);
        }
    }

    /// Closes `path`'s tab in `side`; the last tab of a dirty file raises the
    /// guard instead.
    pub(super) fn close_tab_at(
        &mut self,
        project: i64,
        side: PaneSide,
        path: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let action = Action::Close {
            side,
            path: path.to_string(),
        };
        self.run_action(project, action, Vec::new(), window, cx);
    }

    /// Runs `action`. A dirty file that it would leave without a tab (and
    /// that is not in `discarded`, the drafts already given up) raises the
    /// guard, the first such file asking, and the action waits for the answer.
    pub(super) fn run_action(
        &mut self,
        project: i64,
        action: Action,
        discarded: Vec<(i64, String)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(action, Action::Quit) {
            if self.quit_gate(discarded, window, cx) {
                cx.quit();
            }
            return;
        }
        let Some(p) = self.files.projects.get_mut(&project) else {
            return;
        };
        let asks = |p: &ProjectFiles, lost: &[String]| {
            lost.iter()
                .find(|path| p.is_dirty(path) && !discarded.contains(&(project, (*path).clone())))
                .cloned()
        };
        let lost_by = |p: &ProjectFiles, next: &TabsState| -> Vec<String> {
            let open = tabs::open_paths(next);
            tabs::open_paths(&p.tabs)
                .into_iter()
                .filter(|path| !open.contains(path))
                .collect()
        };
        let (next, ask) = match &action {
            Action::Close { side, path } => {
                let next = tabs::close_tab(&p.tabs, *side, path);
                let ask = asks(p, &lost_by(p, &next));
                (next, ask)
            }
            Action::Quit => return,
            Action::Unsplit => {
                let next = tabs::collapse_split(&p.tabs);
                let ask = asks(p, &lost_by(p, &next));
                (next, ask)
            }
            Action::Bulk { side, paths } => {
                // A dirty file's last tab stays; the rest close now.
                let other = tabs::pane_of(&p.tabs, side.other());
                let (kept, closable): (Vec<String>, Vec<String>) =
                    paths.iter().cloned().partition(|t| {
                        p.is_dirty(t)
                            && !discarded.contains(&(project, t.clone()))
                            && !other.is_some_and(|o| o.tabs.contains(t))
                    });
                let next = tabs::close_tabs(&p.tabs, *side, &closable);
                let action = Action::Bulk {
                    side: *side,
                    paths: kept.clone(),
                };
                self.set_tabs(project, next, window, cx);
                if let Some(path) = kept.first().cloned() {
                    self.raise_guard(project, path, action, discarded, cx);
                }
                return;
            }
        };
        if let Some(path) = ask {
            self.raise_guard(project, path, action, discarded, cx);
            return;
        }
        self.set_tabs(project, next, window, cx);
    }

    pub(super) fn raise_guard(
        &mut self,
        project: i64,
        path: String,
        action: Action,
        discarded: Vec<(i64, String)>,
        cx: &mut Context<Self>,
    ) {
        if let Some(p) = self.files.projects.get_mut(&project) {
            p.menu = None;
            p.guard = Some(Guard {
                path,
                action,
                discarded,
            });
            cx.notify();
        }
    }

    /// Cmd-W.
    fn close_active_tab(&mut self, project: i64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.tabs_of(project) else {
            return;
        };
        let side = t.focused;
        let active = tabs::pane_of(t, side).and_then(|p| p.active.clone());
        if let Some(path) = active {
            self.close_tab_at(project, side, &path, window, cx);
        }
    }

    /// Ctrl-Tab / Ctrl-Shift-Tab.
    fn cycle_active_tab(
        &mut self,
        project: i64,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(t) = self.tabs_of(project)
            && let Some(next) = tabs::cycle_tab(t, t.focused, forward)
        {
            self.set_tabs(project, next, window, cx);
        }
    }

    fn split(&mut self, project: i64, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(t) = self.tabs_of(project)
            && let Some(next) = tabs::split_pane(t)
        {
            self.set_tabs(project, next, window, cx);
        }
    }

    fn unsplit(&mut self, project: i64, window: &mut Window, cx: &mut Context<Self>) {
        self.run_action(project, Action::Unsplit, Vec::new(), window, cx);
    }

    /// A menu item that closes several tabs of one pane. A dirty file's last
    /// tab stays open behind the guard (the first such one asks).
    fn bulk_close(
        &mut self,
        project: i64,
        side: PaneSide,
        path: &str,
        action: BulkClose,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = self.files.projects.get(&project) else {
            return;
        };
        let paths = tabs::bulk_close_targets(&p.tabs, side, path, action, &dirty_paths(p));
        self.run_action(
            project,
            Action::Bulk { side, paths },
            Vec::new(),
            window,
            cx,
        );
    }

    /// Folds a restored split that the screen has no room for (the web folds
    /// at load on its narrow tier). The room is unknown until the first paint,
    /// so this runs from each refresh until it is known; the fold is not
    /// written back, so a wider window gets the split again.
    pub(super) fn fold_restored(&mut self, project: i64) {
        if self.files.room.get() <= 0. {
            return;
        }
        let narrow = !self.can_split();
        let Some(p) = self.files.projects.get_mut(&project) else {
            return;
        };
        if std::mem::replace(&mut p.folded, true) || !narrow || p.tabs.right.is_none() {
            return;
        }
        p.tabs = tabs::collapse_split(&p.tabs);
        let open = tabs::open_paths(&p.tabs);
        p.docs.retain(|path, _| open.contains(path));
    }

    fn open_tab_menu(&mut self, project: i64, side: PaneSide, path: String, at: (f32, f32)) {
        let area = self.files.area.get();
        let (x, y) = tabs::clamp_menu(
            f64::from(at.0 - f32::from(area.origin.x)),
            f64::from(at.1 - f32::from(area.origin.y)),
            f64::from(MENU_W),
            f64::from(MENU_ROW_H * 5.),
            f64::from(f32::from(area.size.width)),
            f64::from(f32::from(area.size.height)),
        );
        if let Some(p) = self.files.projects.get_mut(&project) {
            p.menu = Some(TabMenu {
                side,
                path,
                x: x as f32,
                y: y as f32,
            });
        }
    }

    fn close_tab_menu(&mut self, project: i64, cx: &mut Context<Self>) {
        if let Some(p) = self.files.projects.get_mut(&project)
            && p.menu.take().is_some()
        {
            cx.notify();
        }
    }

    /// A tab dropped on `to`'s strip at pointer `x`.
    fn drop_tab(
        &mut self,
        project: i64,
        from: &DraggedTab,
        to: PaneSide,
        x: f64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rects = self.files.rects[side_index(to)].borrow().clone();
        let index = tabs::drop_index(&rects, x);
        let source = TabSource {
            side: from.side,
            path: from.path.clone(),
        };
        if let Some(t) = self.tabs_of(project)
            && let Some(next) = tabs::move_tab(t, &source, to, index)
        {
            self.set_tabs(project, next, window, cx);
        }
    }

    /// A tab dropped on the content area's right edge while unsplit.
    fn drop_to_split(
        &mut self,
        project: i64,
        from: &DraggedTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let source = TabSource {
            side: from.side,
            path: from.path.clone(),
        };
        if let Some(t) = self.tabs_of(project)
            && let Some(next) = tabs::split_with_tab(t, &source)
        {
            self.set_tabs(project, next, window, cx);
        }
    }

    /// The pointer went down on the divider: a second press resets the ratio.
    fn split_edge_down(&mut self, clicks: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(project) = self.files_project() else {
            return;
        };
        if clicks >= 2 {
            self.files.split_drag = false;
            if let Some(t) = self.tabs_of(project) {
                let next = tabs::set_ratio(t, tabs::DEFAULT_RATIO);
                self.set_tabs(project, next, window, cx);
            }
        } else {
            self.files.split_drag = true;
        }
    }

    /// The pointer moved with the button down: the ratio follows it.
    pub(super) fn split_edge_move(&mut self, x: f32, cx: &mut Context<Self>) {
        if !self.files.split_drag {
            return;
        }
        let Some(project) = self.files_project() else {
            return;
        };
        let content = self.files.content.get();
        let width = f32::from(content.size.width);
        if width <= 0. {
            return;
        }
        let ratio = f64::from((x - f32::from(content.origin.x)) / width);
        if let Some(p) = self.files.projects.get_mut(&project) {
            p.tabs = tabs::set_ratio(&p.tabs, ratio);
            cx.notify();
        }
    }

    /// The button came up: the ratio is kept.
    pub(super) fn split_edge_up(&mut self, cx: &mut Context<Self>) {
        if !std::mem::take(&mut self.files.split_drag) {
            return;
        }
        if let Some(project) = self.files_project() {
            self.persist_tabs(project);
        }
        cx.notify();
    }
}

fn dirty_paths(p: &ProjectFiles) -> BTreeSet<String> {
    p.docs
        .iter()
        .filter(|(_, d)| d.editor.as_ref().is_some_and(|ed| ed.dirty))
        .map(|(path, _)| path.clone())
        .collect()
}

/// The content half: both panes with their strips and the divider.
pub(super) fn render(
    main: &WeakEntity<Main>,
    state: &Main,
    project: i64,
    p: &ProjectFiles,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let split = p.tabs.right.is_some();
    let content = state.files.content.clone();
    for r in &state.files.rects {
        r.borrow_mut().clear();
    }
    let handle = {
        let down = main.clone();
        tagged("files-split-resize".to_string(), "Resize the panes")
            .w(px(HANDLE_W))
            .flex_none()
            .h_full()
            .cursor_col_resize()
            .hover(|s| s.bg(crate::theme::palette(cx).cyan_dim))
            .on_mouse_down(MouseButton::Left, move |e: &MouseDownEvent, window, cx| {
                let clicks = e.click_count;
                down.update(cx, |m, cx| m.split_edge_down(clicks, window, cx))
                    .ok();
            })
    };
    let dragging = cx.has_active_drag();
    let edge =
        (!split && dragging && state.can_split() && p.tabs.left.tabs.len() >= 2).then(|| {
            let drop = main.clone();
            tagged("files-split-drop".to_string(), "Drop to split")
                .absolute()
                .top_0()
                .right_0()
                .bottom_0()
                .w(px(EDGE_W))
                .bg(theme.list_active)
                .opacity(0.5)
                .on_drop(move |d: &DraggedTab, window, cx| {
                    let d = d.clone();
                    drop.update(cx, |m, cx| m.drop_to_split(project, &d, window, cx))
                        .ok();
                })
        });
    let area = div()
        .relative()
        .flex_1()
        .min_h(px(0.))
        .min_w(px(0.))
        .flex()
        .child(
            canvas(move |bounds, _, _| content.set(bounds), |_, _, _, _| {})
                .absolute()
                .size_full(),
        )
        .child(pane(main, state, project, p, PaneSide::Left, cx))
        .when(split, |d| {
            d.child(handle)
                .child(pane(main, state, project, p, PaneSide::Right, cx))
        })
        .children(edge);
    div()
        .flex_1()
        .min_w(px(0.))
        .min_h(px(0.))
        .flex()
        .flex_col()
        // `.files-content-pane`: a `--surface` card at `--r-md`, a 10px lead
        // after the 6px handle making the web's 1rem gap.
        .ml(px(10.))
        .bg(crate::theme::palette(cx).surface)
        .rounded(crate::theme::tokens::RADIUS_MD)
        .overflow_hidden()
        .when_some(p.guard.as_ref(), |d, g| {
            d.child(editor::render_guard(
                main,
                project,
                &g.path,
                matches!(g.action, Action::Quit),
                cx,
            ))
        })
        .child(area)
        .into_any_element()
}

/// One pane: its strip over the active file.
fn pane(
    main: &WeakEntity<Main>,
    state: &Main,
    project: i64,
    p: &ProjectFiles,
    side: PaneSide,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    let hairline = crate::theme::palette(cx).hairline;
    let Some(pane) = tabs::pane_of(&p.tabs, side) else {
        return div().into_any_element();
    };
    let split = p.tabs.right.is_some();
    let focused = p.tabs.focused == side;
    let body = match pane.active.as_deref() {
        None => div()
            .flex_1()
            .min_w(px(0.))
            .flex()
            .flex_col()
            .p(px(12.))
            .child(
                tagged("file-view-empty".to_string(), tree::SELECT_A_FILE)
                    .role(Role::Label)
                    .text_color(muted)
                    .child(tree::SELECT_A_FILE),
            )
            .into_any_element(),
        Some(path) => {
            let doc = p.docs.get(path);
            let preview = preview::pane_body(main, state, project, p, side, path, cx);
            let toggle =
                doc.and_then(|d| preview::toggle(main, project, path, d, split && !focused, cx));
            let body = match preview {
                Some(shown) => shown,
                None => match doc.and_then(|d| d.editor.as_ref()) {
                    Some(ed) if focused => {
                        let wrap = editor::stored_wrap(state.layout.panels.get(WRAP_KEY));
                        editor::render(main, project, ed, wrap, cx)
                    }
                    // The editor is in the other pane: what it holds now.
                    Some(ed) => {
                        let doc = doc.expect("an editor has a doc");
                        let mut cache = doc.mirror.borrow_mut();
                        if cache.as_ref().is_none_or(|(at, _)| *at != ed.edits) {
                            let text = ed.state.read(cx).value().to_string();
                            let lines = tree::display_lines(&text)
                                .into_iter()
                                .map(SharedString::from)
                                .collect();
                            *cache = Some((ed.edits, Arc::new(lines)));
                        }
                        let lines = cache.as_ref().map(|(_, l)| l.clone());
                        drop(cache);
                        view_pane(path, Some(doc), lines, true, cx)
                    }
                    None => view_pane(path, doc, None, split && !focused, cx),
                },
            };
            match toggle {
                Some(bar) => div()
                    .flex_1()
                    .min_w(px(0.))
                    .min_h(px(0.))
                    .flex()
                    .flex_col()
                    .child(bar)
                    .child(body)
                    .into_any_element(),
                None => body,
            }
        }
    };
    let down = main.clone();
    let name = match side {
        PaneSide::Left => "files-pane-left",
        PaneSide::Right => "files-pane-right",
    };
    tagged(name.to_string(), name)
        .role(Role::Group)
        .min_w(px(0.))
        .min_h(px(0.))
        .flex()
        .flex_col()
        .when(split && side == PaneSide::Left, |d| {
            d.w(relative(p.tabs.ratio as f32)).flex_none()
        })
        .when(!(split && side == PaneSide::Left), |d| d.flex_1())
        .capture_any_mouse_down(move |_, window, cx| {
            down.update(cx, |m, cx| m.focus_side(project, side, window, cx))
                .ok();
        })
        .child(strip(main, state, project, p, side, pane, focused, cx))
        .child(
            div()
                .flex_1()
                .min_h(px(0.))
                .flex()
                .border_t_1()
                .border_color(hairline)
                .child(body),
        )
        .into_any_element()
}

/// A pane's tab strip, with the split button at its end.
#[allow(clippy::too_many_arguments)]
fn strip(
    main: &WeakEntity<Main>,
    state: &Main,
    project: i64,
    p: &ProjectFiles,
    side: PaneSide,
    pane: &tabs::Pane,
    focused: bool,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let (muted, hot) = (theme.muted_foreground, theme.list_active);
    let pal = crate::theme::palette(cx);
    let (panel, edge, amber) = (pal.panel, pal.border, pal.amber);
    let split = p.tabs.right.is_some();
    let rects = state.files.rects[side_index(side)].clone();
    let tabs_el: Vec<AnyElement> = pane
        .tabs
        .iter()
        .map(|path| {
            let on = pane.active.as_deref() == Some(path.as_str());
            let dirty = p.is_dirty(path);
            let (act, menu, close) = (main.clone(), main.clone(), main.clone());
            let (path_a, path_m, path_c) = (path.clone(), path.clone(), path.clone());
            let rects = rects.clone();
            let drag = DraggedTab {
                side,
                path: path.clone(),
            };
            let ghost = SharedString::from(tab_name(path).to_string());
            // `.files-tab`: sans .8rem, a `--border` rule on its right, the
            // active tab on `--panel` with a 2px underline in the file's
            // language accent.
            let accent = super::syntax::accent_of_name(tab_name(path), pal);
            let underline = gpui::BoxShadow::new(px(0.), px(-2.), accent);
            tagged(tab_id("file-tab", side, path), path.clone())
                .relative()
                .flex()
                .items_center()
                .gap_1()
                .h_full()
                .pl(px(8.))
                .pr(px(4.))
                .flex_shrink(1.)
                .min_w(px(48.))
                .text_size(px(12.8))
                .text_color(accent)
                .border_r_1()
                .border_color(edge)
                .cursor_pointer()
                .when(on, move |d| d.bg(panel).shadow(vec![underline.inset()]))
                .hover(move |s| s.bg(panel))
                .on_click(move |_, window, cx| {
                    let path = path_a.clone();
                    act.update(cx, |m, cx| m.activate(project, side, &path, window, cx))
                        .ok();
                })
                .on_mouse_down(MouseButton::Right, move |e: &MouseDownEvent, _, cx| {
                    let at = (f32::from(e.position.x), f32::from(e.position.y));
                    let path = path_m.clone();
                    menu.update(cx, |m, cx| {
                        m.open_tab_menu(project, side, path, at);
                        cx.notify();
                    })
                    .ok();
                })
                .on_drag(drag, move |_, _, _, cx| cx.new(|_| TabGhost(ghost.clone())))
                .child(
                    canvas(
                        move |bounds, _, _| {
                            rects.borrow_mut().push(TabRect {
                                left: f64::from(f32::from(bounds.origin.x)),
                                right: f64::from(f32::from(bounds.origin.x + bounds.size.width)),
                            })
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .size_full(),
                )
                .child(
                    div()
                        .min_w(px(0.))
                        .truncate()
                        .child(tab_name(path).to_string()),
                )
                .when(dirty, |d| {
                    d.child(div().text_size(px(11.2)).text_color(amber).child("●"))
                })
                .child(
                    tagged(
                        tab_id("file-tab-close", side, path),
                        format!("Close {path}"),
                    )
                    .flex_none()
                    .px_1()
                    .text_color(muted)
                    .opacity(0.6)
                    .hover(|s| s.opacity(1.))
                    .child("×")
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        let path = path_c.clone();
                        close
                            .update(cx, |m, cx| m.close_tab_at(project, side, &path, window, cx))
                            .ok();
                    }),
                )
                .into_any_element()
        })
        .collect();
    let button = |id: &str, text: &str| {
        crate::theme::button(tagged(id.to_string(), text.to_string()), false, true, cx)
            .flex_none()
            .mx_1()
            .text_size(px(12.8))
            .cursor_pointer()
            .child(text.to_string())
    };
    let toggle = (side == PaneSide::Right
        || (!split && pane.active.is_some() && state.can_split()))
    .then(|| {
        let click = main.clone();
        if split {
            button("files-unsplit", "Unsplit").on_click(move |_, window, cx| {
                click
                    .update(cx, |m, cx| m.unsplit(project, window, cx))
                    .ok();
            })
        } else {
            button("files-split", "Split").on_click(move |_, window, cx| {
                click.update(cx, |m, cx| m.split(project, window, cx)).ok();
            })
        }
    });
    let drop = main.clone();
    tagged(
        match side {
            PaneSide::Left => "files-strip-left",
            PaneSide::Right => "files-strip-right",
        }
        .to_string(),
        "Open files",
    )
    .role(Role::Group)
    .flex()
    .items_center()
    .h(px(STRIP_H))
    .flex_none()
    // `.files-tab-strip`: `--bg`, `--panel-raised` while its pane has focus, a
    // hairline under it (the pane body's top rule).
    .bg(if focused { pal.panel_raised } else { pal.bg })
    .on_drop(move |d: &DraggedTab, window, cx| {
        let (d, x) = (d.clone(), f64::from(f32::from(window.mouse_position().x)));
        drop.update(cx, |m, cx| m.drop_tab(project, &d, side, x, window, cx))
            .ok();
    })
    .drag_over::<DraggedTab>(move |s, _, _, _| s.bg(hot))
    .child(
        div()
            .flex()
            .flex_1()
            .min_w(px(0.))
            .h_full()
            .overflow_hidden()
            .children(tabs_el),
    )
    .children(toggle)
    .into_any_element()
}

/// The tab menu over the Files screen while it is open: Close, Close
/// others, Close to the right, Close all. An item with nothing to close is
/// shown disabled.
pub(super) fn menu(
    main: &WeakEntity<Main>,
    _state: &Main,
    project: i64,
    p: &ProjectFiles,
    cx: &App,
) -> Option<AnyElement> {
    let m = p.menu.as_ref()?;
    let theme = cx.theme();
    let (muted, border, hot) = (theme.muted_foreground, theme.border, theme.list_active);
    let dirty = dirty_paths(p);
    let item = |id: &str, text: &str, enabled: bool| {
        let row = tagged(id.to_string(), text.to_string())
            .h(px(MENU_ROW_H))
            .flex_none()
            .flex()
            .items_center()
            .px_2()
            .child(text.to_string());
        if enabled {
            row.cursor_pointer().hover(move |s| s.bg(hot))
        } else {
            row.text_color(muted)
        }
    };
    let (side, path) = (m.side, m.path.clone());
    let items: [(&str, &str, Option<BulkClose>); 4] = [
        ("file-tab-menu-close", "Close", None),
        (
            "file-tab-menu-others",
            "Close others",
            Some(BulkClose::Others),
        ),
        (
            "file-tab-menu-right",
            "Close to the right",
            Some(BulkClose::Right),
        ),
        ("file-tab-menu-all", "Close all", Some(BulkClose::All)),
    ];
    let rows: Vec<AnyElement> = items
        .into_iter()
        .map(|(id, text, action)| {
            let enabled = action.is_none_or(|a| {
                !tabs::bulk_close_targets(&p.tabs, side, &path, a, &dirty).is_empty()
            });
            let row = item(id, text, enabled);
            if !enabled {
                return row.into_any_element();
            }
            let (main, path) = (main.clone(), path.clone());
            row.on_click(move |_, window, cx| {
                let path = path.clone();
                main.update(cx, |m, cx| match action {
                    None => m.close_tab_at(project, side, &path, window, cx),
                    Some(a) => m.bulk_close(project, side, &path, a, window, cx),
                })
                .ok();
            })
            .into_any_element()
        })
        .collect();
    let (down_l, down_r) = (main.clone(), main.clone());
    Some(
        div()
            .absolute()
            .size_full()
            .top_0()
            .left_0()
            .child(
                tagged("file-tab-menu-backdrop".to_string(), "Close the menu")
                    .absolute()
                    .size_full()
                    .occlude()
                    .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                        down_l
                            .update(cx, |m, cx| m.close_tab_menu(project, cx))
                            .ok();
                    })
                    .on_mouse_down(MouseButton::Right, move |_, _, cx| {
                        down_r
                            .update(cx, |m, cx| m.close_tab_menu(project, cx))
                            .ok();
                    }),
            )
            .child(
                tagged("file-tab-menu".to_string(), "Tab menu")
                    .role(Role::Group)
                    .absolute()
                    .left(px(m.x))
                    .top(px(m.y))
                    .w(px(MENU_W))
                    .flex()
                    .flex_col()
                    .py_1()
                    .rounded(theme.radius)
                    .border_1()
                    .border_color(border)
                    .bg(theme.popover)
                    .shadow_md()
                    .occlude()
                    .children(rows),
            )
            .into_any_element(),
    )
}
