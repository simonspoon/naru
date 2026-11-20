//! The Terminal's split tree (task 2937): `frontend/src/lib/paneTree.ts`
//! ported without the agent sidebar's grid helpers, plus what the native
//! screen adds (appending a pane, splitting one with a new pane, a sanitizer
//! for a tree read back from disk). Pure: no GPUI, so the rules are tested
//! without a window and the tree persists as plain JSON.
//!
//! A tree is a root `Split` whose children are leaves (a shell each, by id) or
//! further splits. Every mutation ends in `canonicalize`, so a tree never holds
//! an empty split, a split of one, or a split inside a split of its own
//! orientation.

use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};

/// A pane's floor in pixels during a divider drag.
pub const MIN_PANE_PX: f32 = 80.;
/// The ratio a new or moved pane gets.
pub const DEFAULT_RATIO: f32 = 1.;
/// The centre of a pane (|dx| and |dy| both under this, as a fraction of its
/// size) is the reorder zone; the rest is quartered into the four edges.
const CENTER_ZONE_HALF: f32 = 0.2;

/// Row is side by side, column is stacked.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Orientation {
    Row,
    Column,
}

impl Orientation {
    pub fn flipped(self) -> Orientation {
        match self {
            Orientation::Row => Orientation::Column,
            Orientation::Column => Orientation::Row,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropEdge {
    Left,
    Right,
    Top,
    Bottom,
}

/// A point in window pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

/// A pane's rectangle in window pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Child {
    pub ratio: f32,
    pub node: Node,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Split {
    /// Stable through every rebuild, so the screen keys a split by it.
    pub id: String,
    pub orientation: Orientation,
    pub children: Vec<Child>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Node {
    Leaf { id: String },
    Split(Split),
}

/// A unique id for a leaf or a split: the clock, the process and a counter.
pub fn new_id() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{t:x}-{:x}-{n:x}", std::process::id())
}

fn leaf(id: String) -> Node {
    Node::Leaf { id }
}

fn child(node: Node) -> Child {
    Child {
        ratio: DEFAULT_RATIO,
        node,
    }
}

pub fn empty_root() -> Split {
    Split {
        id: new_id(),
        orientation: Orientation::Column,
        children: Vec::new(),
    }
}

/// Collapses a tree bottom-up until none of three rules applies: drop an empty
/// split child; inline a split of one (its child takes the wrapper's ratio);
/// splice a same-orientation split's children into this level, rescaled to the
/// ratio the child held (flex-grow only competes among true siblings). The
/// third rule makes a divider's toggle and its toggle back a true round trip.
pub fn canonicalize(node: Node) -> Node {
    match node {
        Node::Leaf { .. } => node,
        Node::Split(s) => Node::Split(canonicalize_split(s)),
    }
}

pub fn canonicalize_split(s: Split) -> Split {
    let mut children: Vec<Child> = s
        .children
        .into_iter()
        .map(|c| Child {
            ratio: c.ratio,
            node: canonicalize(c.node),
        })
        .collect();
    loop {
        let mut changed = false;
        let mut next = Vec::with_capacity(children.len());
        for c in children {
            match c.node {
                Node::Split(sub) if sub.children.is_empty() => changed = true,
                Node::Split(mut sub) if sub.children.len() == 1 => {
                    next.push(Child {
                        ratio: c.ratio,
                        node: sub.children.remove(0).node,
                    });
                    changed = true;
                }
                Node::Split(sub) if sub.orientation == s.orientation => {
                    let sum: f32 = sub.children.iter().map(|cc| cc.ratio).sum();
                    let sum = if sum == 0. { 1. } else { sum };
                    for cc in sub.children {
                        next.push(Child {
                            ratio: cc.ratio / sum * c.ratio,
                            node: cc.node,
                        });
                    }
                    changed = true;
                }
                node => next.push(Child {
                    ratio: c.ratio,
                    node,
                }),
            }
        }
        children = next;
        if !changed {
            break;
        }
    }
    Split {
        id: s.id,
        orientation: s.orientation,
        children,
    }
}

/// `[2]` is `root.children[2]`, `[2, 0]` that node's own `children[0]`. The
/// empty path is the root, which is a split, not a node: use `split_at`.
pub fn node_at<'a>(root: &'a Split, path: &[usize]) -> Option<&'a Node> {
    let (&first, rest) = path.split_first()?;
    let mut node = &root.children.get(first)?.node;
    for &i in rest {
        let Node::Split(s) = node else { return None };
        node = &s.children.get(i)?.node;
    }
    Some(node)
}

/// The split at `path` (`[]` is the root).
pub fn split_at<'a>(root: &'a Split, path: &[usize]) -> Option<&'a Split> {
    if path.is_empty() {
        return Some(root);
    }
    match node_at(root, path)? {
        Node::Split(s) => Some(s),
        Node::Leaf { .. } => None,
    }
}

