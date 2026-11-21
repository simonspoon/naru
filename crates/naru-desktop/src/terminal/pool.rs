//! What `Main` keeps of a scope's terminals (task 2937): the split tree of its
//! panes, the pool of shells keyed by leaf id, the pane that last had the
//! keyboard, and the GPUI side of the tree (panes with their chrome,
//! dividers, the drags, the methods that new, split, close, move, resize and
//! flip). A shell belongs to its leaf id, never to a place in the tree, so a
//! re-layout never recreates it. The tree's shape is kept in the layout file
//! (`terminal-panes`); the shells are not, they start again on the next launch.

use super::panes::{
    self, DropEdge, MIN_PANE_PX, Orientation, Point, Rect, Split, append_leaf, empty_root,
    leaf_ids, remove_leaf, replace_at_path, resolve_drop, split_at, split_with_new_leaf,
    toggle_divider,
};
use super::pty::Launch;
use super::{Entry, Scope, TerminalView};
use crate::Main;
use crate::panels::tagged;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Bounds, Context, Entity, InteractiveElement, IntoElement,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, Render, Role,
    SharedString, StatefulInteractiveElement, Styled, WeakEntity, Window, canvas, div, px,
    relative,
};
use gpui_component::ActiveTheme;
use naru::core::config::workspace_dir;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// Where the trees live in `Layout::panels`: one object, a tree per scope.
const PANES_KEY: &str = "terminal-panes";

/// A pane's header, a divider's thickness, in pixels.
const HEADER_H: f32 = 24.;
const DIVIDER_W: f32 = 12.;

/// One scope's panes.
pub(super) struct Panes {
    tree: Split,
    shells: HashMap<String, Entity<TerminalView>>,
    /// The leaves that run `claude attach <id>` and the agent each attaches:
    /// transient, as the web's agent tabs are, so never saved in the layout.
    pub(super) agents: HashMap<String, String>,
    /// The leaf that last had the keyboard.
    active: Option<String>,
    /// Where every new pane's shell starts.
    pub(super) cwd: PathBuf,
    /// Why the last new pane would not start.
    error: Option<String>,
}

impl Panes {
    fn active_id(&self) -> Option<String> {
        self.active
            .clone()
            .filter(|id| self.shells.contains_key(id))
            .or_else(|| leaf_ids(&self.tree).into_iter().next())
    }

    /// The pane `terminal_view` answers with: the one that last had the
    /// keyboard, else the first.
    pub(super) fn active_view(&self) -> Option<Entity<TerminalView>> {
        self.shells.get(&self.active_id()?).cloned()
    }

    /// Every pane's shell, in leaf order.
    fn views(&self) -> Vec<Entity<TerminalView>> {
        leaf_ids(&self.tree)
            .iter()
            .filter_map(|id| self.shells.get(id).cloned())
            .collect()
    }
}

/// A divider being dragged: where it started, and the two neighbours' ratios.
#[derive(Clone)]
struct DividerDrag {
    scope: Scope,
    path: Vec<usize>,
    i: usize,
    orientation: Orientation,
    start_pos: f32,
    start_a: f32,
    start_b: f32,
    /// The split's size along the drag's axis.
    container: f32,
}

/// What the screen measures and the pointer is doing.
#[derive(Default)]
pub(super) struct Ui {
    /// Where each split and pane was laid out last frame, by id.
    rects: Rc<RefCell<HashMap<String, Bounds<Pixels>>>>,
    /// The pane a dragged pane is over, and the edge it would split.
    zone: Rc<RefCell<Option<(String, DropEdge)>>>,
    divider: Option<DividerDrag>,
}

/// A pane dragged by its grip.
#[derive(Clone)]
struct DraggedPane {
    id: String,
}

/// What follows the pointer while a pane is dragged.
struct PaneGhost(SharedString);

