//! Open-file tabs and the one-level split for the Files tab (task 2922): a
//! port of the web's `frontend/src/fileTabs.ts` (mesa task 670) and of
//! `openFiles.ts`' storage rules (mesa task 696), side-effect free so the
//! headless tests reach every transition (`tests/files_tabs.rs`).
//!
//! The model is deliberately small: a `left` pane, an optional `right` pane
//! and which of the two is focused; not a recursive pane tree. Every
//! transition takes the state by reference and returns a new one (`None`
//! where the web returns `null`: nothing changed, nothing to write).
//!
//! Invariants every transition preserves: `right == None` implies
//! `focused == Left`; a pane's `active` is `None` exactly when its `tabs` are
//! empty and is otherwise a member of them; no pane lists a path twice. The
//! same path may be open in *both* panes (what Split produces); dedupe is per
//! pane.
//!
//! The stored form is machine-local, in the layout file's `panels` (the web
//! keeps it in localStorage): one key holding a project-id to state map.
//! Only the state is stored, never drafts, tree expansion or scroll.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// Which of the (at most two) panes. `Right` exists only while split.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PaneSide {
    Left,
    Right,
}

impl PaneSide {
    /// The pane on the opposite side.
    pub fn other(self) -> PaneSide {
        match self {
            PaneSide::Left => PaneSide::Right,
            PaneSide::Right => PaneSide::Left,
        }
    }
}

/// One pane's open files, in strip order, plus the one it is showing.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pane {
    /// Open paths, left to right, unique within this pane.
    pub tabs: Vec<String>,
    /// The rendered file; `None` iff `tabs` is empty.
    pub active: Option<String>,
}

impl Pane {
    fn empty() -> Pane {
        Pane {
            tabs: Vec::new(),
            active: None,
        }
    }

    fn one(path: &str) -> Pane {
        Pane {
            tabs: vec![path.to_string()],
            active: Some(path.to_string()),
        }
    }
}

/// The whole content half's state.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TabsState {
    pub left: Pane,
    /// `None` = not split; the left pane is the whole content area.
    pub right: Option<Pane>,
    pub focused: PaneSide,
    /// The left pane's share of the content width, `MIN_RATIO..=MAX_RATIO`.
    pub ratio: f64,
}

/// The divider's clamp: neither pane may be dragged to nothing.
pub const MIN_RATIO: f64 = 0.15;
pub const MAX_RATIO: f64 = 0.85;
pub const DEFAULT_RATIO: f64 = 0.5;

pub fn empty() -> TabsState {
    TabsState {
        left: Pane::empty(),
        right: None,
        focused: PaneSide::Left,
        ratio: DEFAULT_RATIO,
    }
}

/// The pane on `side`, or `None` when asked for `Right` while unsplit.
pub fn pane_of(state: &TabsState, side: PaneSide) -> Option<&Pane> {
    match side {
        PaneSide::Left => Some(&state.left),
        PaneSide::Right => state.right.as_ref(),
    }
}

/// Every path open in either pane, deduplicated: the key set any per-path
/// side state (a document, its draft) keeps, so closing the last tab for a
/// path is what drops it.
pub fn open_paths(state: &TabsState) -> Vec<String> {
    let mut out = BTreeSet::new();
    out.extend(state.left.tabs.iter().cloned());
    if let Some(r) = &state.right {
        out.extend(r.tabs.iter().cloned());
    }
    out.into_iter().collect()
}

fn with_pane(state: &TabsState, side: PaneSide, pane: Pane) -> TabsState {
    let mut next = state.clone();
    match side {
        PaneSide::Left => next.left = pane,
        PaneSide::Right => next.right = Some(pane),
    }
    next
}

/// Opens `path` in the focused pane and makes it that pane's active tab.
/// Already open there: activate it, no second tab. Open only in the *other*
/// pane: focus that pane and activate it there rather than minting a
/// duplicate.
pub fn open_file(state: &TabsState, path: &str) -> TabsState {
    let focused = pane_of(state, state.focused).expect("the focused pane exists");
    if focused.tabs.iter().any(|p| p == path) {
        return with_pane(
            state,
            state.focused,
            Pane {
                active: Some(path.to_string()),
                ..focused.clone()
            },
        );
    }
    let other = state.focused.other();
    if let Some(o) = pane_of(state, other)
        && o.tabs.iter().any(|p| p == path)
    {
        let mut next = with_pane(
            state,
            other,
            Pane {
                active: Some(path.to_string()),
                ..o.clone()
            },
        );
        next.focused = other;
        return next;
    }
    let mut tabs = focused.tabs.clone();
    tabs.push(path.to_string());
    with_pane(
        state,
        state.focused,
        Pane {
            tabs,
            active: Some(path.to_string()),
        },
    )
}

