//! The Projects dock pane's model, preferences, keys and view (naru task 2983),
//! ported from the web's `projectsPanel.ts` and `ProjectsPanel.tsx`
//! (docs/projects-panel.md): the project tree with four task counts per row, a
//! running dot, a "Needs you" pill, the pinned-and-recent section, the name
//! filter, the "Show archived" switch and the keyboard. The model is pure; the
//! view below only draws what it returns.

use crate::nav_order::{self, Node, ancestor_ids, has_children, tree_rows, visible_rows};
use crate::panels::tagged;
use crate::theme::{self, tokens};
use crate::{Main, route};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    Animation, AnimationExt as _, AnyElement, App, AppContext as _, Context, Entity, FocusHandle,
    InteractiveElement, IntoElement, KeyBinding, ParentElement, Role, StatefulInteractiveElement,
    Styled, Subscription, WeakEntity, Window, actions, canvas, div, pulsating_between, px,
};
use gpui_component::input::{Enter, Input, InputEvent, InputState, MoveDown};
use gpui_component::tooltip::Tooltip;
use naru::core::{Project, ProjectCounts};
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::time::Duration;

/// Where the pane's preferences live in `Layout::panels`.
pub const KEY: &str = "projects";

/// Recent projects kept (`recentProjects.ts`'s `MAX_STORED`).
const RECENT_STORED: usize = 12;
/// Recent projects the top section lists.
const RECENT_SHOWN: usize = 3;
/// Under this width the "Needs you" pill is a "!" (the web's 480px query).
const NARROW: f32 = 480.;

/// The fields of a project this module needs.
#[derive(Clone, Debug, PartialEq)]
pub struct Proj {
    pub node: Node,
    pub name: String,
    pub archived: bool,
}

impl From<&Project> for Proj {
    fn from(p: &Project) -> Self {
        Proj {
            node: Node::from(p),
            name: p.name.clone(),
            archived: p.archived,
        }
    }
}

/// What a row shows: the four columns plus what drives the dot and the pill.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub backlog: i64,
    pub todo: i64,
    pub in_progress: i64,
    pub done: i64,
    /// Open questions plus bounced tasks.
    pub needs: i64,
}

impl Counts {
    fn add(self, b: Counts) -> Counts {
        Counts {
            backlog: self.backlog + b.backlog,
            todo: self.todo + b.todo,
            in_progress: self.in_progress + b.in_progress,
            done: self.done + b.done,
            needs: self.needs + b.needs,
        }
    }
}

/// The server's rows keyed by project.
pub fn counts_by_id(rows: &[ProjectCounts]) -> HashMap<i64, Counts> {
    rows.iter()
        .map(|r| {
            (
                r.project_id,
                Counts {
                    backlog: r.backlog,
                    todo: r.todo,
                    in_progress: r.in_progress,
                    done: r.done,
                    needs: r.questions + r.bounced,
                },
            )
        })
        .collect()
}

/// One row of the pane.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub id: i64,
    pub name: String,
    pub depth: usize,
    /// Has a child among the projects shown, so it gets a caret.
    pub parent: bool,
    /// A collapsed parent: `counts` include its children.
    pub rolled_up: bool,
    pub counts: Counts,
    pub running: bool,
    pub needs_you: bool,
    pub archived: bool,
    pub pinned: bool,
}

/// The counts a row shows. Open (or a leaf), only the project's own tasks: its
/// children are on screen with theirs. Collapsed, its own plus every
/// descendant in `shown`, so collapsing never hides work.
pub fn row_counts(
    shown: &[Node],
    counts: &HashMap<i64, Counts>,
    id: i64,
    collapsed: bool,
) -> Counts {
    let own = counts.get(&id).copied().unwrap_or_default();
    if !collapsed {
        return own;
    }
    nav_order::descendants_of(shown, id)
        .into_iter()
        .fold(own, |sum, d| {
            sum.add(counts.get(&d).copied().unwrap_or_default())
        })
}

/// Ids archived themselves or under an archived ancestor.
pub fn effectively_archived(projects: &[Proj]) -> HashSet<i64> {
    let nodes: Vec<Node> = projects.iter().map(|p| p.node).collect();
    let flagged: HashSet<i64> = projects
        .iter()
        .filter(|p| p.archived)
        .map(|p| p.node.id)
        .collect();
    projects
        .iter()
        .filter(|p| {
            flagged.contains(&p.node.id)
                || ancestor_ids(&nodes, p.node.id)
                    .iter()
                    .any(|a| flagged.contains(a))
        })
        .map(|p| p.node.id)
        .collect()
}

/// What the pane is asked to show.
pub struct Options<'a> {
    /// Parents the person collapsed.
    pub collapsed: &'a BTreeSet<i64>,
    pub show_archived: bool,
    pub filter: &'a str,
    pub pinned: &'a [i64],
    /// Recently opened, newest first.
    pub recent: &'a [i64],
}

pub struct Model {
    /// Pinned then recent; empty while filtering.
    pub top: Vec<Row>,
    pub tree: Vec<Row>,
    /// Archived projects (or under an archived parent), shown or not.
    pub archived_count: usize,
}