impl Render for PaneGhost {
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

/// A pane's title: `shell`, or `agent <id>` for an attached agent session.
fn pane_title(agent: Option<&String>) -> String {
    match agent {
        Some(agent) => format!("agent {agent}"),
        None => "shell".to_string(),
    }
}

fn scope_key(scope: Scope) -> String {
    match scope {
        Scope::Global => "global".to_string(),
        Scope::Project(id) => format!("project:{id}"),
    }
}

fn spawn_view(
    cwd: &Path,
    launch: Launch,
    cx: &mut Context<Main>,
) -> Result<Entity<TerminalView>, String> {
    let (session, wake) = super::pty::Session::spawn(cwd, &launch)?;
    let cwd = cwd.to_path_buf();
    Ok(cx.new(|cx| TerminalView::new(cwd, launch, session, wake, cx)))
}

fn rect_of(b: Bounds<Pixels>) -> Rect {
    Rect {
        left: f32::from(b.origin.x),
        top: f32::from(b.origin.y),
        width: f32::from(b.size.width),
        height: f32::from(b.size.height),
    }
}

fn point_of(p: gpui::Point<Pixels>) -> Point {
    Point {
        x: f32::from(p.x),
        y: f32::from(p.y),
    }
}

impl Main {
    /// Every shell of a scope, in leaf order.
    pub fn terminal_views(&self, scope: Scope) -> Vec<Entity<TerminalView>> {
        match self.terminal.sessions.get(&scope) {
            Some(Entry::Live(p)) => p.views(),
            _ => Vec::new(),
        }
    }

    /// Every pane's title, in leaf order (`shell` or `agent <id>`).
    pub fn terminal_pane_titles(&self, scope: Scope) -> Vec<String> {
        match self.terminal.sessions.get(&scope) {
            Some(Entry::Live(p)) => leaf_ids(&p.tree)
                .iter()
                .map(|id| pane_title(p.agents.get(id)))
                .collect(),
            _ => Vec::new(),
        }
    }

    /// A scope's split tree.
    pub fn terminal_tree(&self, scope: Scope) -> Option<Split> {
        match self.terminal.sessions.get(&scope)? {
            Entry::Live(p) => Some(p.tree.clone()),
            Entry::Unavailable(_) => None,
        }
    }

    pub(super) fn panes_mut(&mut self, scope: Scope) -> Option<&mut Panes> {
        match self.terminal.sessions.get_mut(&scope)? {
            Entry::Live(p) => Some(p),
            Entry::Unavailable(_) => None,
        }
    }

    /// The tree saved for a scope, made safe.
    fn saved_terminal_tree(&self, scope: Scope) -> Option<Split> {
        let value = self.layout.panels.get(PANES_KEY)?.get(scope_key(scope))?;
        let tree: Split = serde_json::from_value(value.clone()).ok()?;
        Some(panes::sanitize(tree))
    }

    /// Keeps a scope's tree in the layout file when it changed.
    fn store_terminal_tree(&mut self, scope: Scope, tree: &Split) {
        // Agent panes are transient: the saved tree holds shells only.
        let agents: HashSet<&String> = match self.terminal.sessions.get(&scope) {
            Some(Entry::Live(p)) => p.agents.keys().collect(),
            _ => HashSet::new(),
        };
        let saved = if agents.is_empty() {
            tree.clone()
        } else {
            let stripped = agents
                .into_iter()
                .fold(tree.clone(), |t, id| remove_leaf(t, id));
            panes::sanitize(stripped)
        };
        let Ok(value) = serde_json::to_value(&saved) else {
            return;
        };
        let all = self
            .layout
            .panels
            .entry(PANES_KEY.to_string())
            .or_insert_with(|| serde_json::json!({}));
        if !all.is_object() {
            *all = serde_json::json!({});
        }
        let key = scope_key(scope);
        if let Some(map) = all.as_object_mut()
            && map.get(&key) != Some(&value)
        {
            map.insert(key, value);
            self.save();
        }
    }