/// Opens `path` in the pane *beside* the focused one. Split: into the other
/// pane, which takes focus. Not split: a new right pane holding just `path`
/// when `can_split` (and something is open), otherwise the ordinary
/// [`open_file`].
pub fn open_file_beside(state: &TabsState, path: &str, can_split: bool) -> TabsState {
    if state.right.is_none() {
        if !can_split || state.left.active.is_none() {
            return open_file(state, path);
        }
        let mut next = state.clone();
        next.right = Some(Pane::one(path));
        next.focused = PaneSide::Right;
        return next;
    }
    let mut aimed = state.clone();
    aimed.focused = state.focused.other();
    open_file(&aimed, path)
}

/// Shows an already-open tab and focuses its pane.
pub fn activate_tab(state: &TabsState, side: PaneSide, path: &str) -> TabsState {
    let Some(pane) = pane_of(state, side) else {
        return state.clone();
    };
    if !pane.tabs.iter().any(|p| p == path) {
        return state.clone();
    }
    let mut next = with_pane(
        state,
        side,
        Pane {
            active: Some(path.to_string()),
            ..pane.clone()
        },
    );
    next.focused = side;
    next
}

/// Steps one pane's active tab to its neighbour, wrapping at either end.
/// `None` (no change) with nothing to step to: a missing or empty pane, or a
/// single tab.
pub fn cycle_tab(state: &TabsState, side: PaneSide, forward: bool) -> Option<TabsState> {
    let pane = pane_of(state, side)?;
    let active = pane.active.as_ref()?;
    if pane.tabs.len() < 2 {
        return None;
    }
    let i = pane.tabs.iter().position(|p| p == active)?;
    let n = pane.tabs.len();
    let next = &pane.tabs[(i + if forward { 1 } else { n - 1 }) % n];
    Some(activate_tab(state, side, next))
}

/// Clicking anywhere in a pane focuses it. A pane that isn't there can't be.
pub fn focus_pane(state: &TabsState, side: PaneSide) -> TabsState {
    if (side == PaneSide::Right && state.right.is_none()) || state.focused == side {
        return state.clone();
    }
    let mut next = state.clone();
    next.focused = side;
    next
}

/// The pane a closed tab leaves behind: its right-hand neighbour becomes
/// active, else its left-hand one, else nothing.
fn pane_without(pane: &Pane, path: &str) -> Pane {
    let Some(i) = pane.tabs.iter().position(|p| p == path) else {
        return pane.clone();
    };
    let tabs: Vec<String> = pane.tabs.iter().filter(|p| *p != path).cloned().collect();
    if pane.active.as_deref() != Some(path) {
        return Pane {
            tabs,
            active: pane.active.clone(),
        };
    }
    let next = tabs
        .get(i)
        .or_else(|| i.checked_sub(1).and_then(|j| tabs.get(j)))
        .cloned();
    Pane { tabs, active: next }
}

/// Closes one tab. Emptying a pane while split **collapses** the split and
/// the survivor takes the full width; emptying the only pane leaves its
/// empty state.
pub fn close_tab(state: &TabsState, side: PaneSide, path: &str) -> TabsState {
    let Some(pane) = pane_of(state, side) else {
        return state.clone();
    };
    if !pane.tabs.iter().any(|p| p == path) {
        return state.clone();
    }
    let next = pane_without(pane, path);
    if !next.tabs.is_empty() || state.right.is_none() {
        let empty = next.tabs.is_empty();
        let mut moved = with_pane(state, side, next);
        // Focus follows the click that closed the tab, except onto an empty
        // pane that is about to be the only one anyway.
        moved.focused = if empty && side == PaneSide::Right {
            PaneSide::Left
        } else {
            side
        };
        return moved;
    }
    // Split, and this pane is now empty: the other one becomes the whole area.
    let survivor = match side {
        PaneSide::Left => state.right.clone().expect("split"),
        PaneSide::Right => state.left.clone(),
    };
    TabsState {
        left: survivor,
        right: None,
        focused: PaneSide::Left,
        ratio: state.ratio,
    }
}

