//! The nav's arrangement (task 2943): which drop a drag means, the tree the
//! rows are drawn as, and which subtrees are collapsed. Pure — ported from the
//! web's `navOrder.ts`, `projectTree.ts` (`buildTree`, `visibleRows`,
//! `ancestorIds`) and `navCollapse.ts`, so a drop writes the same
//! `parent_id` / `sort_order` the web's PATCH does.

use serde_json::{Value, json};
use std::collections::{BTreeSet, HashMap, HashSet};

/// The fields of a project this module reads.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Node {
    pub id: i64,
    pub sort_order: f64,
    /// `None` is top level.
    pub parent_id: Option<i64>,
}

impl From<&naru::core::Project> for Node {
    fn from(p: &naru::core::Project) -> Self {
        Node {
            id: p.id,
            sort_order: p.sort_order,
            parent_id: p.parent_id,
        }
    }
}

/// Which band of the hovered row a drop landed in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Zone {
    Before,
    Into,
    After,
}

/// What a drop writes: the two fields, always together.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Intent {
    pub parent_id: Option<i64>,
    pub sort_order: f64,
}

/// The zone an offset within a row means: the top and bottom quarters are the
/// sibling edges, the middle half is "nest into". Out-of-range offsets clamp.
pub fn zone_for_offset(offset_y: f32, height: f32) -> Zone {
    if height.is_nan() || height <= 0. {
        return Zone::Into;
    }
    let ratio = (offset_y / height).clamp(0., 1.);
    if ratio < 0.25 {
        Zone::Before
    } else if ratio > 0.75 {
        Zone::After
    } else {
        Zone::Into
    }
}

/// `p`'s parent as the nav draws it: a parent naming no row in the list is
/// top level.
fn parent_of(present: &HashSet<i64>, p: &Node) -> Option<i64> {
    p.parent_id.filter(|parent| present.contains(parent))
}

/// Ids under `id` at any depth, `id` excluded. Cycle-safe.
pub(crate) fn descendants_of(nodes: &[Node], id: i64) -> HashSet<i64> {
    let present: HashSet<i64> = nodes.iter().map(|p| p.id).collect();
    let mut out = HashSet::new();
    let mut seen = HashSet::from([id]);
    let mut stack = vec![id];
    while let Some(parent) = stack.pop() {
        for p in nodes {
            if parent_of(&present, p) != Some(parent) || !seen.insert(p.id) {
                continue;
            }
            out.insert(p.id);
            stack.push(p.id);
        }
    }
    out
}

/// The midpoint scheme: the value between `prev` and `next`.
fn between(prev: Option<f64>, next: Option<f64>) -> f64 {
    match (prev, next) {
        (None, None) => 1.,
        (None, Some(next)) => next - 1.,
        (Some(prev), None) => prev + 1.,
        (Some(prev), Some(next)) => (prev + next) / 2.,
    }
}

/// What to write onto `active` when it is dropped on `over` in `zone`, or
/// `None` when the drop is a no-op or impossible. `nodes` is in rendered
/// (server) order. An `over` naming no row means the end of the top level.
pub fn drop_intent_for(nodes: &[Node], active: i64, over: i64, zone: Zone) -> Option<Intent> {
    let a = nodes.iter().find(|p| p.id == active)?;
    if active == over {
        return None;
    }
    let present: HashSet<i64> = nodes.iter().map(|p| p.id).collect();
    let active_parent = parent_of(&present, a);

    let Some(o) = nodes.iter().find(|p| p.id == over) else {
        let roots: Vec<&Node> = nodes
            .iter()
            .filter(|p| parent_of(&present, p).is_none())
            .collect();
        if active_parent.is_none() && roots.last().map(|p| p.id) == Some(active) {
            return None;
        }
        let rest: Vec<&Node> = roots.into_iter().filter(|p| p.id != active).collect();
        return Some(Intent {
            parent_id: None,
            sort_order: between(rest.last().map(|p| p.sort_order), None),
        });
    };

    // Never offer a move `Store` can only reject.
    if descendants_of(nodes, active).contains(&over) {
        return None;
    }

    if zone == Zone::Into {
        let children: Vec<&Node> = nodes
            .iter()
            .filter(|p| parent_of(&present, p) == Some(over))
            .collect();
        if active_parent == Some(over) && children.last().map(|p| p.id) == Some(active) {
            return None;
        }
        let max = children
            .iter()
            .filter(|p| p.id != active)
            .map(|p| p.sort_order)
            .reduce(f64::max);
        return Some(Intent {
            parent_id: Some(over),
            sort_order: max.map_or(1., |m| m + 1.),
        });
    }

    let parent = parent_of(&present, o);
    // The siblings as they will look without the dragged row.
    let rest: Vec<&Node> = nodes
        .iter()
        .filter(|p| p.id != active && parent_of(&present, p) == parent)
        .collect();
    let over_index = rest.iter().position(|p| p.id == over)?;
    let insert_at = if zone == Zone::Before {
        over_index
    } else {
        over_index + 1
    };
    let prev = insert_at.checked_sub(1).map(|i| rest[i].sort_order);
    let next = rest.get(insert_at).map(|p| p.sort_order);
    let sort_order = between(prev, next);

    // Dropped back where it started: no write. The same number under a
    // different parent is a real move.
    if parent == active_parent && sort_order == a.sort_order {
        return None;
    }
    Some(Intent {
        parent_id: parent,
        sort_order,
    })
}