    /// Opens a scope's panes in `cwd`: the saved tree with a fresh shell in
    /// every leaf, else one pane. One shell that will not start leaves the
    /// scope unavailable with its message.
    pub(super) fn start_terminal(
        &mut self,
        scope: Scope,
        cwd: PathBuf,
        cx: &mut Context<Self>,
    ) -> Entry {
        let tree = self
            .saved_terminal_tree(scope)
            .filter(|t| !leaf_ids(t).is_empty())
            .unwrap_or_else(|| append_leaf(empty_root()).0);
        let mut shells = HashMap::new();
        for id in leaf_ids(&tree) {
            match spawn_view(&cwd, Launch::Shell, cx) {
                Ok(view) => {
                    shells.insert(id, view);
                }
                Err(e) => {
                    eprintln!("naru-desktop: terminal {scope:?}: {e}");
                    return Entry::Unavailable(e);
                }
            }
        }
        self.store_terminal_tree(scope, &tree);
        Entry::Live(Panes {
            active: leaf_ids(&tree).into_iter().next(),
            tree,
            shells,
            agents: HashMap::new(),
            cwd,
            error: None,
        })
    }

    /// A new tree: kept, written to the layout, drawn.
    fn commit_terminal_tree(&mut self, scope: Scope, tree: Split, cx: &mut Context<Self>) {
        self.store_terminal_tree(scope, &tree);
        if let Some(p) = self.panes_mut(scope) {
            p.tree = tree;
        }
        self.terminal.ui.rects.borrow_mut().clear();
        cx.notify();
    }

    /// Hands the keyboard to a pane and remembers it.
    fn focus_terminal_leaf(
        &mut self,
        scope: Scope,
        id: &str,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = self.panes_mut(scope) else {
            return;
        };
        let Some(view) = p.shells.get(id).cloned() else {
            return;
        };
        p.active = Some(id.to_string());
        let focus = view.read(cx).focus.clone();
        cx.defer_in(window, move |_, window, cx| window.focus(&focus, cx));
        cx.notify();
    }

    /// A pane's grid or title was pressed: it is the active pane and has the
    /// keyboard, so its border and its keys agree.
    fn terminal_activate(
        &mut self,
        scope: Scope,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = self.panes_mut(scope) else {
            return;
        };
        let Some(view) = p.shells.get(id).cloned() else {
            return;
        };
        p.active = Some(id.to_string());
        let focus = view.read(cx).focus.clone();
        window.focus(&focus, cx);
        cx.notify();
    }

    /// Starts a shell for a new leaf `make` adds to the tree, and gives it the
    /// keyboard.
    pub(super) fn grow_terminal(
        &mut self,
        scope: Scope,
        launch: Launch,
        window: &Window,
        cx: &mut Context<Self>,
        make: impl FnOnce(Split) -> Option<(Split, String)>,
    ) {
        let Some(p) = self.panes_mut(scope) else {
            return;
        };
        let Some((tree, id)) = make(p.tree.clone()) else {
            return;
        };
        // An attach client runs where serve's `bridge_attach` does.
        let cwd = match launch {
            Launch::Shell => p.cwd.clone(),
            Launch::Attach(_) => workspace_dir(),
        };
        let agent = match &launch {
            Launch::Attach(agent) => Some(agent.clone()),
            Launch::Shell => None,
        };
        match spawn_view(&cwd, launch, cx) {
            Ok(view) => {
                if let Some(p) = self.panes_mut(scope) {
                    p.shells.insert(id.clone(), view);
                    if let Some(agent) = agent {
                        p.agents.insert(id.clone(), agent);
                    }
                    p.error = None;
                }
                self.commit_terminal_tree(scope, tree, cx);
                self.focus_terminal_leaf(scope, &id, window, cx);
            }
            Err(e) => {
                eprintln!("naru-desktop: terminal {scope:?}: {e}");
                if let Some(p) = self.panes_mut(scope) {
                    p.error = Some(e);
                }
                cx.notify();
            }
        }
    }

    /// `+ new shell`: a pane at the end of the root.
    fn terminal_new_pane(&mut self, scope: Scope, window: &Window, cx: &mut Context<Self>) {
        self.grow_terminal(scope, Launch::Shell, window, cx, |t| Some(append_leaf(t)));
    }

    /// Splits a pane with a new one beside it (a row) or below it (a column).
    fn terminal_split_pane(
        &mut self,
        scope: Scope,
        id: &str,
        orientation: Orientation,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let id = id.to_string();
        self.grow_terminal(scope, Launch::Shell, window, cx, move |t| {
            split_with_new_leaf(t, &id, orientation)
        });
    }