/// Whether `path` is `target` or lives under it; the `/` matters (`src2` is
/// not under `src`).
fn is_under(path: &str, target: &str) -> bool {
    path == target
        || path
            .strip_prefix(target)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// Re-points every open tab a rename touched: a file keeps its place, focus
/// and activation under the new path, a directory is the same over every
/// path at or under it. A new path already open in the same pane keeps only
/// the leftmost copy.
pub fn rename_subtree(state: &TabsState, from: &str, to: &str) -> TabsState {
    if from == to {
        return state.clone();
    }
    let mv = |path: &str| -> String {
        if is_under(path, from) {
            format!("{to}{}", &path[from.len()..])
        } else {
            path.to_string()
        }
    };
    let mut changed = false;
    let mut rewrite = |pane: &Pane| -> Pane {
        let mut seen = BTreeSet::new();
        let mut tabs = Vec::new();
        for path in &pane.tabs {
            let next = mv(path);
            if next != *path {
                changed = true;
            }
            if !seen.insert(next.clone()) {
                changed = true;
                continue;
            }
            tabs.push(next);
        }
        Pane {
            tabs,
            active: pane.active.as_deref().map(mv),
        }
    };
    let left = rewrite(&state.left);
    let right = state.right.as_ref().map(&mut rewrite);
    if changed {
        TabsState {
            left,
            right,
            ..state.clone()
        }
    } else {
        state.clone()
    }
}

/// Closes the tab at `target` and every tab under it (what a delete leaves
/// behind), as repeated [`close_tab`] so activation, focus and the collapse
/// follow the manual close's rules.
pub fn close_subtree(state: &TabsState, target: &str) -> TabsState {
    let mut next = state.clone();
    loop {
        let found = [PaneSide::Left, PaneSide::Right]
            .into_iter()
            .find_map(|side| {
                let path = pane_of(&next, side)?
                    .tabs
                    .iter()
                    .find(|p| is_under(p, target))?;
                Some((side, path.clone()))
            });
        let Some((side, path)) = found else {
            return next;
        };
        next = close_tab(&next, side, &path);
    }
}

/// Splits into two panes, the new right one showing the focused pane's active
/// file (copied, not moved). `None` when already split or nothing is open.
pub fn split_pane(state: &TabsState) -> Option<TabsState> {
    if state.right.is_some() {
        return None;
    }
    let active = state.left.active.as_ref()?;
    Some(TabsState {
        left: state.left.clone(),
        right: Some(Pane::one(active)),
        focused: PaneSide::Right,
        ratio: DEFAULT_RATIO,
    })
}

/// Folds a split back to one pane: the focused one survives. A no-op without
/// a split.
pub fn collapse_split(state: &TabsState) -> TabsState {
    if state.right.is_none() {
        return state.clone();
    }
    let survivor = pane_of(state, state.focused)
        .expect("the focused pane exists")
        .clone();
    TabsState {
        left: survivor,
        right: None,
        focused: PaneSide::Left,
        ratio: state.ratio,
    }
}

pub fn clamp_ratio(ratio: f64) -> f64 {
    if !ratio.is_finite() {
        return DEFAULT_RATIO;
    }
    ratio.clamp(MIN_RATIO, MAX_RATIO)
}

pub fn set_ratio(state: &TabsState, ratio: f64) -> TabsState {
    if state.right.is_none() {
        return state.clone();
    }
    let next = clamp_ratio(ratio);
    if next == state.ratio {
        return state.clone();
    }
    TabsState {
        ratio: next,
        ..state.clone()
    }
}

/// A tab's horizontal extent.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TabRect {
    pub left: f64,
    pub right: f64,
}

/// Where in a strip a pointer at `x` would insert: the index *before* which
/// the dragged tab lands, `0..=rects.len()`. Midpoint scheme: past a tab's
/// centre means after it.
pub fn drop_index(rects: &[TabRect], x: f64) -> usize {
    let mut i = 0;
    while i < rects.len() && x >= (rects[i].left + rects[i].right) / 2. {
        i += 1;
    }
    i
}

/// Where a tab is being dragged from.
#[derive(Clone, Debug, PartialEq)]
pub struct TabSource {
    pub side: PaneSide,
    pub path: String,
}