/// Rebuilds the spine from `root` down to the split at `path`, applies `f`
/// there and canonicalizes the whole result: the one choke point every tree
/// mutation goes through. A path that runs through a leaf changes nothing.
pub fn replace_at_path(root: Split, path: &[usize], f: impl FnOnce(Split) -> Split) -> Split {
    fn rebuild(mut node: Split, path: &[usize], f: impl FnOnce(Split) -> Split) -> Split {
        let Some((&i, tail)) = path.split_first() else {
            return f(node);
        };
        let Some(Child {
            ratio,
            node: Node::Split(sub),
        }) = node.children.get(i).cloned()
        else {
            return node;
        };
        node.children[i] = Child {
            ratio,
            node: Node::Split(rebuild(sub, tail, f)),
        };
        node
    }
    canonicalize_split(rebuild(root, path, f))
}

pub fn find_path_to_leaf(root: &Split, id: &str) -> Option<Vec<usize>> {
    for (i, c) in root.children.iter().enumerate() {
        match &c.node {
            Node::Leaf { id: leaf_id } => {
                if leaf_id == id {
                    return Some(vec![i]);
                }
            }
            Node::Split(sub) => {
                if let Some(mut rest) = find_path_to_leaf(sub, id) {
                    rest.insert(0, i);
                    return Some(rest);
                }
            }
        }
    }
    None
}

/// Every leaf id, left to right, top to bottom.
pub fn leaf_ids(root: &Split) -> Vec<String> {
    let mut out = Vec::new();
    for c in &root.children {
        match &c.node {
            Node::Leaf { id } => out.push(id.clone()),
            Node::Split(sub) => out.extend(leaf_ids(sub)),
        }
    }
    out
}

pub fn remove_leaf(root: Split, id: &str) -> Split {
    let Some(path) = find_path_to_leaf(&root, id) else {
        return root;
    };
    let (&i, parent) = path.split_last().expect("a leaf's path is not empty");
    replace_at_path(root, parent, |mut n| {
        n.children.remove(i);
        n
    })
}

/// Flips the divider between `children[i]` and `children[i + 1]` of the split
/// at `path`: that pair is wrapped in a new split of the opposite orientation
/// (the pair's combined ratio) and put back in the same slot. Flipping a
/// two-child split in place is what `canonicalize`'s singleton rule collapses
/// this to.
pub fn toggle_divider(root: Split, path: &[usize], i: usize) -> Split {
    replace_at_path(root, path, |mut n| {
        if i + 1 >= n.children.len() {
            return n;
        }
        let mut pair: Vec<Child> = n.children.drain(i..i + 2).collect();
        let b = pair.pop().expect("two children");
        let a = pair.pop().expect("two children");
        let wrapper = Split {
            id: new_id(),
            orientation: n.orientation.flipped(),
            children: vec![a.clone(), b.clone()],
        };
        n.children.insert(
            i,
            Child {
                ratio: a.ratio + b.ratio,
                node: Node::Split(wrapper),
            },
        );
        n
    })
}