    /// Closes a pane and ends its shell. A closed focused pane hands the
    /// keyboard to the next one, else the one before.
    fn terminal_close_pane(
        &mut self,
        scope: Scope,
        id: &str,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = self.panes_mut(scope) else {
            return;
        };
        let order = leaf_ids(&p.tree);
        let Some(at) = order.iter().position(|l| l == id) else {
            return;
        };
        let tree = remove_leaf(p.tree.clone(), id);
        let was_active = p.active_id().as_deref() == Some(id);
        let removed = p.shells.remove(id);
        p.agents.remove(id);
        let neighbour = order
            .get(at + 1)
            .or_else(|| at.checked_sub(1).and_then(|i| order.get(i)))
            .cloned();
        p.active = if was_active {
            neighbour.clone()
        } else {
            p.active.take()
        };
        // The entity may outlive this (the window's input handler holds it
        // until the next frame): end the shell now, not at the drop.
        if let Some(view) = removed {
            view.update(cx, |v, _| v.session.kill());
        }
        self.commit_terminal_tree(scope, tree, cx);
        if let (true, Some(next)) = (was_active, neighbour) {
            self.focus_terminal_leaf(scope, &next, window, cx);
        }
    }

    /// A pane dropped on another: the edge splits it, the middle moves it.
    fn terminal_drop(
        &mut self,
        scope: Scope,
        active: &str,
        over: &str,
        at: gpui::Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        *self.terminal.ui.zone.borrow_mut() = None;
        let Some(rect) = self.terminal.ui.rects.borrow().get(over).copied() else {
            return;
        };
        let Some(Entry::Live(p)) = self.terminal.sessions.get(&scope) else {
            return;
        };
        if let Some(tree) = resolve_drop(&p.tree, active, over, Some(point_of(at)), rect_of(rect)) {
            self.commit_terminal_tree(scope, tree, cx);
        }
    }

    /// Flips the divider between `children[i]` and `children[i + 1]`.
    fn terminal_toggle_divider(
        &mut self,
        scope: Scope,
        path: &[usize],
        i: usize,
        cx: &mut Context<Self>,
    ) {
        let Some(Entry::Live(p)) = self.terminal.sessions.get(&scope) else {
            return;
        };
        let tree = toggle_divider(p.tree.clone(), path, i);
        self.commit_terminal_tree(scope, tree, cx);
    }

    /// A divider was pressed: remember where, and the two ratios it moves.
    fn terminal_divider_down(
        &mut self,
        scope: Scope,
        path: Vec<usize>,
        i: usize,
        at: gpui::Point<Pixels>,
    ) {
        let Some(Entry::Live(p)) = self.terminal.sessions.get(&scope) else {
            return;
        };
        let Some(split) = split_at(&p.tree, &path) else {
            return;
        };
        let (Some(a), Some(b)) = (split.children.get(i), split.children.get(i + 1)) else {
            return;
        };
        let rect = self.terminal.ui.rects.borrow().get(&split.id).copied();
        let orientation = split.orientation;
        let at = point_of(at);
        let (start_pos, container) = match (orientation, rect.map(rect_of)) {
            (Orientation::Row, Some(r)) => (at.x, r.width),
            (Orientation::Column, Some(r)) => (at.y, r.height),
            (_, None) => (0., 0.),
        };
        self.terminal.ui.divider = Some(DividerDrag {
            scope,
            path,
            i,
            orientation,
            start_pos,
            start_a: a.ratio,
            start_b: b.ratio,
            container,
        });
    }