/// Moves a tab to `index` in the pane on `to_side`, or `None` when the drop
/// changes nothing: no such tab or pane; a same-strip drop at the tab's own
/// index or the one past it; a cross-pane drop into a pane already showing
/// that path as its active tab. A cross-pane move into a pane that *has* the
/// path but isn't showing it activates it there and closes the source copy.
pub fn move_tab(
    state: &TabsState,
    from: &TabSource,
    to_side: PaneSide,
    index: usize,
) -> Option<TabsState> {
    let source = pane_of(state, from.side)?;
    let dest = pane_of(state, to_side)?;
    if !source.tabs.contains(&from.path) {
        return None;
    }

    if from.side == to_side {
        let at = source.tabs.iter().position(|p| *p == from.path)?;
        if index == at || index == at + 1 {
            return None;
        }
        let mut rest: Vec<String> = source
            .tabs
            .iter()
            .filter(|p| **p != from.path)
            .cloned()
            .collect();
        // `index` was measured against the strip including the dragged tab,
        // so a rightward move loses one slot once it is lifted out.
        let insert_at = if index > at { index - 1 } else { index };
        rest.insert(insert_at.min(rest.len()), from.path.clone());
        let mut next = with_pane(
            state,
            to_side,
            Pane {
                tabs: rest,
                ..source.clone()
            },
        );
        next.focused = to_side;
        return Some(next);
    }

    let has = dest.tabs.contains(&from.path);
    if has && dest.active.as_deref() == Some(from.path.as_str()) {
        return None;
    }
    let moved = if has {
        Pane {
            active: Some(from.path.clone()),
            ..dest.clone()
        }
    } else {
        let mut tabs = dest.tabs.clone();
        tabs.insert(index.min(tabs.len()), from.path.clone());
        Pane {
            tabs,
            active: Some(from.path.clone()),
        }
    };
    // Close the source copy first: emptying that pane collapses the split and
    // renumbers which side the destination is on.
    let closed = close_tab(state, from.side, &from.path);
    if closed.right.is_none() {
        return Some(TabsState {
            left: moved,
            focused: PaneSide::Left,
            ..closed
        });
    }
    let mut next = with_pane(&closed, to_side, moved);
    next.focused = to_side;
    Some(next)
}

/// Enters the split by dropping a tab on the content area's right edge: it
/// moves into a new right pane. `None` when already split or when the tab is
/// its pane's only one (emptying the source would collapse the split).
pub fn split_with_tab(state: &TabsState, from: &TabSource) -> Option<TabsState> {
    if state.right.is_some() || from.side != PaneSide::Left {
        return None;
    }
    if !state.left.tabs.contains(&from.path) || state.left.tabs.len() < 2 {
        return None;
    }
    Some(TabsState {
        left: pane_without(&state.left, &from.path),
        right: Some(Pane::one(&from.path)),
        focused: PaneSide::Right,
        ratio: DEFAULT_RATIO,
    })
}

/// The tab menu's bulk actions, each over one pane. Single "Close" goes
/// through the ordinary close.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BulkClose {
    Others,
    Right,
    Saved,
    All,
}

/// The paths in `side`'s pane that `action`, raised on the tab at `path`,
/// would close, in strip order. Empty means the menu item would do nothing
/// and is shown disabled. `Saved` is every tab without unsaved edits.
pub fn bulk_close_targets(
    state: &TabsState,
    side: PaneSide,
    path: &str,
    action: BulkClose,
    dirty: &BTreeSet<String>,
) -> Vec<String> {
    let Some(pane) = pane_of(state, side) else {
        return Vec::new();
    };
    let Some(i) = pane.tabs.iter().position(|p| p == path) else {
        return Vec::new();
    };
    match action {
        BulkClose::Others => pane.tabs.iter().filter(|p| *p != path).cloned().collect(),
        BulkClose::Right => pane.tabs[i + 1..].to_vec(),
        BulkClose::Saved => pane
            .tabs
            .iter()
            .filter(|p| !dirty.contains(*p))
            .cloned()
            .collect(),
        BulkClose::All => pane.tabs.clone(),
    }
}