/// Moves the leaf at `from` into the different split at `to_path`, at
/// `to_index`; its own ratio is dropped for `DEFAULT_RATIO`. One top-down
/// rebuild over the original indices and one canonicalize at the end: two
/// sequential mutations would let the first one's canonicalize shift an index
/// the second still holds.
pub fn move_leaf(root: &Split, from: &[usize], to_path: &[usize], to_index: usize) -> Split {
    let Some(moved @ Node::Leaf { .. }) = node_at(root, from) else {
        return root.clone();
    };
    let Some((&from_index, from_parent)) = from.split_last() else {
        return root.clone();
    };

    fn rebuild(
        node: &Split,
        path: &mut Vec<usize>,
        from_parent: &[usize],
        from_index: usize,
        to_path: &[usize],
        to_index: usize,
        moved: &Node,
    ) -> Split {
        let at_from = path.as_slice() == from_parent;
        let at_to = path.as_slice() == to_path;
        let mut children: Vec<Child> = Vec::with_capacity(node.children.len());
        for (i, c) in node.children.iter().enumerate() {
            let on_from = from_parent.len() > path.len() && from_parent[path.len()] == i;
            let on_to = to_path.len() > path.len() && to_path[path.len()] == i;
            match &c.node {
                Node::Split(sub) if on_from || on_to => {
                    path.push(i);
                    let rebuilt =
                        rebuild(sub, path, from_parent, from_index, to_path, to_index, moved);
                    path.pop();
                    children.push(Child {
                        ratio: c.ratio,
                        node: Node::Split(rebuilt),
                    });
                }
                _ => children.push(c.clone()),
            }
        }
        if at_from {
            children.remove(from_index);
        }
        if at_to {
            children.insert(to_index.min(children.len()), child(moved.clone()));
        }
        Split {
            id: node.id.clone(),
            orientation: node.orientation,
            children,
        }
    }

    canonicalize_split(rebuild(
        root,
        &mut Vec::new(),
        from_parent,
        from_index,
        to_path,
        to_index,
        moved,
    ))
}

/// Wraps the leaf at `to_path` and the leaf dragged from `from` in a new
/// split: row for left/right, column for top/bottom, the dragged one first for
/// left/top. The wrapper keeps the target's ratio in its parent. Both paths
/// index the original tree, decided in one pass, because they can share a
/// parent (one sibling dropped on another).
pub fn split_leaf_at(root: &Split, from: &[usize], to_path: &[usize], edge: DropEdge) -> Split {
    let (
        Some(dragged @ Node::Leaf { id: dragged_id }),
        Some(target @ Node::Leaf { id: target_id }),
    ) = (node_at(root, from), node_at(root, to_path))
    else {
        return root.clone();
    };
    if dragged_id == target_id {
        return root.clone();
    }
    let (Some((&from_index, from_parent)), Some((&to_index, to_parent))) =
        (from.split_last(), to_path.split_last())
    else {
        return root.clone();
    };
    let orientation = match edge {
        DropEdge::Left | DropEdge::Right => Orientation::Row,
        DropEdge::Top | DropEdge::Bottom => Orientation::Column,
    };
    let dragged_first = matches!(edge, DropEdge::Left | DropEdge::Top);

    struct Plan<'a> {
        from_parent: &'a [usize],
        from_index: usize,
        to_parent: &'a [usize],
        to_index: usize,
        orientation: Orientation,
        dragged_first: bool,
        dragged: &'a Node,
        target: &'a Node,
    }

    fn rebuild(node: &Split, path: &mut Vec<usize>, plan: &Plan) -> Split {
        let at_from = path.as_slice() == plan.from_parent;
        let at_to = path.as_slice() == plan.to_parent;
        let mut children: Vec<Child> = Vec::with_capacity(node.children.len());
        for (i, c) in node.children.iter().enumerate() {
            let on_from = plan.from_parent.len() > path.len() && plan.from_parent[path.len()] == i;
            let on_to = plan.to_parent.len() > path.len() && plan.to_parent[path.len()] == i;
            let c = match &c.node {
                Node::Split(sub) if on_from || on_to => {
                    path.push(i);
                    let rebuilt = rebuild(sub, path, plan);
                    path.pop();
                    Child {
                        ratio: c.ratio,
                        node: Node::Split(rebuilt),
                    }
                }
                _ => c.clone(),
            };
            if at_from && i == plan.from_index {
                continue;
            }
            if at_to && i == plan.to_index {
                let (a, b) = if plan.dragged_first {
                    (plan.dragged, plan.target)
                } else {
                    (plan.target, plan.dragged)
                };
                children.push(Child {
                    ratio: c.ratio,
                    node: Node::Split(Split {
                        id: new_id(),
                        orientation: plan.orientation,
                        children: vec![child(a.clone()), child(b.clone())],
                    }),
                });
                continue;
            }
            children.push(c);
        }
        Split {
            id: node.id.clone(),
            orientation: node.orientation,
            children,
        }
    }

    let plan = Plan {
        from_parent,
        from_index,
        to_parent,
        to_index,
        orientation,
        dragged_first,
        dragged,
        target,
    };
    canonicalize_split(rebuild(root, &mut Vec::new(), &plan))
}