    /// The pointer moved with a divider held: the pixel delta becomes a ratio
    /// delta against the two neighbours' sum, neither under `MIN_PANE_PX`.
    fn terminal_divider_move(&mut self, at: gpui::Point<Pixels>, cx: &mut Context<Self>) {
        let Some(d) = self.terminal.ui.divider.clone() else {
            return;
        };
        // Too small to hold two panes at their floor: nothing to drag.
        if d.container < 2. * MIN_PANE_PX {
            return;
        }
        let at = point_of(at);
        let pos = match d.orientation {
            Orientation::Row => at.x,
            Orientation::Column => at.y,
        };
        let sum = d.start_a + d.start_b;
        let min = MIN_PANE_PX / d.container * sum;
        let next_a = (d.start_a + (pos - d.start_pos) / d.container * sum)
            .max(min)
            .min(sum - min);
        let Some(p) = self.panes_mut(d.scope) else {
            return;
        };
        p.tree = replace_at_path(p.tree.clone(), &d.path, |mut n| {
            if let Some(c) = n.children.get_mut(d.i) {
                c.ratio = next_a;
            }
            if let Some(c) = n.children.get_mut(d.i + 1) {
                c.ratio = sum - next_a;
            }
            n
        });
        cx.notify();
    }

    /// The button came up: the ratios are kept.
    fn terminal_divider_up(&mut self, cx: &mut Context<Self>) {
        if let Some(d) = self.terminal.ui.divider.take() {
            if let Some(Entry::Live(p)) = self.terminal.sessions.get(&d.scope) {
                let tree = p.tree.clone();
                self.store_terminal_tree(d.scope, &tree);
            }
            cx.notify();
        }
    }
}

/// What every pane and divider of one frame draws from.
struct View<'a> {
    main: &'a WeakEntity<Main>,
    scope: Scope,
    panes: &'a Panes,
    /// A leaf's position in leaf order.
    order: HashMap<String, usize>,
    active: Option<String>,
    rects: Rc<RefCell<HashMap<String, Bounds<Pixels>>>>,
    zone: Rc<RefCell<Option<(String, DropEdge)>>>,
    dragging: bool,
    cx: &'a App,
}

/// The screen's body for a scope that has shells: the header (title, pane
/// count, `+ new shell`) over the tree.
pub(super) fn render(
    main: &WeakEntity<Main>,
    state: &Main,
    scope: Scope,
    panes: &Panes,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    let ids = leaf_ids(&panes.tree);
    let view = View {
        main,
        scope,
        panes,
        order: ids.iter().cloned().zip(0..).collect(),
        active: panes.active_id(),
        rects: state.terminal.ui.rects.clone(),
        zone: state.terminal.ui.zone.clone(),
        dragging: cx.has_active_drag(),
        cx,
    };
    let count = format!(
        "{} pane{}",
        ids.len(),
        if ids.len() == 1 { "" } else { "s" }
    );
    let (new, attach) = (main.clone(), main.clone());
    let (mv, up, out) = (main.clone(), main.clone(), main.clone());
    let body = div()
        .flex_1()
        .min_h(px(0.))
        .min_w(px(0.))
        .flex()
        .when(!panes.tree.children.is_empty(), |d| {
            d.child(split_view(&view, &panes.tree, &[], None))
        });
    div()
        .flex_1()
        .min_h(px(0.))
        .min_w(px(0.))
        .flex()
        .flex_col()
        .gap_1()
        .on_mouse_move(move |e: &MouseMoveEvent, _, cx| {
            // The button came up where nobody heard it (outside the window):
            // the drag ends here.
            if e.pressed_button != Some(MouseButton::Left) {
                mv.update(cx, |m, cx| m.terminal_divider_up(cx)).ok();
                return;
            }
            mv.update(cx, |m, cx| m.terminal_divider_move(e.position, cx))
                .ok();
        })
        .on_mouse_up(MouseButton::Left, move |_: &MouseUpEvent, _, cx| {
            up.update(cx, |m, cx| m.terminal_divider_up(cx)).ok();
        })
        .on_mouse_up_out(MouseButton::Left, move |_: &MouseUpEvent, _, cx| {
            out.update(cx, |m, cx| m.terminal_divider_up(cx)).ok();
        })
        .child(
            div()
                .flex()
                .items_center()
                .gap_3()
                .flex_none()
                .child(crate::theme::h2_scale(div()).child("Terminal"))
                .child(
                    tagged("terminal-pane-count".to_string(), count.clone())
                        .role(Role::Label)
                        .text_color(muted)
                        .child(count),
                )
                .child(
                    crate::theme::button(
                        tagged("terminal-new".to_string(), "+ new shell"),
                        false,
                        true,
                        cx,
                    )
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_, window, cx| {
                        new.update(cx, |m, cx| m.terminal_new_pane(scope, window, cx))
                            .ok();
                    })
                    .child("+ new shell"),
                )
                .child(
                    crate::theme::button(
                        tagged("terminal-attach".to_string(), "attach agent"),
                        state.terminal_attach_open(scope),
                        true,
                        cx,
                    )
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_, window, cx| {
                        attach
                            .update(cx, |m, cx| m.terminal_attach_toggle(scope, window, cx))
                            .ok();
                    })
                    .child("attach agent"),
                )
                .children(
                    panes
                        .error
                        .clone()
                        .map(|e| div().text_color(theme.danger).child(e)),
                ),
        )
        .children(super::attach::list(main, state, scope, cx))
        .child(body)
        .into_any_element()
}