/// Closes every listed tab in one pane, as repeated [`close_tab`]. Stops at a
/// collapse: the survivor is renamed `Left`, and a further close on that side
/// would reach into the *other* pane.
pub fn close_tabs(state: &TabsState, side: PaneSide, paths: &[String]) -> TabsState {
    let mut next = state.clone();
    for path in paths {
        let before_split = next.right.is_some();
        next = close_tab(&next, side, path);
        if before_split && next.right.is_none() {
            break;
        }
    }
    next
}

/// The menu's margin from the viewport edge.
pub const MENU_MARGIN: f64 = 4.;

/// Where a menu of `w` by `h` opened at (`x`, `y`) actually goes so it stays
/// inside a `vw` by `vh` viewport: flipped back from the right and bottom
/// edges, never past the top-left margin.
pub fn clamp_menu(x: f64, y: f64, w: f64, h: f64, vw: f64, vh: f64) -> (f64, f64) {
    (
        MENU_MARGIN.max(x.min(vw - w - MENU_MARGIN)),
        MENU_MARGIN.max(y.min(vh - h - MENU_MARGIN)),
    )
}

// Storage (`openFiles.ts`).

/// Where the stored map lives in `Layout::panels`.
pub const OPEN_FILES_KEY: &str = "files-open-files";

/// The id to state map, total: absent and non-object read as empty.
fn read_all(panels: &BTreeMap<String, Value>) -> serde_json::Map<String, Value> {
    match panels.get(OPEN_FILES_KEY) {
        Some(Value::Object(m)) => m.clone(),
        _ => serde_json::Map::new(),
    }
}

/// A pane out of untrusted JSON, repaired rather than rejected: non-strings,
/// empties and duplicates drop out of `tabs`, and an `active` that isn't a
/// member becomes the first tab.
fn sanitize_pane(raw: Option<&Value>) -> Pane {
    let Some(Value::Object(o)) = raw else {
        return Pane::empty();
    };
    let mut tabs: Vec<String> = Vec::new();
    if let Some(Value::Array(list)) = o.get("tabs") {
        for t in list {
            if let Value::String(s) = t
                && !s.is_empty()
                && !tabs.contains(s)
            {
                tabs.push(s.clone());
            }
        }
    }
    let active = match o.get("active") {
        Some(Value::String(a)) if tabs.contains(a) => Some(a.clone()),
        _ => tabs.first().cloned(),
    };
    Pane { tabs, active }
}

/// A state out of untrusted JSON; never violates the invariants.
pub fn sanitize(raw: Option<&Value>) -> TabsState {
    let Some(Value::Object(o)) = raw else {
        return empty();
    };
    let mut left = sanitize_pane(o.get("left"));
    // A pane with no tabs can't be half of a split: a stored one is corrupt.
    let mut right = match o.get("right") {
        None | Some(Value::Null) => None,
        r => Some(sanitize_pane(r)),
    };
    if right.as_ref().is_some_and(|r| r.tabs.is_empty()) {
        right = None;
    }
    if left.tabs.is_empty()
        && let Some(r) = right.take()
    {
        left = r;
    }
    let focused = if right.is_some() && o.get("focused") == Some(&Value::String("right".into())) {
        PaneSide::Right
    } else {
        PaneSide::Left
    };
    let ratio = clamp_ratio(o.get("ratio").and_then(Value::as_f64).unwrap_or(f64::NAN));
    TabsState {
        left,
        right,
        focused,
        ratio,
    }
}

/// This project's remembered open set, or an empty one for anything absent or
/// unusable. `narrow` folds a stored split before returning.
pub fn load_open_files(panels: &BTreeMap<String, Value>, project: i64, narrow: bool) -> TabsState {
    let state = sanitize(read_all(panels).get(&project.to_string()));
    if narrow {
        collapse_split(&state)
    } else {
        state
    }
}

/// Records this project's open set; an empty one **deletes** the entry. True
/// when `panels` changed (nothing to write otherwise).
pub fn save_open_files(
    panels: &mut BTreeMap<String, Value>,
    project: i64,
    state: &TabsState,
) -> bool {
    let mut all = read_all(panels);
    let id = project.to_string();
    if state.left.tabs.is_empty() && state.right.as_ref().is_none_or(|r| r.tabs.is_empty()) {
        if all.remove(&id).is_none() {
            return false;
        }
    } else {
        all.insert(id, serde_json::to_value(state).expect("state serialises"));
    }
    panels.insert(OPEN_FILES_KEY.to_string(), Value::Object(all));
    true
}