/// The whole pane. Archived projects (and anything under one) are left out
/// unless `show_archived`. A filter keeps every project whose name contains it
/// (case-insensitive) plus their ancestors for context, all expanded, and
/// hides the pinned-and-recent section so a match is listed once.
pub fn panel_model(projects: &[Proj], counts: &HashMap<i64, Counts>, o: &Options) -> Model {
    let archived = effectively_archived(projects);
    let shown: Vec<&Proj> = projects
        .iter()
        .filter(|p| o.show_archived || !archived.contains(&p.node.id))
        .collect();
    let nodes: Vec<Node> = shown.iter().map(|p| p.node).collect();
    let by_id: HashMap<i64, &Proj> = shown.iter().map(|p| (p.node.id, *p)).collect();
    let pinned: HashSet<i64> = o.pinned.iter().copied().collect();
    let row = |nodes: &[Node], id: i64, depth: usize, collapsed: bool| {
        let parent = has_children(nodes, id);
        let rolled_up = parent && collapsed;
        let c = row_counts(nodes, counts, id, rolled_up);
        Row {
            id,
            name: by_id[&id].name.clone(),
            depth,
            parent,
            rolled_up,
            counts: c,
            running: c.in_progress > 0,
            needs_you: c.needs > 0,
            archived: archived.contains(&id),
            pinned: pinned.contains(&id),
        }
    };
    let q = o.filter.trim().to_lowercase();

    if !q.is_empty() {
        let mut keep = HashSet::new();
        for p in &shown {
            if !p.name.to_lowercase().contains(&q) {
                continue;
            }
            keep.insert(p.node.id);
            keep.extend(ancestor_ids(&nodes, p.node.id));
        }
        let kept: Vec<Node> = nodes
            .iter()
            .filter(|n| keep.contains(&n.id))
            .copied()
            .collect();
        let tree = tree_rows(&kept)
            .into_iter()
            .map(|r| row(&kept, r.id, r.depth, false))
            .collect();
        return Model {
            top: Vec::new(),
            tree,
            archived_count: archived.len(),
        };
    }

    let tree = visible_rows(tree_rows(&nodes), &nodes, o.collapsed)
        .into_iter()
        .map(|r| row(&nodes, r.id, r.depth, o.collapsed.contains(&r.id)))
        .collect();
    let mut top = Vec::new();
    let mut seen = HashSet::new();
    for &id in o.pinned {
        if by_id.contains_key(&id) && seen.insert(id) {
            top.push(row(&nodes, id, 0, o.collapsed.contains(&id)));
        }
    }
    let mut recents = 0;
    for &id in o.recent {
        if recents >= RECENT_SHOWN {
            break;
        }
        if by_id.contains_key(&id) && seen.insert(id) {
            recents += 1;
            top.push(row(&nodes, id, 0, o.collapsed.contains(&id)));
        }
    }
    Model {
        top,
        tree,
        archived_count: archived.len(),
    }
}

/// The tree row the Left key goes to: the nearest shown ancestor, else `None`.
pub fn parent_row_id(tree: &[Row], id: i64) -> Option<i64> {
    let at = tree.iter().position(|r| r.id == id)?;
    let depth = tree[at].depth;
    tree[..at]
        .iter()
        .rev()
        .find(|r| r.depth < depth)
        .map(|r| r.id)
}

/// A row's place for the cursor: `(in the tree, project id)`; a project can be
/// in the top section and the tree at once.
pub type Key = (bool, i64);

/// Every row in keyboard order: the top section, then the tree.
pub fn keys(model: &Model) -> Vec<Key> {
    model
        .top
        .iter()
        .map(|r| (false, r.id))
        .chain(model.tree.iter().map(|r| (true, r.id)))
        .collect()
}

/// The pane's saved preferences: `layout.panels["projects"]`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PanePref {
    /// In pin order.
    pub pinned: Vec<i64>,
    /// Recently opened, newest first.
    pub recent: Vec<i64>,
    pub show_archived: bool,
}

impl PanePref {
    /// The saved value. A stored value is as untrusted as any file: a shape
    /// that is not an object, or a field of the wrong type, reads as the
    /// default.
    pub fn from_value(value: Option<&Value>) -> PanePref {
        let Some(object) = value.and_then(Value::as_object) else {
            return PanePref::default();
        };
        let ids = |key: &str| -> Vec<i64> {
            object
                .get(key)
                .and_then(Value::as_array)
                .map(|ids| {
                    ids.iter()
                        .filter_map(Value::as_i64)
                        .filter(|id| *id > 0)
                        .collect()
                })
                .unwrap_or_default()
        };
        PanePref {
            pinned: ids("pinned"),
            recent: ids("recent"),
            show_archived: object.get("show_archived").and_then(Value::as_bool) == Some(true),
        }
    }

    pub fn to_value(&self) -> Value {
        json!({
            "pinned": self.pinned,
            "recent": self.recent,
            "show_archived": self.show_archived,
        })
    }
}

/// Pins `id` (at the end) or unpins it.
pub fn toggle_pinned(pinned: &[i64], id: i64) -> Vec<i64> {
    if pinned.contains(&id) {
        pinned.iter().copied().filter(|p| *p != id).collect()
    } else {
        pinned.iter().copied().chain([id]).collect()
    }
}

/// `id` as the most recent project, the list capped.
pub fn record_recent(recent: &[i64], id: i64) -> Vec<i64> {
    std::iter::once(id)
        .chain(recent.iter().copied().filter(|r| *r != id))
        .take(RECENT_STORED)
        .collect()
}

/// Whether the "Needs you" pill is the short "!" at this pane width (0, not
/// measured yet, counts as wide).
pub fn needs_short(width: f32) -> bool {
    width > 0. && width < NARROW
}

/// Average glyph width of a name, as a fraction of the font size; the web
/// measures the laid-out text, here the tooltip is decided by this estimate.
const CHAR_EM: f32 = 0.55;
/// A name wraps to this many lines before it is cut.
const NAME_LINES: f32 = 2.;
/// Indent a level, the count columns, the caret and the star, and the pane's
/// own padding and row padding: what a name does not get of the width.
const INDENT: f32 = 14.4;
const COUNT_COL: f32 = 33.6;
const FIXED: f32 = 16. + 4. + 14. + 20. + 4. * COUNT_COL;