/// A split as a flex row or column of its children with a divider between
/// each pair; a nested one takes its slot's ratio as its flex-grow.
fn split_view(v: &View, split: &Split, path: &[usize], ratio: Option<f32>) -> AnyElement {
    let row = split.orientation == Orientation::Row;
    let rects = v.rects.clone();
    let id = split.id.clone();
    let mut el = div()
        .relative()
        .min_w(px(0.))
        .min_h(px(0.))
        .flex()
        .when(row, |d| d.flex_row())
        .when(!row, |d| d.flex_col())
        .child(
            canvas(
                move |bounds, _, _| {
                    rects.borrow_mut().insert(id.clone(), bounds);
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_full(),
        );
    el = match ratio {
        Some(r) => el.flex_grow(r).flex_shrink(1.).flex_basis(px(0.)),
        None => el.flex_1(),
    };
    for (i, c) in split.children.iter().enumerate() {
        let mut at = path.to_vec();
        at.push(i);
        el = el.child(match &c.node {
            panes::Node::Leaf { id } => pane(v, id, c.ratio),
            panes::Node::Split(sub) => split_view(v, sub, &at, Some(c.ratio)),
        });
        if i + 1 < split.children.len() {
            el = el.child(divider(v, split, path, i));
        }
    }
    el.into_any_element()
}

/// `terminal-divider-<path>-<i>`: the path's indexes and the divider's own,
/// joined by `-`.
fn divider_name(path: &[usize], i: usize) -> String {
    path.iter()
        .chain(std::iter::once(&i))
        .map(usize::to_string)
        .collect::<Vec<_>>()
        .join("-")
}

/// The bar between `children[i]` and `children[i + 1]`: dragged it resizes,
/// its button flips the pair's orientation.
fn divider(v: &View, split: &Split, path: &[usize], i: usize) -> AnyElement {
    let theme = v.cx.theme();
    let (border, hot, popover, muted) = (
        theme.border,
        theme.list_active,
        theme.popover,
        theme.muted_foreground,
    );
    let row = split.orientation == Orientation::Row;
    let name = divider_name(path, i);
    let scope = v.scope;
    let (down, flip) = (v.main.clone(), v.main.clone());
    let (down_path, flip_path) = (path.to_vec(), path.to_vec());
    let hint = if row {
        "Split panes stacked"
    } else {
        "Split panes side-by-side"
    };
    tagged(
        format!("terminal-divider-{name}"),
        if row {
            "Resize panes side by side"
        } else {
            "Resize stacked panes"
        },
    )
    .flex_none()
    .flex()
    .items_center()
    .justify_center()
    .bg(border)
    .when(row, |d| d.w(px(DIVIDER_W)).h_full().cursor_col_resize())
    .when(!row, |d| d.h(px(DIVIDER_W)).w_full().cursor_row_resize())
    .on_mouse_down(MouseButton::Left, move |e: &MouseDownEvent, _, cx| {
        cx.stop_propagation();
        let (path, at) = (down_path.clone(), e.position);
        down.update(cx, |m, _| m.terminal_divider_down(scope, path, i, at))
            .ok();
    })
    .child(
        tagged(format!("terminal-divider-toggle-{name}"), hint)
            .flex_none()
            .size(px(DIVIDER_W))
            .flex()
            .items_center()
            .justify_center()
            .rounded(theme.radius)
            .bg(popover)
            .text_color(muted)
            .text_xs()
            .cursor_pointer()
            .hover(move |s| s.bg(hot))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                let path = flip_path.clone();
                flip.update(cx, |m, cx| m.terminal_toggle_divider(scope, &path, i, cx))
                    .ok();
            })
            .child(if row { "\u{2b0d}" } else { "\u{2b0c}" }),
    )
    .into_any_element()
}