/// Which edge of `over` the pointer is nearest, or `None` in the centre zone
/// (and for a rectangle with no size). The raw pointer is the input, not the
/// dragged pane's box, whose size has nothing to do with where it is aimed.
pub fn compute_drop_edge(pointer: Point, over: Rect) -> Option<DropEdge> {
    if over.width <= 0. || over.height <= 0. {
        return None;
    }
    let dx = (pointer.x - over.left) / over.width - 0.5;
    let dy = (pointer.y - over.top) / over.height - 0.5;
    if dx.abs().max(dy.abs()) < CENTER_ZONE_HALF {
        return None;
    }
    Some(if dx.abs() > dy.abs() {
        if dx < 0. {
            DropEdge::Left
        } else {
            DropEdge::Right
        }
    } else if dy < 0. {
        DropEdge::Top
    } else {
        DropEdge::Bottom
    })
}

/// A drop of `active` on `over` at `pointer`: an edge splits (`split_leaf_at`),
/// the centre reorders within one split or moves across splits. `None` is a
/// no-op (dropped on itself, or either leaf is not in the tree).
pub fn resolve_drop(
    root: &Split,
    active: &str,
    over: &str,
    pointer: Option<Point>,
    over_rect: Rect,
) -> Option<Split> {
    if active == over {
        return None;
    }
    let from = find_path_to_leaf(root, active)?;
    let to = find_path_to_leaf(root, over)?;
    if let Some(edge) = pointer.and_then(|p| compute_drop_edge(p, over_rect)) {
        return Some(split_leaf_at(root, &from, &to, edge));
    }
    let (&from_i, from_parent) = from.split_last()?;
    let (&to_i, to_parent) = to.split_last()?;
    if from_parent == to_parent {
        return Some(replace_at_path(root.clone(), from_parent, |mut n| {
            let c = n.children.remove(from_i);
            n.children.insert(to_i.min(n.children.len()), c);
            n
        }));
    }
    Some(move_leaf(root, &from, to_parent, to_i))
}

/// `+ new shell`: a new leaf at the end of the root. Returns the tree and the
/// new leaf's id.
pub fn append_leaf(root: Split) -> (Split, String) {
    let id = new_id();
    let new = id.clone();
    let tree = replace_at_path(root, &[], move |mut n| {
        n.children.push(child(leaf(new)));
        n
    });
    (tree, id)
}

/// Split the leaf `target` with a new leaf: the target and the new one (second)
/// side by side for a row, stacked for a column, in the target's slot. The
/// shape `split_leaf_at` makes for a right or bottom edge. `None` when `target`
/// is not in the tree.
pub fn split_with_new_leaf(
    root: Split,
    target: &str,
    orientation: Orientation,
) -> Option<(Split, String)> {
    let path = find_path_to_leaf(&root, target)?;
    let (&i, parent) = path.split_last()?;
    let id = new_id();
    let new = id.clone();
    let tree = replace_at_path(root, parent, move |mut n| {
        let slot = &mut n.children[i];
        let old = std::mem::replace(&mut slot.node, leaf(String::new()));
        slot.node = Node::Split(Split {
            id: new_id(),
            orientation,
            children: vec![child(old), child(leaf(new))],
        });
        n
    });
    Some((tree, id))
}

/// A tree read back from disk, made safe: a ratio that is not a positive
/// finite number becomes `DEFAULT_RATIO`, a leaf whose id is empty or already
/// seen is dropped, and the result is canonical.
pub fn sanitize(root: Split) -> Split {
    fn clean(node: Node, seen: &mut HashSet<String>) -> Option<Node> {
        match node {
            Node::Leaf { id } => (!id.is_empty() && seen.insert(id.clone())).then(|| leaf(id)),
            Node::Split(s) => Some(Node::Split(Split {
                id: s.id,
                orientation: s.orientation,
                children: s
                    .children
                    .into_iter()
                    .filter_map(|c| {
                        let node = clean(c.node, seen)?;
                        let ratio = if c.ratio.is_finite() && c.ratio > 0. {
                            c.ratio
                        } else {
                            DEFAULT_RATIO
                        };
                        Some(Child { ratio, node })
                    })
                    .collect(),
            })),
        }
    }
    let mut seen = HashSet::new();
    let Some(Node::Split(root)) = clean(Node::Split(root), &mut seen) else {
        return empty_root();
    };
    canonicalize_split(root)
}