/// Whether a name is probably clipped (two lines are not enough) at this pane
/// `width`, `depth` levels in, with `extra` px of dot and pill beside it.
/// Unmeasured (0) width says no. An estimate: a long word that cannot break
/// may clip sooner, a narrow-glyph name later.
pub fn name_clipped(name: &str, font_px: f32, width: f32, depth: usize, extra: f32) -> bool {
    if width <= 0. {
        return false;
    }
    let room = (width - FIXED - INDENT * depth as f32 - extra).max(font_px);
    name.chars().count() as f32 * font_px * CHAR_EM > room * NAME_LINES
}

/// The row's accessible label, as the web's.
pub fn row_label(row: &Row, loaded: bool) -> String {
    if !loaded {
        return row.name.clone();
    }
    let c = row.counts;
    format!(
        "{}: {} backlog, {} queued, {} running, {} done{}{}",
        row.name,
        c.backlog,
        c.todo,
        c.in_progress,
        c.done,
        if row.rolled_up {
            ", including sub-projects"
        } else {
            ""
        },
        if row.needs_you { ", needs you" } else { "" },
    )
}

actions!(
    naru_desktop_projects,
    [
        ProjectsDown,
        ProjectsUp,
        ProjectsLeft,
        ProjectsRight,
        ProjectsOpen,
        ProjectsPin,
        ProjectsFilter,
        ProjectsHome,
        ProjectsEnd
    ]
);

const TREE_CONTEXT: &str = "ProjectsTree";

/// The tree's keys (not the filter's: typed j, k, p and / stay text).
pub fn key_bindings() -> Vec<KeyBinding> {
    let c = Some(TREE_CONTEXT);
    vec![
        KeyBinding::new("down", ProjectsDown, c),
        KeyBinding::new("j", ProjectsDown, c),
        KeyBinding::new("up", ProjectsUp, c),
        KeyBinding::new("k", ProjectsUp, c),
        KeyBinding::new("left", ProjectsLeft, c),
        KeyBinding::new("h", ProjectsLeft, c),
        KeyBinding::new("right", ProjectsRight, c),
        KeyBinding::new("l", ProjectsRight, c),
        KeyBinding::new("enter", ProjectsOpen, c),
        KeyBinding::new("space", ProjectsOpen, c),
        KeyBinding::new("p", ProjectsPin, c),
        KeyBinding::new("/", ProjectsFilter, c),
        KeyBinding::new("home", ProjectsHome, c),
        KeyBinding::new("end", ProjectsEnd, c),
    ]
}

/// The pane's state on `Main`.
pub struct ProjectsPane {
    pub pref: PanePref,
    /// Every project, archived included (`Store::list_projects_all`); `None`
    /// until loaded.
    pub all: Option<Vec<Project>>,
    pub filter: Entity<InputState>,
    pub filter_text: String,
    pub tree_focus: FocusHandle,
    /// The row the keyboard is on; `None` is the first.
    pub cursor: Option<Key>,
    /// The pane's measured width, 0 until the first paint.
    pub width: f32,
    _sub: Subscription,
}

impl ProjectsPane {
    pub fn new(pref: PanePref, window: &mut Window, cx: &mut Context<Main>) -> Self {
        let filter = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Filter")
                .clean_on_escape()
        });
        let sub = cx.subscribe(&filter, |this, input, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.projects_pane.filter_text = input.read(cx).value().to_string();
                cx.notify();
            }
        });
        ProjectsPane {
            pref,
            all: None,
            filter,
            filter_text: String::new(),
            tree_focus: cx.focus_handle().tab_stop(true),
            cursor: None,
            width: 0.,
            _sub: sub,
        }
    }
}

impl Main {
    /// The pane's rows as they are now.
    pub(crate) fn projects_model(&self) -> Model {
        let pane = &self.projects_pane;
        let projects: Vec<Proj> = pane
            .all
            .as_deref()
            .unwrap_or_else(|| self.project_list())
            .iter()
            .map(Proj::from)
            .collect();
        let counts = counts_by_id(self.project_counts.as_deref().unwrap_or_default());
        // The open project is the newest recent one.
        let recent: Vec<i64> = route::project_id(&self.screen())
            .into_iter()
            .chain(pane.pref.recent.iter().copied())
            .collect();
        panel_model(
            &projects,
            &counts,
            &Options {
                collapsed: &self.nav_pref.collapsed,
                show_archived: pane.pref.show_archived,
                filter: &pane.filter_text,
                pinned: &pane.pref.pinned,
                recent: &recent,
            },
        )
    }

    /// The tree row's four counts as shown (rolled up while collapsed).
    pub fn projects_pane_counts(&self, id: i64) -> Option<(i64, i64, i64, i64)> {
        let model = self.projects_model();
        let c = model.tree.iter().find(|r| r.id == id)?.counts;
        Some((c.backlog, c.todo, c.in_progress, c.done))
    }

    /// The project id the keyboard cursor is on.
    pub fn projects_cursor(&self) -> Option<i64> {
        self.projects_pane.cursor.map(|(_, id)| id)
    }

    /// The pane's measured width in px, 0 before its first paint.
    pub fn projects_width(&self) -> f32 {
        self.projects_pane.width
    }

    /// Pinned project ids, in pin order.
    pub fn projects_pinned(&self) -> &[i64] {
        &self.projects_pane.pref.pinned
    }

    fn save_projects_pref(&mut self) {
        self.layout
            .panels
            .insert(KEY.to_string(), self.projects_pane.pref.to_value());
        self.save();
    }

    /// Notes an opened project for the top section.
    pub(crate) fn record_recent_project(&mut self, id: i64) {
        let pref = &mut self.projects_pane.pref;
        let recent = record_recent(&pref.recent, id);
        if recent != pref.recent {
            pref.recent = recent;
            self.save_projects_pref();
        }
    }