/// One pane: a header (grip, `shell`, split right, split down, close) over its
/// shell, and the drop indicator while another pane is dragged over it.
fn pane(v: &View, id: &str, ratio: f32) -> AnyElement {
    let theme = v.cx.theme();
    let (hot, muted) = (theme.list_active, theme.muted_foreground);
    let pal = crate::theme::palette(v.cx);
    let i = v.order.get(id).copied().unwrap_or(0);
    let active = v.active.as_deref() == Some(id);
    // The `--ring` line; the pane the keyboard goes to keeps a visible
    // `--cyan-dim` ring (the web marks none, but there only one pane at a
    // time takes keys without a click either).
    let mut ring =
        gpui::BoxShadow::new(px(0.), px(0.), if active { pal.cyan_dim } else { pal.ring });
    ring.spread_radius = px(if active { 2. } else { 1. });
    let scope = v.scope;
    let kind = pane_title(v.panes.agents.get(id));
    let label = if active {
        format!("{kind} (focused)")
    } else {
        kind.clone()
    };
    let ghost = kind.clone();
    let rects = v.rects.clone();
    let key = id.to_string();
    let zone = v.zone.clone();
    let shown = v
        .zone
        .borrow()
        .clone()
        .filter(|(z, _)| v.dragging && z == id)
        .map(|(_, edge)| edge);

    let button = |name: &str, text: &str, hint: &str| {
        tagged(format!("{name}-{i}"), hint.to_string())
            .flex_none()
            .px_1()
            .h(px(HEADER_H - 4.))
            .flex()
            .items_center()
            .rounded(theme.radius)
            .text_color(muted)
            .cursor_pointer()
            .hover(move |s| s.bg(hot))
            // A press must not reach the screen, which would take the
            // keyboard off the pane in use.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(text.to_string())
    };
    let (title, title_id) = (v.main.clone(), id.to_string());
    let (right, down, close) = (v.main.clone(), v.main.clone(), v.main.clone());
    let (right_id, down_id, close_id) = (id.to_string(), id.to_string(), id.to_string());
    // `.agent-terminal-header`, tinted as `.agent-sidebar-pane > ...` does:
    // mono, `--muted`, `--violet-dim` over a `--violet-edge` rule.
    let header = div()
        .flex()
        .items_center()
        .gap_2()
        .px(px(9.6))
        .h(px(HEADER_H))
        .flex_none()
        .font_family(crate::theme::tokens::FONT_MONO)
        .text_color(muted)
        .bg(pal.violet_dim)
        .border_b_1()
        .border_color(pal.violet_edge)
        .child({
            let drag = DraggedPane { id: id.to_string() };
            tagged(format!("terminal-pane-grip-{i}"), "Drag to move")
                .flex_none()
                .px_1()
                .text_color(muted)
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_drag(drag, move |_, _, _, cx| {
                    cx.new(|_| PaneGhost(SharedString::from(ghost.clone())))
                })
                .child("\u{283f}")
        })
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .truncate()
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    cx.stop_propagation();
                    let id = title_id.clone();
                    title
                        .update(cx, |m, cx| m.terminal_activate(scope, &id, window, cx))
                        .ok();
                })
                .child(kind),
        )
        .child(
            button("terminal-pane-split-right", "|", "Split right").on_click(
                move |_, window, cx| {
                    let id = right_id.clone();
                    right
                        .update(cx, |m, cx| {
                            m.terminal_split_pane(scope, &id, Orientation::Row, window, cx)
                        })
                        .ok();
                },
            ),
        )
        .child(
            button("terminal-pane-split-down", "\u{2014}", "Split down").on_click(
                move |_, window, cx| {
                    let id = down_id.clone();
                    down.update(cx, |m, cx| {
                        m.terminal_split_pane(scope, &id, Orientation::Column, window, cx)
                    })
                    .ok();
                },
            ),
        )
        .child(button("terminal-pane-close", "\u{00d7}", "Close").on_click(
            move |_, window, cx| {
                let id = close_id.clone();
                close
                    .update(cx, |m, cx| m.terminal_close_pane(scope, &id, window, cx))
                    .ok();
            },
        ));

    let (press, press_id) = (v.main.clone(), id.to_string());
    let body = match v.panes.shells.get(id) {
        Some(view) => div()
            .flex_1()
            .min_h(px(0.))
            .min_w(px(0.))
            .flex()
            .flex_col()
            // Only the grid's own area activates a pane: the chrome's buttons
            // (close, split, grip, toggle) act on a pane without taking the
            // keyboard from the one in use.
            .capture_any_mouse_down(move |_, window, cx| {
                let id = press_id.clone();
                press
                    .update(cx, |m, cx| m.terminal_activate(scope, &id, window, cx))
                    .ok();
            })
            .child(view.clone())
            .into_any_element(),
        None => div().flex_1().into_any_element(),
    };
    let drop_main = v.main.clone();
    let (over_id, move_id) = (id.to_string(), id.to_string());
    tagged(format!("terminal-pane-{i}"), label)
        .role(Role::Group)
        .relative()
        .flex_grow(ratio)
        .flex_shrink(1.)
        .flex_basis(px(0.))
        .min_w(px(0.))
        .min_h(px(0.))
        .flex()
        .flex_col()
        // `.agent-sidebar-pane`: a transparent 1px border, `--r-md`, `--surface`
        // and the `--ring` line; the web marks no focused pane.
        .border_1()
        .border_color(gpui::transparent_black())
        .rounded(crate::theme::tokens::RADIUS_MD)
        .overflow_hidden()
        .bg(pal.surface)
        .shadow(vec![ring])
        .on_drag_move::<DraggedPane>(move |e, window, cx| {
            let over = e.bounds.contains(&e.event.position);
            let next = if over && e.drag(cx).id != move_id {
                compute_edge(e.event.position, e.bounds).map(|edge| (move_id.clone(), edge))
            } else {
                None
            };
            let mut z = zone.borrow_mut();
            if over {
                if *z != next {
                    *z = next;
                    window.refresh();
                }
            } else if z.as_ref().is_some_and(|(zid, _)| *zid == move_id) {
                *z = None;
                window.refresh();
            }
        })
        .on_drop(move |d: &DraggedPane, window, cx| {
            let (active, at) = (d.id.clone(), window.mouse_position());
            let over = over_id.clone();
            drop_main
                .update(cx, |m, cx| m.terminal_drop(scope, &active, &over, at, cx))
                .ok();
        })
        .child(
            canvas(
                move |bounds, _, _| {
                    rects.borrow_mut().insert(key.clone(), bounds);
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_full(),
        )
        .child(header)
        .child(body)
        .when_some(shown, |d, edge| {
            let half = relative(0.5);
            let o = tagged("terminal-drop-indicator".to_string(), format!("{edge:?}"))
                .absolute()
                .bg(hot)
                .opacity(0.5);
            d.child(match edge {
                DropEdge::Left => o.left_0().top_0().bottom_0().w(half),
                DropEdge::Right => o.right_0().top_0().bottom_0().w(half),
                DropEdge::Top => o.top_0().left_0().right_0().h(half),
                DropEdge::Bottom => o.bottom_0().left_0().right_0().h(half),
            })
        })
        .into_any_element()
}

fn compute_edge(at: gpui::Point<Pixels>, bounds: Bounds<Pixels>) -> Option<DropEdge> {
    panes::compute_drop_edge(point_of(at), rect_of(bounds))
}