/// One drawn row: the project and its indent depth.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TreeRow {
    pub id: i64,
    pub depth: usize,
}

/// Flat, server-ordered projects to rows in render order: a parent
/// immediately followed by its subtree. A parent not in the list is top
/// level; anything a parent cycle leaves out is appended at top level, so
/// every project comes out exactly once.
pub fn tree_rows(nodes: &[Node]) -> Vec<TreeRow> {
    let present: HashSet<i64> = nodes.iter().map(|p| p.id).collect();
    let mut children: HashMap<Option<i64>, Vec<i64>> = HashMap::new();
    for p in nodes {
        children
            .entry(parent_of(&present, p))
            .or_default()
            .push(p.id);
    }
    fn walk(
        parent: Option<i64>,
        depth: usize,
        children: &HashMap<Option<i64>, Vec<i64>>,
        emitted: &mut HashSet<i64>,
        rows: &mut Vec<TreeRow>,
    ) {
        for &id in children.get(&parent).into_iter().flatten() {
            if !emitted.insert(id) {
                continue;
            }
            rows.push(TreeRow { id, depth });
            walk(Some(id), depth + 1, children, emitted, rows);
        }
    }
    let mut rows = Vec::new();
    let mut emitted = HashSet::new();
    walk(None, 0, &children, &mut emitted, &mut rows);
    for p in nodes {
        if emitted.insert(p.id) {
            rows.push(TreeRow { id: p.id, depth: 0 });
        }
    }
    rows
}

/// `rows` minus everything inside a collapsed subtree. Only an ancestor
/// already emitted above a row can hide it, as the web's `visibleRows`.
pub fn visible_rows(rows: Vec<TreeRow>, nodes: &[Node], collapsed: &BTreeSet<i64>) -> Vec<TreeRow> {
    let parents: HashMap<i64, Option<i64>> = nodes.iter().map(|p| (p.id, p.parent_id)).collect();
    let mut above = HashSet::new();
    let mut hidden = HashSet::new();
    rows.into_iter()
        .filter(|row| {
            let parent = parents.get(&row.id).copied().flatten();
            let parent_hides = parent.is_some_and(|parent| {
                above.contains(&parent) && (hidden.contains(&parent) || collapsed.contains(&parent))
            });
            above.insert(row.id);
            if parent_hides {
                hidden.insert(row.id);
            }
            !parent_hides
        })
        .collect()
}

/// Ancestors of `id`, nearest first. Cycle-safe; empty at top level.
pub fn ancestor_ids(nodes: &[Node], id: i64) -> Vec<i64> {
    let parents: HashMap<i64, Option<i64>> = nodes.iter().map(|p| (p.id, p.parent_id)).collect();
    let mut out = Vec::new();
    let mut seen = HashSet::from([id]);
    let mut parent = parents.get(&id).copied().flatten();
    while let Some(p) = parent.filter(|p| seen.insert(*p)) {
        out.push(p);
        parent = parents.get(&p).copied().flatten();
    }
    out
}

/// True when `id` has at least one child (it gets a collapse control).
pub fn has_children(nodes: &[Node], id: i64) -> bool {
    nodes.iter().any(|p| p.parent_id == Some(id))
}

/// `ids` with `id` collapsed or expanded.
pub fn toggle_collapsed(ids: &BTreeSet<i64>, id: i64) -> BTreeSet<i64> {
    let mut next = ids.clone();
    if !next.remove(&id) {
        next.insert(id);
    }
    next
}

/// `ids` with every one of `ancestors` expanded; `None` when none of them was
/// collapsed, so the caller can skip a write.
pub fn expand_ancestors(ids: &BTreeSet<i64>, ancestors: &[i64]) -> Option<BTreeSet<i64>> {
    if !ancestors.iter().any(|a| ids.contains(a)) {
        return None;
    }
    let mut next = ids.clone();
    for a in ancestors {
        next.remove(a);
    }
    Some(next)
}

/// Where the nav's preferences live in `Layout::panels`.
pub const NAV_KEY: &str = "nav";