    pub(crate) fn projects_toggle_pin(&mut self, id: i64, cx: &mut Context<Self>) {
        let pref = &mut self.projects_pane.pref;
        pref.pinned = toggle_pinned(&pref.pinned, id);
        self.save_projects_pref();
        cx.notify();
    }

    pub(crate) fn projects_toggle_archived(&mut self, cx: &mut Context<Self>) {
        let pref = &mut self.projects_pane.pref;
        pref.show_archived = !pref.show_archived;
        self.save_projects_pref();
        cx.notify();
    }

    /// The cursor's index in `keys`, the first row when it is on none.
    fn projects_at(&self, keys: &[Key]) -> usize {
        self.projects_pane
            .cursor
            .and_then(|c| keys.iter().position(|k| *k == c))
            .unwrap_or(0)
    }

    pub(crate) fn projects_focus_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.projects_pane
            .filter
            .update(cx, |input, cx| input.focus(window, cx));
    }

    /// Moves the cursor `by` rows; Up from the first goes to the filter.
    pub(crate) fn projects_move(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        let keys = keys(&self.projects_model());
        if keys.is_empty() {
            return;
        }
        let at = self.projects_at(&keys);
        if by < 0 && at == 0 {
            return self.projects_focus_filter(window, cx);
        }
        self.projects_pane.cursor = Some(keys[at.saturating_add_signed(by).min(keys.len() - 1)]);
        cx.notify();
    }

    pub(crate) fn projects_jump(&mut self, last: bool, cx: &mut Context<Self>) {
        let keys = keys(&self.projects_model());
        self.projects_pane.cursor = if last { keys.last() } else { keys.first() }.copied();
        cx.notify();
    }

    /// Sets the cursor row open or collapsed (the nav shares the state).
    fn projects_set_open(&mut self, id: i64, open: bool, cx: &mut Context<Self>) {
        if self.nav_pref.collapsed.contains(&id) == open {
            self.toggle_subtree(id, cx);
        }
    }

    /// The row under the cursor and whether the filter is on.
    fn projects_current(&self) -> Option<(Model, Key, Row)> {
        let model = self.projects_model();
        let keys = keys(&model);
        let key = *keys.get(self.projects_at(&keys))?;
        let row = if key.0 { &model.tree } else { &model.top }
            .iter()
            .find(|r| r.id == key.1)?
            .clone();
        Some((model, key, row))
    }

    pub(crate) fn projects_right(&mut self, cx: &mut Context<Self>) {
        let Some((model, key, row)) = self.projects_current() else {
            return;
        };
        if !key.0 || !row.parent {
            return;
        }
        if row.rolled_up {
            self.projects_set_open(row.id, true, cx);
        } else {
            let keys = keys(&model);
            let at = self.projects_at(&keys);
            if let Some(next) = keys.get(at + 1) {
                self.projects_pane.cursor = Some(*next);
                cx.notify();
            }
        }
    }

    pub(crate) fn projects_left(&mut self, cx: &mut Context<Self>) {
        let Some((model, key, row)) = self.projects_current() else {
            return;
        };
        if !key.0 {
            return;
        }
        if row.parent && !row.rolled_up && self.projects_pane.filter_text.trim().is_empty() {
            self.projects_set_open(row.id, false, cx);
        } else if let Some(parent) = parent_row_id(&model.tree, row.id) {
            self.projects_pane.cursor = Some((true, parent));
            cx.notify();
        }
    }

    pub(crate) fn projects_open_cursor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((_, _, row)) = self.projects_current() {
            self.open(route::project_route(row.id), window, cx);
        }
    }

    pub(crate) fn projects_pin_cursor(&mut self, cx: &mut Context<Self>) {
        if let Some((_, _, row)) = self.projects_current() {
            self.projects_toggle_pin(row.id, cx);
        }
    }

    /// The filter's Down: to the first row.
    fn projects_filter_down(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.projects_pane.cursor = None;
        window.focus(&self.projects_pane.tree_focus, cx);
        cx.notify();
    }

    /// The filter's Enter: opens the first row (the tree's, else the top's).
    fn projects_filter_enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let model = self.projects_model();
        if let Some(first) = model.tree.first().or(model.top.first()) {
            self.open(route::project_route(first.id), window, cx);
        }
    }
}

/// What a row needs besides its own fields.
struct Ctx {
    width: f32,
    loaded: bool,
    current: Option<i64>,
    cursor: Option<Key>,
    filtering: bool,
}

/// The pane: filter, legend, the tree (one focus stop), the archived switch.
pub fn view(main: &WeakEntity<Main>, state: &Main, window: &Window, cx: &App) -> AnyElement {
    const CELL: f32 = COUNT_COL;
    let p = theme::palette(cx).clone();
    let pane = &state.projects_pane;
    let model = state.projects_model();
    let filtering = !pane.filter_text.trim().is_empty();
    let c = Ctx {
        width: pane.width,
        loaded: state.project_counts.is_some(),
        current: route::project_id(&state.screen()),
        cursor: pane
            .tree_focus
            .contains_focused(window, cx)
            .then(|| {
                let ks = keys(&model);
                ks.get(state.projects_at(&ks)).copied()
            })
            .flatten(),
        filtering,
    };
    // The web's `.pp-b/.pp-q/.pp-r/.pp-d`: text, cyan, amber, green.
    let columns = [p.text, p.cyan, p.amber, p.green];
    let narrow = needs_short(pane.width);
    let cell = |text: &str, colour: gpui::Hsla| {
        div()
            .w(px(CELL))
            .flex_none()
            .flex()
            .justify_center()
            .text_color(colour)
            .child(text.to_string())
    };
    // Smaller in a narrow pane, so "Back" and "Queue" keep a gap; the right
    // padding is the row's, so the headers sit over their counts.
    let legend = div()
        .flex()
        .items_center()
        .pb(tokens::SPACE_0_25)
        .pr(tokens::SPACE_0_25)
        .text_size(if narrow {
            tokens::TEXT_META
        } else {
            tokens::TEXT_XS
        })
        .child(div().flex_1())
        .child(cell("Back", columns[0]))
        .child(cell("Queue", columns[1]))
        .child(cell("Run", columns[2]))
        .child(cell("Done", columns[3]));

    let section = |id: &'static str, label: &'static str| {
        div()
            .debug_selector(|| id.to_string())
            .pt(tokens::SPACE_0_25)
            .px(tokens::SPACE_0_25)
            .text_size(tokens::TEXT_META)
            .text_color(p.muted)
            .child(label)
    };
    let rows = |rows: &[Row], in_tree: bool| -> Vec<AnyElement> {
        rows.iter()
            .map(|r| row_el(main, r, in_tree, &c, &p))
            .collect()
    };

    let filter_box = {
        let (down, open) = (main.clone(), main.clone());
        tagged("projects-filter".to_string(), "Filter projects")
            .pb(tokens::SPACE_0_25)
            .capture_action(move |_: &MoveDown, window, cx| {
                down.update(cx, |m, cx| m.projects_filter_down(window, cx))
                    .ok();
                cx.stop_propagation();
            })
            .capture_action(move |_: &Enter, window, cx| {
                open.update(cx, |m, cx| m.projects_filter_enter(window, cx))
                    .ok();
                cx.stop_propagation();
            })
            .child(Input::new(&pane.filter))
    };

    let tree = {
        // One listener per key action, each updating `Main`.
        macro_rules! act {
            ($action:ty, |$m:ident, $w:ident, $cx:ident| $body:expr) => {{
                let main = main.clone();
                move |_: &$action, $w: &mut Window, cx: &mut App| {
                    main.update(cx, |$m, $cx| $body).ok();
                }
            }};
        }
        div()
            .id("projects-tree")
            .key_context(TREE_CONTEXT)
            .track_focus(&pane.tree_focus)
            .on_action(act!(ProjectsDown, |m, w, cx| m.projects_move(1, w, cx)))
            .on_action(act!(ProjectsUp, |m, w, cx| m.projects_move(-1, w, cx)))
            .on_action(act!(ProjectsLeft, |m, _w, cx| m.projects_left(cx)))
            .on_action(act!(ProjectsRight, |m, _w, cx| m.projects_right(cx)))
            .on_action(act!(ProjectsOpen, |m, w, cx| m.projects_open_cursor(w, cx)))
            .on_action(act!(ProjectsPin, |m, _w, cx| m.projects_pin_cursor(cx)))
            .on_action(act!(ProjectsFilter, |m, w, cx| m.projects_focus_filter(w, cx)))
            .on_action(act!(ProjectsHome, |m, _w, cx| m.projects_jump(false, cx)))
            .on_action(act!(ProjectsEnd, |m, _w, cx| m.projects_jump(true, cx)))
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .when(!model.top.is_empty(), |d| {
                d.child(section("projects-section-pinned", "Pinned and recent"))
                    .children(rows(&model.top, false))
                    .child(section("projects-section-all", "All projects"))
            })
            .when(model.tree.is_empty(), |d| {
                d.child(div().text_color(p.muted).child(if filtering {
                    "No match"
                } else {
                    "No projects"
                }))
            })
            .children(rows(&model.tree, true))
    };

    let on = pane.pref.show_archived;
    let toggle = main.clone();
    let foot = tagged(
        "projects-archived-switch".to_string(),
        format!("Show archived: {}", if on { "on" } else { "off" }),
    )
    .role(Role::Switch)
    .flex()
    .items_center()
    .gap_2()
    .pt(tokens::SPACE_0_25)
    .text_size(tokens::TEXT_XS)
    .text_color(p.muted)
    .on_click(move |_, _, cx| {
        toggle
            .update(cx, |m, cx| m.projects_toggle_archived(cx))
            .ok();
    })
    .child(
        div()
            .w(px(14.))
            .h(px(14.))
            .rounded(px(3.))
            .border_1()
            .border_color(p.border)
            .when(on, |d| d.bg(p.cyan)),
    )
    .child("Show archived")
    .when(!on && model.archived_count > 0, |d| {
        d.child(
            div()
                .debug_selector(|| "projects-archived-hidden".to_string())
                .child(format!("{} hidden", model.archived_count)),
        )
    });

    // The pane's width, for the pill and the tooltip: measured when painted
    // and handed to `Main` after the frame.
    let (measure, seen) = (main.clone(), pane.width);
    let measured = canvas(
        move |bounds, window, cx| {
            let width = f32::from(bounds.size.width);
            if (width - seen).abs() > 0.5 {
                let measure = measure.clone();
                window.defer(cx, move |_, cx| {
                    measure
                        .update(cx, |m, cx| {
                            m.projects_pane.width = width;
                            cx.notify();
                        })
                        .ok();
                });
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .size_full();

    div()
        .relative()
        .size_full()
        .flex()
        .flex_col()
        .child(measured)
        .child(filter_box)
        .child(legend)
        .child(tree)
        .child(foot)
        .into_any_element()
}

/// One project row: caret, running dot, name, pill, star, four counts.
fn row_el(
    main: &WeakEntity<Main>,
    row: &Row,
    in_tree: bool,
    c: &Ctx,
    p: &theme::Palette,
) -> AnyElement {
    let id = row.id;
    let prefix = if in_tree { "projects" } else { "projects-top" };
    let (surface, cyan) = (p.surface, p.cyan);
    let on = c.current == Some(id);
    let cursor_here = c.cursor == Some((in_tree, id));
    let short = needs_short(c.width);
    let caret = in_tree && !c.filtering && row.parent;
    let counts = row.counts;
    let n = |v: i64, colour: gpui::Hsla| {
        div()
            .w(px(COUNT_COL))
            .flex_none()
            .flex()
            .justify_center()
            .font_family(tokens::FONT_MONO)
            .text_size(px(if short { 14.4 } else { 16. }))
            .text_color(if v == 0 {
                p.muted.opacity(0.55)
            } else {
                colour
            })
            .when(row.rolled_up, |d| d.italic())
            .child(if c.loaded {
                v.to_string()
            } else {
                String::new()
            })
    };
    let extra = if row.running { 12. } else { 0. }
        + if row.needs_you {
            if short { 24. } else { 80. }
        } else {
            0.
        };
    let clipped = name_clipped(
        &row.name,
        13.6,
        c.width,
        if in_tree { row.depth } else { 0 },
        extra,
    );

    let caret_el = if caret {
        let toggle = main.clone();
        let (collapsed, name) = (row.rolled_up, row.name.clone());
        tagged(
            format!("projects-collapse-{id}"),
            format!(
                "{} {}'s subprojects",
                if collapsed { "Expand" } else { "Collapse" },
                name
            ),
        )
        .w(px(14.))
        .flex_none()
        .text_color(p.muted)
        .hover(move |s| s.text_color(cyan))
        .on_click(move |_, _, cx| {
            toggle.update(cx, |m, cx| m.toggle_subtree(id, cx)).ok();
            cx.stop_propagation();
        })
        .child(if collapsed { "▸" } else { "▾" })
        .into_any_element()
    } else {
        div().w(px(14.)).flex_none().into_any_element()
    };

    let dot = row.running.then(|| {
        div()
            .debug_selector(move || format!("{prefix}-running-{id}"))
            .w(px(6.))
            .h(px(6.))
            .flex_none()
            .rounded_full()
            .bg(p.amber)
            .with_animation(
                (
                    if in_tree {
                        "projects-pulse"
                    } else {
                        "projects-top-pulse"
                    },
                    id as usize,
                ),
                Animation::new(Duration::from_millis(1600))
                    .repeat()
                    .with_easing(pulsating_between(0.35, 1.0)),
                |d, delta| d.opacity(delta),
            )
    });

    let needs = row.needs_you.then(|| {
        div()
            .debug_selector(move || format!("{prefix}-needs-{id}"))
            .flex_none()
            .px(tokens::SPACE_0_5)
            .rounded_full()
            .border_1()
            .border_color(p.red)
            .bg(p.red.opacity(0.12))
            .text_size(tokens::TEXT_META)
            .text_color(p.red)
            .child(if short { "!" } else { "Needs you" })
    });

    let pin = main.clone();
    let star = tagged(
        format!("{prefix}-pin-{id}"),
        if row.pinned { "Unpin" } else { "Pin" },
    )
    .w(px(20.))
    .flex_none()
    .flex()
    .justify_center()
    .text_color(if row.pinned { p.violet } else { p.muted })
    .hover(move |s| s.text_color(cyan))
    .on_click(move |_, _, cx| {
        pin.update(cx, |m, cx| m.projects_toggle_pin(id, cx)).ok();
        cx.stop_propagation();
    })
    .child(if row.pinned { "★" } else { "☆" });

    let name = div()
        .flex_1()
        .min_w(px(0.))
        .line_clamp(2)
        .text_ellipsis()
        .when(row.archived, |d| d.italic().text_color(p.muted))
        .child(row.name.clone());

    let open = main.clone();
    let tip = row.name.clone();
    tagged(format!("{prefix}-row-{id}"), row_label(row, c.loaded))
        .w_full()
        .flex()
        .items_center()
        .gap(px(4.))
        .pl(px(4. + INDENT * if in_tree { row.depth as f32 } else { 0. }))
        .pr(tokens::SPACE_0_25)
        .py(tokens::SPACE_0_25)
        .border_l(px(if row.running { 3. } else { 2. }))
        .border_color(if row.running {
            p.amber
        } else if on {
            p.cyan
        } else {
            gpui::Hsla::transparent_black()
        })
        .text_size(tokens::TEXT_SM)
        .text_color(p.text)
        .when(on, |d| d.bg(p.cyan.opacity(0.06)))
        // The web's running row: an amber wash and a bar down its left edge.
        .when(row.running, |d| d.bg(p.amber.opacity(0.1)))
        .when(cursor_here, |d| d.bg(p.surface_hover))
        .hover(move |s| s.bg(surface).text_color(cyan))
        .when(clipped, |d| {
            d.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        })
        .on_click(move |_, window, cx| {
            open.update(cx, |m, cx| {
                m.projects_pane.cursor = Some((in_tree, id));
                window.focus(&m.projects_pane.tree_focus, cx);
                m.open(route::project_route(id), window, cx);
            })
            .ok();
        })
        .child(caret_el)
        .children(dot)
        .child(name)
        .children(needs)
        .child(star)
        .child(n(counts.backlog, p.text))
        .child(n(counts.todo, p.cyan))
        .child(n(counts.in_progress, p.amber))
        .child(n(counts.done, p.green))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(id: i64, name: &str, parent: Option<i64>, archived: bool) -> Proj {
        Proj {
            node: Node {
                id,
                sort_order: id as f64,
                parent_id: parent,
            },
            name: name.into(),
            archived,
        }
    }

    // tools(1) > naru(2), khora(3) > khora-sub(4); games(5, archived) > dig(6); solo(7)
    fn projects() -> Vec<Proj> {
        vec![
            p(1, "Tools", None, false),
            p(2, "naru", Some(1), false),
            p(3, "khora", Some(1), false),
            p(4, "khora-sub", Some(3), false),
            p(5, "Games", None, true),
            p(6, "dig", Some(5), false),
            p(7, "solo", None, false),
        ]
    }

    fn c(backlog: i64, todo: i64, in_progress: i64, done: i64, needs: i64) -> Counts {
        Counts {
            backlog,
            todo,
            in_progress,
            done,
            needs,
        }
    }

    fn counts() -> HashMap<i64, Counts> {
        HashMap::from([
            (1, c(1, 0, 0, 2, 0)),
            (2, c(38, 3, 2, 412, 0)),
            (3, c(3, 1, 0, 44, 0)),
            (4, c(1, 0, 0, 1, 1)),
            (6, c(5, 5, 5, 5, 1)),
            (7, c(2, 0, 0, 9, 0)),
        ])
    }

    struct O {
        collapsed: BTreeSet<i64>,
        show_archived: bool,
        filter: &'static str,
        pinned: Vec<i64>,
        recent: Vec<i64>,
    }

    fn o() -> O {
        O {
            collapsed: BTreeSet::new(),
            show_archived: false,
            filter: "",
            pinned: vec![],
            recent: vec![],
        }
    }

    fn model(o: &O) -> Model {
        panel_model(
            &projects(),
            &counts(),
            &Options {
                collapsed: &o.collapsed,
                show_archived: o.show_archived,
                filter: o.filter,
                pinned: &o.pinned,
                recent: &o.recent,
            },
        )
    }

    fn nodes(ps: &[Proj]) -> Vec<Node> {
        ps.iter().map(|p| p.node).collect()
    }

    fn ids(rows: &[Row]) -> Vec<i64> {
        rows.iter().map(|r| r.id).collect()
    }

    #[test]
    fn counts_map_server_rows_and_add_questions_to_bounces() {
        let rows = [ProjectCounts {
            project_id: 9,
            backlog: 1,
            todo: 2,
            in_progress: 3,
            done: 4,
            questions: 2,
            bounced: 1,
        }];
        assert_eq!(counts_by_id(&rows)[&9], c(1, 2, 3, 4, 3));
    }

    #[test]
    fn row_counts_open_parent_is_own_only() {
        let n = nodes(&projects());
        assert_eq!(row_counts(&n, &counts(), 1, false), c(1, 0, 0, 2, 0));
    }

    #[test]
    fn row_counts_collapsed_parent_adds_every_descendant() {
        let n = nodes(&projects());
        assert_eq!(
            row_counts(&n, &counts(), 1, true),
            c(1 + 38 + 3 + 1, 3 + 1, 2, 2 + 412 + 44 + 1, 1)
        );
    }

    #[test]
    fn row_counts_without_a_row_is_zero() {
        let n = nodes(&projects());
        assert_eq!(row_counts(&n, &counts(), 5, false), Counts::default());
    }

    #[test]
    fn row_counts_only_rolls_up_the_shown_list() {
        let shown: Vec<Proj> = projects().into_iter().filter(|p| p.node.id != 4).collect();
        assert_eq!(
            row_counts(&nodes(&shown), &counts(), 3, true),
            c(3, 1, 0, 44, 0)
        );
    }

    #[test]
    fn tree_indents_children_and_hides_archived_subtrees() {
        let m = model(&o());
        let got: Vec<(&str, usize)> = m.tree.iter().map(|r| (r.name.as_str(), r.depth)).collect();
        assert_eq!(
            got,
            [
                ("Tools", 0),
                ("naru", 1),
                ("khora", 1),
                ("khora-sub", 2),
                ("solo", 0)
            ]
        );
        assert_eq!(m.archived_count, 2);
    }

    #[test]
    fn open_parent_is_own_collapsed_parent_rolls_up_and_hides_its_subtree() {
        let open = &model(&o()).tree[0];
        assert!(open.parent && !open.rolled_up && !open.running);
        assert_eq!(open.counts, c(1, 0, 0, 2, 0));

        let m = model(&O {
            collapsed: BTreeSet::from([1]),
            ..o()
        });
        let names: Vec<&str> = m.tree.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["Tools", "solo"]);
        assert!(m.tree[0].rolled_up && m.tree[0].running && m.tree[0].needs_you);
        assert_eq!(m.tree[0].counts.done, 2 + 412 + 44 + 1);
    }

    #[test]
    fn a_collapsed_leaf_is_not_rolled_up() {
        let m = model(&O {
            collapsed: BTreeSet::from([7]),
            ..o()
        });
        let solo = m.tree.iter().find(|r| r.id == 7).unwrap();
        assert!(!solo.parent && !solo.rolled_up);
    }

    #[test]
    fn running_and_needs_you_follow_the_shown_counts() {
        let m = model(&o());
        let by = |id| m.tree.iter().find(|r| r.id == id).unwrap();
        assert!(by(2).running);
        assert!(!by(3).running && !by(3).needs_you);
        assert!(by(4).needs_you);
    }

    #[test]
    fn show_archived_lists_archived_subtrees_flagged_and_they_roll_up() {
        let m = model(&O {
            show_archived: true,
            collapsed: BTreeSet::from([5]),
            ..o()
        });
        let games = m.tree.iter().find(|r| r.id == 5).unwrap();
        assert!(games.archived && games.rolled_up);
        assert_eq!(games.counts, c(5, 5, 5, 5, 1));
        assert!(!m.tree.iter().any(|r| r.id == 6));
        let open = model(&O {
            show_archived: true,
            ..o()
        });
        let dig = open.tree.iter().find(|r| r.id == 6).unwrap();
        assert!(dig.archived && dig.depth == 1);
    }

    #[test]
    fn filter_keeps_matches_and_ancestors_expanded_and_drops_the_top() {
        let m = model(&O {
            filter: "  SUB ",
            collapsed: BTreeSet::from([1, 3]),
            pinned: vec![7],
            ..o()
        });
        let got: Vec<(&str, usize, bool)> = m
            .tree
            .iter()
            .map(|r| (r.name.as_str(), r.depth, r.rolled_up))
            .collect();
        assert_eq!(
            got,
            [
                ("Tools", 0, false),
                ("khora", 1, false),
                ("khora-sub", 2, false)
            ]
        );
        assert_eq!(m.tree[0].counts, c(1, 0, 0, 2, 0));
        assert!(m.top.is_empty());
    }

    #[test]
    fn filter_does_not_match_archived_projects_while_hidden() {
        assert!(
            model(&O {
                filter: "dig",
                ..o()
            })
            .tree
            .is_empty()
        );
        let m = model(&O {
            filter: "dig",
            show_archived: true,
            ..o()
        });
        assert_eq!(ids(&m.tree), [5, 6]);
    }

    #[test]
    fn top_lists_pins_then_three_recents_not_pinned_no_archived() {
        let m = model(&O {
            pinned: vec![7, 99, 1],
            recent: vec![2, 7, 6, 3, 4, 1],
            ..o()
        });
        let got: Vec<(i64, bool)> = m.top.iter().map(|r| (r.id, r.pinned)).collect();
        assert_eq!(
            got,
            [(7, true), (1, true), (2, false), (3, false), (4, false)]
        );
        assert_eq!(m.top[1].counts, c(1, 0, 0, 2, 0));
        assert!(m.tree.iter().find(|r| r.id == 7).unwrap().pinned);
    }

    #[test]
    fn a_pinned_parent_collapsed_in_the_tree_rolls_up_in_the_top_too() {
        let m = model(&O {
            pinned: vec![1],
            collapsed: BTreeSet::from([1]),
            ..o()
        });
        assert!(m.top[0].rolled_up && m.top[0].running);
        assert_eq!(m.top[0].counts.done, 2 + 412 + 44 + 1);
    }

    #[test]
    fn parent_row_id_is_the_nearest_shallower_row_above() {
        let m = model(&o());
        assert_eq!(parent_row_id(&m.tree, 4), Some(3));
        assert_eq!(parent_row_id(&m.tree, 3), Some(1));
        assert_eq!(parent_row_id(&m.tree, 1), None);
        assert_eq!(parent_row_id(&m.tree, 99), None);
    }

    #[test]
    fn keys_are_the_top_then_the_tree() {
        let m = model(&O {
            pinned: vec![7],
            ..o()
        });
        let k = keys(&m);
        assert_eq!(k[0], (false, 7));
        assert_eq!(k[1], (true, 1));
        assert_eq!(k.len(), 1 + m.tree.len());
    }

    #[test]
    fn pins_toggle_at_the_end_and_unpin() {
        let a = toggle_pinned(&[], 3);
        let b = toggle_pinned(&a, 5);
        assert_eq!(b, [3, 5]);
        assert_eq!(toggle_pinned(&b, 3), [5]);
    }

    #[test]
    fn recents_put_the_newest_first_and_cap_at_twelve() {
        assert_eq!(record_recent(&[1, 2, 3], 2), [2, 1, 3]);
        let many: Vec<i64> = (1..=12).collect();
        let next = record_recent(&many, 99);
        assert_eq!(next.len(), 12);
        assert_eq!(next[0], 99);
        assert!(!next.contains(&12));
    }

    #[test]
    fn pref_round_trips_and_reads_junk_as_default() {
        let pref = PanePref {
            pinned: vec![3, 5],
            recent: vec![5, 3],
            show_archived: true,
        };
        assert_eq!(PanePref::from_value(Some(&pref.to_value())), pref);
        assert_eq!(PanePref::from_value(None), PanePref::default());
        assert_eq!(PanePref::from_value(Some(&json!([1]))), PanePref::default());
        let junk = json!({"pinned": "x", "recent": [1, "a", -2, 4], "show_archived": 1});
        assert_eq!(
            PanePref::from_value(Some(&junk)),
            PanePref {
                pinned: vec![],
                recent: vec![1, 4],
                show_archived: false
            }
        );
    }

    #[test]
    fn needs_pill_is_short_under_480_and_wide_when_unmeasured() {
        assert!(needs_short(420.));
        assert!(!needs_short(480.));
        assert!(!needs_short(0.));
    }

    #[test]
    fn long_names_are_clipped_only_when_two_lines_are_not_enough() {
        assert!(!name_clipped("a very long name indeed", 13.6, 0., 0, 0.));
        assert!(!name_clipped("naru", 13.6, 420., 0, 0.));
        let long = "x".repeat(120);
        assert!(name_clipped(&long, 13.6, 420., 0, 0.));
        // Deeper indent and a pill leave less room.
        let mid = "x".repeat(60);
        assert!(!name_clipped(&mid, 13.6, 420., 0, 0.));
        assert!(name_clipped(&mid, 13.6, 420., 6, 80.));
    }

    #[test]
    fn row_label_matches_the_webs() {
        let m = model(&O {
            collapsed: BTreeSet::from([1]),
            ..o()
        });
        assert_eq!(
            row_label(&m.tree[0], true),
            "Tools: 43 backlog, 4 queued, 2 running, 459 done, including sub-projects, needs you"
        );
        assert_eq!(row_label(&m.tree[0], false), "Tools");
    }
}