/// The nav's persisted arrangement: `layout.panels["nav"]`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NavPref {
    pub collapsed: BTreeSet<i64>,
    /// Unlike the web's (hidden unless saved shown), an absent value is
    /// shown: a first launch has no other way to move around.
    pub hidden: bool,
}

impl NavPref {
    /// The saved value. A stored value is as untrusted as any file: a shape
    /// that is not an object, or a field of the wrong type, reads as nothing
    /// collapsed / not hidden.
    pub fn from_value(value: Option<&Value>) -> NavPref {
        let Some(object) = value.and_then(Value::as_object) else {
            return NavPref::default();
        };
        NavPref {
            collapsed: object
                .get("collapsed")
                .and_then(Value::as_array)
                .map(|ids| ids.iter().filter_map(Value::as_i64).collect())
                .unwrap_or_default(),
            hidden: object.get("hidden").and_then(Value::as_bool) == Some(true),
        }
    }

    pub fn to_value(&self) -> Value {
        json!({"collapsed": self.collapsed, "hidden": self.hidden})
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(id: i64, sort_order: f64, parent_id: Option<i64>) -> Node {
        Node {
            id,
            sort_order,
            parent_id,
        }
    }

    // Three top-level projects in rendered order.
    fn list() -> Vec<Node> {
        vec![n(1, 1., None), n(2, 2., None), n(3, 3., None)]
    }

    // 1 { 10 { 100 }, 11 }, 2
    fn nested() -> Vec<Node> {
        vec![
            n(1, 1., None),
            n(10, 2., Some(1)),
            n(100, 3., Some(10)),
            n(11, 4., Some(1)),
            n(2, 5., None),
        ]
    }

    fn intent(parent_id: Option<i64>, sort_order: f64) -> Option<Intent> {
        Some(Intent {
            parent_id,
            sort_order,
        })
    }

    #[test]
    fn zones_are_quarters_and_clamp() {
        assert_eq!(zone_for_offset(2., 40.), Zone::Before);
        assert_eq!(zone_for_offset(38., 40.), Zone::After);
        for y in [12., 20., 28.] {
            assert_eq!(zone_for_offset(y, 40.), Zone::Into);
        }
        assert_eq!(zone_for_offset(-30., 40.), Zone::Before);
        assert_eq!(zone_for_offset(80., 40.), Zone::After);
        assert_eq!(zone_for_offset(0., 0.), Zone::Into);
    }

    #[test]
    fn reordering_among_siblings_uses_the_midpoint() {
        assert_eq!(
            drop_intent_for(&list(), 3, 1, Zone::Before),
            intent(None, 0.)
        );
        assert_eq!(
            drop_intent_for(&list(), 1, 2, Zone::After),
            intent(None, 2.5)
        );
        assert_eq!(
            drop_intent_for(&list(), 1, 3, Zone::After),
            intent(None, 4.)
        );
        let tight = vec![n(1, 1., None), n(2, 1.5, None), n(3, 9., None)];
        assert_eq!(
            drop_intent_for(&tight, 3, 2, Zone::Before),
            intent(None, 1.25)
        );
        assert_eq!(
            drop_intent_for(&nested(), 11, 10, Zone::Before),
            intent(Some(1), 1.)
        );
    }

    #[test]
    fn reparenting() {
        let nest = nested();
        assert_eq!(
            drop_intent_for(&nest, 11, 2, Zone::Into),
            intent(Some(2), 1.)
        );
        assert_eq!(
            drop_intent_for(&nest, 2, 1, Zone::Into),
            intent(Some(1), 5.)
        );
        assert_eq!(drop_intent_for(&nest, 10, 2, Zone::After), intent(None, 6.));
        assert_eq!(
            drop_intent_for(&nest, 10, 1, Zone::Before),
            intent(None, 0.)
        );
        assert_eq!(
            drop_intent_for(&nest, 2, 10, Zone::After),
            intent(Some(1), 3.)
        );
        assert_eq!(
            drop_intent_for(&nest, 100, 11, Zone::Before),
            intent(Some(1), 3.)
        );
        // A parent naming no row is top level.
        let orphan = vec![n(1, 1., None), n(5, 2., Some(99))];
        assert_eq!(
            drop_intent_for(&orphan, 1, 5, Zone::After),
            intent(None, 3.)
        );
    }

    #[test]
    fn drops_that_write_nothing() {
        let nest = nested();
        assert_eq!(drop_intent_for(&list(), 2, 2, Zone::Into), None);
        assert_eq!(drop_intent_for(&list(), 2, 2, Zone::Before), None);
        assert_eq!(drop_intent_for(&nest, 1, 10, Zone::Into), None);
        assert_eq!(drop_intent_for(&nest, 1, 100, Zone::Into), None);
        assert_eq!(drop_intent_for(&nest, 1, 100, Zone::After), None);
        assert_eq!(drop_intent_for(&list(), 1, 2, Zone::Before), None);
        assert_eq!(drop_intent_for(&list(), 2, 1, Zone::After), None);
        assert_eq!(drop_intent_for(&nest, 11, 1, Zone::Into), None);
        assert_eq!(
            drop_intent_for(&nest, 10, 1, Zone::Into),
            intent(Some(1), 5.)
        );
        assert_eq!(drop_intent_for(&list(), 99, 1, Zone::Into), None);
    }

    #[test]
    fn no_row_under_the_pointer_means_the_end_of_the_top_level() {
        let nest = nested();
        assert_eq!(drop_intent_for(&nest, 10, -1, Zone::Into), intent(None, 6.));
        assert_eq!(
            drop_intent_for(&nest, 10, -1, Zone::Before),
            intent(None, 6.)
        );
        let one = vec![n(1, 5., None), n(10, 6., Some(1))];
        assert_eq!(drop_intent_for(&one, 10, -1, Zone::Into), intent(None, 6.));
        assert_eq!(drop_intent_for(&[n(1, 7., None)], 1, -1, Zone::Into), None);
        assert_eq!(drop_intent_for(&list(), 3, -1, Zone::After), None);
    }

    #[test]
    fn a_parent_cycle_does_not_hang() {
        let cyclic = vec![n(1, 1., Some(2)), n(2, 2., Some(1)), n(3, 3., None)];
        assert_eq!(
            drop_intent_for(&cyclic, 3, 1, Zone::Into),
            intent(Some(1), 3.)
        );
        assert_eq!(drop_intent_for(&cyclic, 1, 2, Zone::Into), None);
        // Both cycle rows still come out, once each.
        assert_eq!(tree_rows(&cyclic).len(), 3);
        assert_eq!(ancestor_ids(&cyclic, 1), vec![2]);
    }

    #[test]
    fn the_tree_is_a_parent_then_its_subtree() {
        // Server order puts 2 before 10, the tree draws 10 under 1.
        let flat = vec![n(1, 1., None), n(2, 2., None), n(10, 3., Some(1))];
        let rows = tree_rows(&flat);
        let ids: Vec<(i64, usize)> = rows.iter().map(|r| (r.id, r.depth)).collect();
        assert_eq!(ids, vec![(1, 0), (10, 1), (2, 0)]);
        // A parent that is not in the list is top level.
        let orphan = vec![n(5, 1., Some(99))];
        assert_eq!(tree_rows(&orphan), vec![TreeRow { id: 5, depth: 0 }]);
    }

    #[test]
    fn a_collapsed_subtree_hides_its_descendants_only() {
        let nest = nested();
        let all = tree_rows(&nest);
        let shown = |collapsed: &[i64]| -> Vec<i64> {
            let set: BTreeSet<i64> = collapsed.iter().copied().collect();
            visible_rows(all.clone(), &nest, &set)
                .iter()
                .map(|r| r.id)
                .collect()
        };
        assert_eq!(shown(&[]), vec![1, 10, 100, 11, 2]);
        assert_eq!(shown(&[1]), vec![1, 2]);
        assert_eq!(shown(&[10]), vec![1, 10, 11, 2]);
        // A collapsed id that names no row (or an unrelated one) hides nothing.
        assert_eq!(shown(&[99]), vec![1, 10, 100, 11, 2]);
        assert!(has_children(&nest, 1) && !has_children(&nest, 11));
        assert_eq!(ancestor_ids(&nest, 100), vec![10, 1]);
    }

    #[test]
    fn toggling_and_expanding_ancestors() {
        let none = BTreeSet::new();
        let one = toggle_collapsed(&none, 4);
        assert_eq!(one, BTreeSet::from([4]));
        assert_eq!(toggle_collapsed(&one, 4), none);
        assert_eq!(expand_ancestors(&none, &[1, 2]), None);
        let set = BTreeSet::from([1, 7]);
        assert_eq!(expand_ancestors(&set, &[2, 1]), Some(BTreeSet::from([7])));
    }

    #[test]
    fn a_malformed_pref_reads_as_the_default() {
        let read = |v: Value| NavPref::from_value(Some(&v));
        assert_eq!(NavPref::from_value(None), NavPref::default());
        assert!(!NavPref::default().hidden);
        for bad in [json!(7), json!("x"), json!([1]), json!(null)] {
            assert_eq!(read(bad), NavPref::default());
        }
        let odd = read(json!({"collapsed": "x", "hidden": "yes"}));
        assert_eq!(odd, NavPref::default());
        let mixed = read(json!({"collapsed": [3, "a", 1.5, null, 2], "hidden": true}));
        assert_eq!(mixed.collapsed, BTreeSet::from([2, 3]));
        assert!(mixed.hidden);
        assert_eq!(read(mixed.to_value()), mixed);
    }
}
