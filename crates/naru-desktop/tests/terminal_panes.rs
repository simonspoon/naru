//! Checks of the Terminal's panes (task 2937): the pure split tree
//! (`terminal/panes.rs`, the rules of `frontend/src/lib/paneTree.ts`), then in
//! a headless GPUI window a project's tab splitting, typing into one pane,
//! keeping its shells across navigation, closing, restoring its shape from the
//! layout file, a divider dragged and flipped, and a pane dragged to an edge.

mod common;

use gpui::{
    AppContext as _, Bounds, Entity, Modifiers, MouseButton, Pixels, TestAppContext,
    VisualTestContext, WindowHandle, point, px,
};
use gpui_component::Root;
use naru::core::Store;
use naru_desktop::Main;
use naru_desktop::data::Data;
use naru_desktop::layout::Layout;
use naru_desktop::terminal::panes::{
    Child, DEFAULT_RATIO, DropEdge, Node, Orientation, Point, Rect, Split, append_leaf,
    canonicalize_split, compute_drop_edge, empty_root, leaf_ids, move_leaf, remove_leaf,
    replace_at_path, resolve_drop, sanitize, split_leaf_at, split_with_new_leaf, toggle_divider,
};
use naru_desktop::terminal::{Scope, TerminalView};
use std::path::Path;
use std::sync::Once;
use std::time::{Duration, Instant};

// --- the pure tree ---------------------------------------------------------

fn l(id: &str) -> Node {
    Node::Leaf { id: id.into() }
}

fn c(ratio: f32, node: Node) -> Child {
    Child { ratio, node }
}

fn sp(id: &str, orientation: Orientation, children: Vec<Child>) -> Split {
    Split {
        id: id.into(),
        orientation,
        children,
    }
}

fn s(id: &str, orientation: Orientation, children: Vec<Child>) -> Node {
    Node::Split(sp(id, orientation, children))
}

/// A column root of leaves at the default ratio.
fn col(ids: &[&str]) -> Split {
    sp(
        "root",
        Orientation::Column,
        ids.iter().map(|i| c(1., l(i))).collect(),
    )
}

/// The tree without ids or ratios: `col[a,row[b,c]]`.
fn shape(root: &Split) -> String {
    fn node(n: &Node) -> String {
        match n {
            Node::Leaf { id } => id.clone(),
            Node::Split(sp) => split(sp),
        }
    }
    fn split(sp: &Split) -> String {
        let kind = match sp.orientation {
            Orientation::Row => "row",
            Orientation::Column => "col",
        };
        let inner: Vec<String> = sp.children.iter().map(|c| node(&c.node)).collect();
        format!("{kind}[{}]", inner.join(","))
    }
    split(root)
}

fn ratios(root: &Split) -> Vec<f32> {
    root.children.iter().map(|c| c.ratio).collect()
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-4
}

#[test]
fn canonicalize_drops_empty_inlines_singletons_and_splices_same_orientation() {
    // (a) an empty split child is dropped.
    let t = sp(
        "r",
        Orientation::Column,
        vec![
            c(1., l("a")),
            c(1., s("e", Orientation::Row, vec![])),
            c(1., l("b")),
        ],
    );
    assert_eq!(shape(&canonicalize_split(t)), "col[a,b]");

    // (b) a split of one is its child, in the wrapper's ratio slot.
    let t = sp(
        "r",
        Orientation::Column,
        vec![
            c(1., l("a")),
            c(3., s("w", Orientation::Row, vec![c(9., l("b"))])),
        ],
    );
    let t = canonicalize_split(t);
    assert_eq!(shape(&t), "col[a,b]");
    assert_eq!(ratios(&t), [1., 3.]);

    // (c) a same-orientation child is spliced in, rescaled to its ratio.
    let t = sp(
        "r",
        Orientation::Column,
        vec![
            c(1., l("a")),
            c(
                2.,
                s("w", Orientation::Column, vec![c(1., l("b")), c(3., l("c"))]),
            ),
        ],
    );
    let t = canonicalize_split(t);
    assert_eq!(shape(&t), "col[a,b,c]");
    let r = ratios(&t);
    assert!(
        near(r[0], 1.) && near(r[1], 0.5) && near(r[2], 1.5),
        "{r:?}"
    );

    // The collapse repeats: a singleton whose child is itself spliceable.
    let t = sp(
        "r",
        Orientation::Row,
        vec![c(
            1.,
            s(
                "w",
                Orientation::Column,
                vec![c(
                    1.,
                    s("x", Orientation::Row, vec![c(1., l("a")), c(1., l("b"))]),
                )],
            ),
        )],
    );
    assert_eq!(shape(&canonicalize_split(t)), "row[a,b]");
}

#[test]
fn toggling_a_divider_twice_is_a_round_trip() {
    let t = toggle_divider(col(&["a", "b", "c"]), &[], 0);
    assert_eq!(shape(&t), "col[row[a,b],c]");
    assert_eq!(ratios(&t), [2., 1.]);
    // Flipping the wrapper's own pair puts the leaves back flat.
    let back = toggle_divider(t, &[0], 0);
    assert_eq!(shape(&back), "col[a,b,c]");
    let r = ratios(&back);
    assert!(near(r[0], 1.) && near(r[1], 1.) && near(r[2], 1.), "{r:?}");
    // A two-child split flips in place.
    let flipped = toggle_divider(
        sp(
            "r",
            Orientation::Column,
            vec![c(
                1.,
                s("w", Orientation::Row, vec![c(1., l("a")), c(1., l("b"))]),
            )],
        ),
        &[0],
        0,
    );
    assert_eq!(shape(&flipped), "col[a,b]");
    // A divider that is not there changes nothing.
    assert_eq!(shape(&toggle_divider(col(&["a", "b"]), &[], 5)), "col[a,b]");
}

#[test]
fn removing_a_leaf_collapses_what_it_leaves() {
    let t = sp(
        "r",
        Orientation::Column,
        vec![
            c(1., l("a")),
            c(
                1.,
                s("w", Orientation::Row, vec![c(1., l("b")), c(1., l("c"))]),
            ),
        ],
    );
    let t = remove_leaf(t, "b");
    assert_eq!(shape(&t), "col[a,c]");
    let t = remove_leaf(t, "a");
    assert_eq!(shape(&t), "col[c]");
    assert_eq!(shape(&remove_leaf(t.clone(), "nope")), "col[c]");
    let t = remove_leaf(t, "c");
    assert!(leaf_ids(&t).is_empty());
}

#[test]
fn moving_a_leaf_across_splits_keeps_the_rest_in_place() {
    // col[a, row[b, c], d]: a into the row at index 1.
    let t = sp(
        "r",
        Orientation::Column,
        vec![
            c(1., l("a")),
            c(
                1.,
                s("w", Orientation::Row, vec![c(1., l("b")), c(1., l("c"))]),
            ),
            c(1., l("d")),
        ],
    );
    let moved = move_leaf(&t, &[0], &[1], 1);
    assert_eq!(shape(&moved), "col[row[b,a,c],d]");
    // The moved leaf takes the default ratio, not its old one.
    let mut t2 = t.clone();
    t2.children[0].ratio = 5.;
    let moved = move_leaf(&t2, &[0], &[1], 1);
    let Node::Split(row) = &moved.children[0].node else {
        panic!("a row");
    };
    assert_eq!(ratios(row), [1., DEFAULT_RATIO, 1.]);
    // Out of the row into the root: the row of one is inlined.
    let t3 = sp(
        "r",
        Orientation::Column,
        vec![
            c(
                1.,
                s("w", Orientation::Row, vec![c(1., l("b")), c(1., l("c"))]),
            ),
            c(1., l("d")),
        ],
    );
    assert_eq!(shape(&move_leaf(&t3, &[0, 0], &[], 2)), "col[c,d,b]");
    // Not a leaf: nothing moves.
    assert_eq!(shape(&move_leaf(&t3, &[0], &[], 1)), shape(&t3));
}

#[test]
fn splitting_at_an_edge_wraps_the_target_and_the_dragged_leaf() {
    // col[a, b]: a (index 0) dropped on b (index 1), so from < to.
    let t = col(&["a", "b"]);
    assert_eq!(
        shape(&split_leaf_at(&t, &[0], &[1], DropEdge::Right)),
        "col[row[b,a]]"
    );
    assert_eq!(
        shape(&split_leaf_at(&t, &[0], &[1], DropEdge::Left)),
        "col[row[a,b]]"
    );
    // Top and bottom match the root's own orientation: spliced back flat.
    let top = split_leaf_at(&t, &[0], &[1], DropEdge::Top);
    assert_eq!(shape(&top), "col[a,b]");
    assert_eq!(
        shape(&split_leaf_at(&t, &[0], &[1], DropEdge::Bottom)),
        "col[b,a]"
    );
    // from > to: b dropped on a.
    assert_eq!(
        shape(&split_leaf_at(&t, &[1], &[0], DropEdge::Right)),
        "col[row[a,b]]"
    );
    // Across parents: c out of a row onto d in the root.
    let t = sp(
        "r",
        Orientation::Column,
        vec![
            c(
                1.,
                s("w", Orientation::Row, vec![c(1., l("b")), c(1., l("c"))]),
            ),
            c(1., l("d")),
        ],
    );
    assert_eq!(
        shape(&split_leaf_at(&t, &[0, 1], &[1], DropEdge::Right)),
        "col[b,row[d,c]]"
    );
    // The wrapper keeps the target's ratio in its parent.
    let mut t = col(&["a", "b", "c"]);
    t.children[2].ratio = 4.;
    let w = split_leaf_at(&t, &[0], &[2], DropEdge::Left);
    assert_eq!(shape(&w), "col[b,row[a,c]]");
    assert_eq!(ratios(&w), [1., 4.]);
    // Onto itself, or onto a split: nothing.
    assert_eq!(
        shape(&split_leaf_at(&t, &[0], &[0], DropEdge::Left)),
        shape(&t)
    );
}

#[test]
fn the_drop_zones_are_a_centre_and_four_edges() {
    let r = Rect {
        left: 100.,
        top: 50.,
        width: 200.,
        height: 100.,
    };
    let at = |fx: f32, fy: f32| Point {
        x: r.left + r.width * fx,
        y: r.top + r.height * fy,
    };
    assert_eq!(compute_drop_edge(at(0.5, 0.5), r), None);
    assert_eq!(compute_drop_edge(at(0.35, 0.65), r), None);
    assert_eq!(compute_drop_edge(at(0.05, 0.5), r), Some(DropEdge::Left));
    assert_eq!(compute_drop_edge(at(0.95, 0.5), r), Some(DropEdge::Right));
    assert_eq!(compute_drop_edge(at(0.5, 0.05), r), Some(DropEdge::Top));
    assert_eq!(compute_drop_edge(at(0.5, 0.95), r), Some(DropEdge::Bottom));
    // The axis that deviates more picks the edge.
    assert_eq!(compute_drop_edge(at(0.1, 0.3), r), Some(DropEdge::Left));
    assert_eq!(compute_drop_edge(at(0.4, 0.05), r), Some(DropEdge::Top));
    // The centre zone ends at 40% of the pane.
    assert_eq!(compute_drop_edge(at(0.31, 0.5), r), None);
    assert_eq!(compute_drop_edge(at(0.29, 0.5), r), Some(DropEdge::Left));
    // No size, no zone.
    let flat = Rect { width: 0., ..r };
    assert_eq!(compute_drop_edge(at(0.1, 0.5), flat), None);
}

#[test]
fn a_drop_reorders_moves_or_splits() {
    let rect = Rect {
        left: 0.,
        top: 0.,
        width: 100.,
        height: 100.,
    };
    let middle = Some(Point { x: 50., y: 50. });
    let edge = Some(Point { x: 95., y: 50. });
    // On itself, or an unknown leaf: nothing.
    let t = col(&["a", "b", "c"]);
    assert!(resolve_drop(&t, "a", "a", middle, rect).is_none());
    assert!(resolve_drop(&t, "a", "zz", middle, rect).is_none());
    assert!(resolve_drop(&t, "zz", "a", middle, rect).is_none());
    // The middle of a sibling: a reorder in one split.
    let reordered = resolve_drop(&t, "a", "c", middle, rect).unwrap();
    assert_eq!(shape(&reordered), "col[b,c,a]");
    let reordered = resolve_drop(&t, "c", "a", middle, rect).unwrap();
    assert_eq!(shape(&reordered), "col[c,a,b]");
    // No pointer is the middle too.
    let reordered = resolve_drop(&t, "a", "b", None, rect).unwrap();
    assert_eq!(shape(&reordered), "col[b,a,c]");
    // The middle of a leaf in another split: a move, at that leaf's index.
    let nested = sp(
        "r",
        Orientation::Column,
        vec![
            c(1., l("a")),
            c(
                1.,
                s("w", Orientation::Row, vec![c(1., l("b")), c(1., l("c"))]),
            ),
        ],
    );
    let moved = resolve_drop(&nested, "a", "c", middle, rect).unwrap();
    assert_eq!(shape(&moved), "col[row[b,a,c]]");
    // An edge: a new split.
    let split = resolve_drop(&t, "a", "b", edge, rect).unwrap();
    assert_eq!(shape(&split), "col[row[b,a],c]");
}

#[test]
fn a_pane_splits_with_a_new_one_beside_or_below() {
    let (t, first) = append_leaf(empty_root());
    assert_eq!(leaf_ids(&t), std::slice::from_ref(&first));
    let (t, second) = append_leaf(t);
    assert_eq!(leaf_ids(&t), [first.clone(), second.clone()]);
    assert_ne!(first, second);

    // Right: the new one is second, in a row in the target's slot.
    let (r, new) = split_with_new_leaf(col(&["a", "b"]), "a", Orientation::Row).unwrap();
    assert_eq!(leaf_ids(&r).len(), 3);
    let Node::Split(row) = &r.children[0].node else {
        panic!("a row")
    };
    assert_eq!(row.orientation, Orientation::Row);
    assert_eq!(row.children[0].node, l("a"));
    assert_eq!(row.children[1].node, Node::Leaf { id: new.clone() });
    assert_eq!(r.children[1].node, l("b"));
    // Down in a column root: flat, halves of the target's slot.
    let (d, new) = split_with_new_leaf(col(&["a", "b"]), "a", Orientation::Column).unwrap();
    assert_eq!(leaf_ids(&d), ["a".to_string(), new, "b".to_string()]);
    let rs = ratios(&d);
    assert!(
        near(rs[0], 0.5) && near(rs[1], 0.5) && near(rs[2], 1.),
        "{rs:?}"
    );
    // A leaf that is not there.
    assert!(split_with_new_leaf(col(&["a"]), "zz", Orientation::Row).is_none());
}

#[test]
fn a_tree_round_trips_through_json() {
    let t = sp(
        "r",
        Orientation::Column,
        vec![
            c(1., l("a")),
            c(
                2.5,
                s("w", Orientation::Row, vec![c(1., l("b")), c(1., l("c"))]),
            ),
        ],
    );
    let json = serde_json::to_value(&t).unwrap();
    assert_eq!(json["orientation"], "column");
    assert_eq!(json["children"][0]["node"]["kind"], "leaf");
    assert_eq!(json["children"][1]["node"]["kind"], "split");
    assert_eq!(json["children"][1]["node"]["orientation"], "row");
    let back: Split = serde_json::from_value(json).unwrap();
    assert_eq!(back, t);
    // Not a tree at all: a parse error for the caller to answer, never a panic.
    assert!(serde_json::from_str::<Split>("{\"id\": 3}").is_err());
}

#[test]
fn a_damaged_tree_is_made_safe() {
    let t = sp(
        "r",
        Orientation::Column,
        vec![
            c(f32::NAN, l("a")),
            c(-3., l("b")),
            c(0., l("a")),
            c(f32::INFINITY, l("")),
            c(2., s("e", Orientation::Row, vec![])),
            c(
                3.,
                s(
                    "w",
                    Orientation::Column,
                    vec![c(1., l("c")), c(1., l("c")), c(1., l("d"))],
                ),
            ),
        ],
    );
    let t = sanitize(t);
    // The second `a`, the empty id and the empty split are gone, the nested
    // column is spliced, the duplicate `c` is dropped.
    assert_eq!(shape(&t), "col[a,b,c,d]");
    let r = ratios(&t);
    assert!(r.iter().all(|x| x.is_finite() && *x > 0.), "{r:?}");
    assert_eq!(r[0], DEFAULT_RATIO);
    assert_eq!(r[1], DEFAULT_RATIO);
    // Everything dropped: an empty root, not a panic.
    let nothing = sanitize(sp("r", Orientation::Row, vec![c(1., l(""))]));
    assert!(leaf_ids(&nothing).is_empty());
    // The spine helper leaves a path through a leaf alone.
    let same = replace_at_path(col(&["a"]), &[0, 0], |n| n);
    assert_eq!(shape(&same), "col[a]");
}

// --- the screen -------------------------------------------------------------

/// A predictable shell: the person's `$SHELL` may print anything. Every test
/// calls this first, so the variable is set before any other thread reads it.
fn plain_shell() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        // SAFETY: runs once, before any test body reads the environment.
        unsafe { std::env::set_var("SHELL", "/bin/sh") };
    });
}

fn alive(pid: u32) -> bool {
    std::process::Command::new("kill")
        .args(["-0", &pid.to_string()])
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn has_line(text: &str, line: &str) -> bool {
    text.lines().any(|l| l.trim() == line)
}

struct Shell {
    window: WindowHandle<Root>,
    main: Entity<Main>,
}

fn seed(db: &Path, folder: &Path) {
    let mut store = Store::open(db).unwrap();
    store
        .create_project("Alpha", None, None, Some(folder.to_str().unwrap()), None)
        .unwrap();
}

/// A tmp dir with a seeded db, a project folder and a layout opening on
/// `screen` (with `panels` already saved, when the test restores a shape).
struct Setup {
    /// Held so the folder outlives the test.
    _tmp: tempfile::TempDir,
    db: std::path::PathBuf,
    layout: std::path::PathBuf,
}

fn setup(screen: &str, panels: Option<serde_json::Value>) -> Setup {
    let tmp = tempfile::tempdir().unwrap();
    let (db, folder) = (tmp.path().join("naru.db"), tmp.path().join("proj"));
    std::fs::create_dir_all(&folder).unwrap();
    seed(&db, &folder);
    let layout = tmp.path().join("layout.json");
    let mut file = Layout {
        screen: screen.into(),
        ..Layout::default()
    };
    if let Some(panels) = panels {
        file.panels.insert("terminal-panes".into(), panels);
    }
    file.save(&layout).unwrap();
    Setup {
        _tmp: tmp,
        db,
        layout,
    }
}

fn open(cx: &mut TestAppContext, setup: &Setup) -> Shell {
    plain_shell();
    cx.executor().allow_parking();
    let (window, main) = cx.update(|cx| {
        gpui_component::init(cx);
        common::open_main(cx, Data::open(setup.db.clone()), setup.layout.clone())
            .expect("open the main window")
    });
    Shell { window, main }
}

const SCOPE: Scope = Scope::Project(1);

impl Shell {
    fn visual(&self, cx: &TestAppContext) -> VisualTestContext {
        VisualTestContext::from_window(self.window.into(), cx)
    }

    fn wait(
        &self,
        cx: &mut TestAppContext,
        what: &str,
        done: impl Fn(&Shell, &mut TestAppContext) -> bool,
    ) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            cx.run_until_parked();
            cx.update_window(self.window.into(), |_, window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            })
            .unwrap();
            if done(self, cx) {
                return;
            }
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn find(&self, cx: &mut TestAppContext, id: &str) -> Option<Bounds<Pixels>> {
        self.visual(cx)
            .debug_bounds(Box::leak(id.to_string().into_boxed_str()))
    }

    fn click(&self, cx: &mut TestAppContext, id: &str) {
        let at = self
            .find(cx, id)
            .unwrap_or_else(|| panic!("no element {id}"))
            .center();
        self.visual(cx).simulate_click(at, Modifiers::none());
    }

    fn views(&self, cx: &mut TestAppContext) -> Vec<Entity<TerminalView>> {
        self.main.read_with(cx, |m, _| m.terminal_views(SCOPE))
    }

    fn pids(&self, cx: &mut TestAppContext) -> Vec<u32> {
        self.views(cx)
            .iter()
            .map(|v| v.read_with(cx, |v, _| v.pid().expect("a pid")))
            .collect()
    }

    fn tree(&self, cx: &mut TestAppContext) -> Split {
        self.main
            .read_with(cx, |m, _| m.terminal_tree(SCOPE))
            .expect("a tree")
    }

    fn text(&self, cx: &mut TestAppContext, pane: usize) -> String {
        self.views(cx)[pane].read_with(cx, |v, _| v.text())
    }

    fn focused(&self, cx: &mut TestAppContext, pane: usize) -> bool {
        let view = self.views(cx)[pane].clone();
        cx.update_window(self.window.into(), |_, window, cx| {
            view.read(cx).is_focused(window)
        })
        .unwrap()
    }

    /// Waits for `n` panes, each laid out and with a prompt.
    fn panes_ready(&self, cx: &mut TestAppContext, n: usize) {
        self.wait(cx, &format!("{n} panes"), |s, cx| {
            s.views(cx).len() == n
                && (0..n).all(|i| s.find(cx, &format!("terminal-pane-{i}")).is_some())
        });
        for i in 0..n {
            self.wait(cx, "a prompt", |s, cx| !s.text(cx, i).is_empty());
        }
    }

    /// Types `line` and Return into whichever pane holds the keyboard.
    fn type_line(&self, cx: &mut TestAppContext, line: &str) {
        self.visual(cx).simulate_input(line);
        self.visual(cx).simulate_keystrokes("enter");
    }
}

#[gpui::test]
fn a_project_tab_starts_with_one_pane_and_splits_right_into_a_second_shell(
    cx: &mut TestAppContext,
) {
    let setup = setup("projects/1/terminal", None);
    let shell = open(cx, &setup);
    shell.panes_ready(cx, 1);
    assert!(shell.find(cx, "terminal-screen").is_some());
    assert!(shell.find(cx, "terminal-pane-count").is_some());
    assert!(shell.find(cx, "terminal-new").is_some());
    assert!(shell.find(cx, "terminal-pane-grip-0").is_some());
    assert!(shell.find(cx, "terminal-pane-close-0").is_some());
    assert!(shell.find(cx, "terminal-divider-0").is_none());
    shell.wait(cx, "the first pane's focus", |s, cx| s.focused(cx, 0));

    shell.click(cx, "terminal-pane-split-right-0");
    shell.panes_ready(cx, 2);
    let pids = shell.pids(cx);
    assert_ne!(pids[0], pids[1]);
    assert!(alive(pids[0]) && alive(pids[1]));
    // Side by side: pane 1 starts where pane 0 ends, on the same row.
    let (a, b) = (
        shell.find(cx, "terminal-pane-0").unwrap(),
        shell.find(cx, "terminal-pane-1").unwrap(),
    );
    assert!(b.left() >= a.right(), "{a:?} {b:?}");
    assert!((a.top() - b.top()).abs() < px(1.), "{a:?} {b:?}");
    assert!((a.bottom() - b.bottom()).abs() < px(1.), "{a:?} {b:?}");
    // The root column holds one row: the divider is the row's, at path `0`.
    assert!(shell.find(cx, "terminal-divider-0-0").is_some());
    assert!(shell.find(cx, "terminal-divider-toggle-0-0").is_some());
    // The new pane has the keyboard: typing reaches it and only it.
    shell.wait(cx, "the new pane's focus", |s, cx| {
        s.focused(cx, 1) && !s.focused(cx, 0)
    });
    shell.type_line(cx, "echo only-second");
    shell.wait(cx, "the second pane's output", |s, cx| {
        has_line(&s.text(cx, 1), "only-second")
    });
    assert!(!shell.text(cx, 0).contains("only-second"));
    // A click in the first pane moves the keyboard there.
    let at = shell.find(cx, "terminal-pane-0").unwrap().center();
    shell.visual(cx).simulate_click(at, Modifiers::none());
    shell.wait(cx, "the first pane's focus", |s, cx| {
        s.focused(cx, 0) && !s.focused(cx, 1)
    });
    shell.type_line(cx, "echo only-first");
    shell.wait(cx, "the first pane's output", |s, cx| {
        has_line(&s.text(cx, 0), "only-first")
    });
    assert!(!shell.text(cx, 1).contains("only-first"));
    // The scope's active pane is the one last clicked.
    let active = shell
        .main
        .read_with(cx, |m, _| m.terminal_view(SCOPE))
        .unwrap();
    assert_eq!(active, shell.views(cx)[0]);
}

#[gpui::test]
fn splitting_down_stacks_the_panes(cx: &mut TestAppContext) {
    let setup = setup("projects/1/terminal", None);
    let shell = open(cx, &setup);
    shell.panes_ready(cx, 1);
    shell.click(cx, "terminal-pane-split-down-0");
    shell.panes_ready(cx, 2);
    let (a, b) = (
        shell.find(cx, "terminal-pane-0").unwrap(),
        shell.find(cx, "terminal-pane-1").unwrap(),
    );
    assert!(b.top() >= a.bottom(), "{a:?} {b:?}");
    assert!((a.left() - b.left()).abs() < px(1.), "{a:?} {b:?}");
    // `+ new shell` adds a pane at the end of the root.
    shell.click(cx, "terminal-new");
    shell.panes_ready(cx, 3);
    assert_eq!(leaf_ids(&shell.tree(cx)).len(), 3);
}

#[gpui::test]
fn the_shells_survive_a_trip_to_another_tab(cx: &mut TestAppContext) {
    let setup = setup("projects/1/terminal", None);
    let shell = open(cx, &setup);
    shell.panes_ready(cx, 1);
    shell.click(cx, "terminal-pane-split-right-0");
    shell.panes_ready(cx, 2);
    let pids = shell.pids(cx);
    shell.wait(cx, "the new pane's focus", |s, cx| s.focused(cx, 1));
    shell.type_line(cx, "export NARUPANE=kept-here");
    shell.type_line(cx, "echo SET-$NARUPANE-END");
    shell.wait(cx, "the export", |s, cx| {
        has_line(&s.text(cx, 1), "SET-kept-here-END")
    });

    shell.click(cx, "project-tab-board");
    shell.wait(cx, "the board tab", |s, cx| {
        s.find(cx, "terminal-screen").is_none()
    });
    shell.click(cx, "project-tab-terminal");
    shell.panes_ready(cx, 2);
    assert_eq!(shell.pids(cx), pids);
    // The keyboard is back on the pane that had it.
    shell.wait(cx, "the second pane's focus", |s, cx| s.focused(cx, 1));
    shell.type_line(cx, "echo GOT-$NARUPANE-END");
    shell.wait(cx, "the variable", |s, cx| {
        has_line(&s.text(cx, 1), "GOT-kept-here-END")
    });
    assert!(!shell.text(cx, 0).contains("kept-here"));
}

#[gpui::test]
fn closing_a_pane_ends_its_shell_and_the_last_one_leaves_an_empty_screen(cx: &mut TestAppContext) {
    let setup = setup("projects/1/terminal", None);
    let shell = open(cx, &setup);
    shell.panes_ready(cx, 1);
    shell.click(cx, "terminal-pane-split-right-0");
    shell.panes_ready(cx, 2);
    let pids = shell.pids(cx);
    shell.wait(cx, "the new pane's focus", |s, cx| s.focused(cx, 1));

    // Closing the focused pane hands the keyboard to its neighbour.
    shell.click(cx, "terminal-pane-close-1");
    shell.panes_ready(cx, 1);
    until("the closed shell to die", || !alive(pids[1]));
    assert!(alive(pids[0]));
    assert_eq!(shell.pids(cx), [pids[0]]);
    shell.wait(cx, "the first pane's focus", |s, cx| s.focused(cx, 0));
    assert!(shell.find(cx, "terminal-pane-1").is_none());
    assert!(shell.find(cx, "terminal-divider-0-0").is_none());

    // The last pane: only the header is left.
    shell.click(cx, "terminal-pane-close-0");
    shell.wait(cx, "an empty screen", |s, cx| {
        s.views(cx).is_empty() && s.find(cx, "terminal-grid").is_none()
    });
    until("the last shell to die", || !alive(pids[0]));
    assert!(shell.find(cx, "terminal-screen").is_some());
    assert!(shell.find(cx, "terminal-pane-count").is_some());
    assert!(leaf_ids(&shell.tree(cx)).is_empty());
    // `+ new shell` brings one back.
    shell.click(cx, "terminal-new");
    shell.panes_ready(cx, 1);
    let pid = shell.pids(cx)[0];
    assert!(alive(pid) && !pids.contains(&pid));
}

fn saved_tree(setup: &Setup) -> Split {
    let layout = Layout::load(&setup.layout);
    let value = layout.panels["terminal-panes"]["project:1"].clone();
    serde_json::from_value(value).expect("a saved tree")
}

#[gpui::test]
fn the_trees_shape_is_written_to_the_layout_and_restored_with_fresh_shells(
    cx: &mut TestAppContext,
) {
    let first = setup("projects/1/terminal", None);
    let shell = open(cx, &first);
    shell.panes_ready(cx, 1);
    // The seeded pane is saved the moment the scope opens.
    assert_eq!(leaf_ids(&saved_tree(&first)).len(), 1);
    shell.click(cx, "terminal-pane-split-right-0");
    shell.panes_ready(cx, 2);
    let saved = saved_tree(&first);
    assert_eq!(saved, shell.tree(cx));
    assert_eq!(leaf_ids(&saved).len(), 2);
    assert_eq!(saved.children.len(), 1);
    let Node::Split(row) = &saved.children[0].node else {
        panic!("a row")
    };
    assert_eq!(row.orientation, Orientation::Row);
    // Another scope's tree sits beside it under the same key.
    let key = Layout::load(&first.layout).panels["terminal-panes"].clone();
    assert!(key.get("project:1").is_some());
}

#[gpui::test]
fn a_saved_shape_opens_with_a_fresh_shell_per_pane(cx: &mut TestAppContext) {
    let tree = sp(
        "root",
        Orientation::Row,
        vec![c(1., l("left")), c(3., l("right"))],
    );
    let panels = serde_json::json!({ "project:1": tree });
    let setup = setup("projects/1/terminal", Some(panels));
    let shell = open(cx, &setup);
    shell.panes_ready(cx, 2);
    assert_eq!(
        leaf_ids(&shell.tree(cx)),
        ["left".to_string(), "right".to_string()]
    );
    let pids = shell.pids(cx);
    assert_ne!(pids[0], pids[1]);
    // The ratios came back: the right pane is three times the left.
    let (a, b) = (
        shell.find(cx, "terminal-pane-0").unwrap(),
        shell.find(cx, "terminal-pane-1").unwrap(),
    );
    assert!(b.size.width > a.size.width * 2., "{a:?} {b:?}");
    assert!(b.left() >= a.right());
}

#[gpui::test]
fn a_damaged_saved_shape_opens_one_pane(cx: &mut TestAppContext) {
    let setup = setup(
        "projects/1/terminal",
        Some(serde_json::json!({ "project:1": { "id": 3, "children": "nope" } })),
    );
    let shell = open(cx, &setup);
    shell.panes_ready(cx, 1);
    assert_eq!(leaf_ids(&shell.tree(cx)).len(), 1);
}

#[gpui::test]
fn a_saved_shape_with_no_panes_opens_one(cx: &mut TestAppContext) {
    let hollow = serde_json::json!({ "project:1": sp("r", Orientation::Row, vec![]) });
    let setup = setup("projects/1/terminal", Some(hollow));
    let shell = open(cx, &setup);
    shell.panes_ready(cx, 1);
    assert_eq!(leaf_ids(&shell.tree(cx)).len(), 1);
}

/// A two-pane row, `left` and `right`, ratios 1 and 1.
fn two_panes(cx: &mut TestAppContext) -> (Setup, Shell) {
    let tree = sp(
        "root",
        Orientation::Row,
        vec![c(1., l("left")), c(1., l("right"))],
    );
    let setup = setup(
        "projects/1/terminal",
        Some(serde_json::json!({ "project:1": tree })),
    );
    let shell = open(cx, &setup);
    shell.panes_ready(cx, 2);
    (setup, shell)
}

#[gpui::test]
fn dragging_a_divider_resizes_its_neighbours_and_the_ratios_are_saved(cx: &mut TestAppContext) {
    let (setup, shell) = two_panes(cx);
    let bar = shell.find(cx, "terminal-divider-0").expect("a divider");
    let start = point(bar.center().x, bar.top() + px(3.));
    let before = shell.find(cx, "terminal-pane-0").unwrap().size.width;
    let mut v = shell.visual(cx);
    v.simulate_mouse_down(start, MouseButton::Left, Modifiers::none());
    v.simulate_mouse_move(
        start + point(px(60.), px(0.)),
        Some(MouseButton::Left),
        Modifiers::none(),
    );
    v.simulate_mouse_move(
        start + point(px(120.), px(0.)),
        Some(MouseButton::Left),
        Modifiers::none(),
    );
    v.simulate_mouse_up(
        start + point(px(120.), px(0.)),
        MouseButton::Left,
        Modifiers::none(),
    );
    shell.wait(cx, "the left pane to grow", |s, cx| {
        s.find(cx, "terminal-pane-0")
            .is_some_and(|b| b.size.width > before + px(50.))
    });
    let tree = shell.tree(cx);
    let r = ratios(&tree);
    assert!(r[0] > r[1], "{r:?}");
    assert!(near(r[0] + r[1], 2.), "the pair's sum is kept: {r:?}");
    // Written on release.
    let saved = saved_tree(&setup);
    assert_eq!(ratios(&saved), r);

    // Dragged to the far edge of the right pane: it keeps its floor
    // (`MIN_PANE_PX` of the split, less the divider's and borders' share).
    let bar = shell.find(cx, "terminal-divider-0").unwrap();
    let start = point(bar.center().x, bar.top() + px(3.));
    let far = point(
        shell.find(cx, "terminal-pane-1").unwrap().right() - px(2.),
        start.y,
    );
    let mut v = shell.visual(cx);
    v.simulate_mouse_down(start, MouseButton::Left, Modifiers::none());
    v.simulate_mouse_move(far, Some(MouseButton::Left), Modifiers::none());
    v.simulate_mouse_up(far, MouseButton::Left, Modifiers::none());
    shell.wait(cx, "the right pane at its floor", |s, cx| {
        s.find(cx, "terminal-pane-1")
            .is_some_and(|b| b.size.width < px(100.))
    });
    let right = shell.find(cx, "terminal-pane-1").unwrap().size.width;
    assert!(right > px(50.), "{right:?}");
    let r = ratios(&shell.tree(cx));
    assert!(near(r[0] + r[1], 2.), "{r:?}");
    assert!(r[1] < 0.3, "{r:?}");
}

#[gpui::test]
fn a_dividers_button_flips_its_pair_and_back(cx: &mut TestAppContext) {
    let (_setup, shell) = two_panes(cx);
    let pids = shell.pids(cx);
    shell.click(cx, "terminal-divider-toggle-0");
    shell.wait(cx, "the panes to stack", |s, cx| {
        match (s.find(cx, "terminal-pane-0"), s.find(cx, "terminal-pane-1")) {
            (Some(a), Some(b)) => b.top() >= a.bottom(),
            _ => false,
        }
    });
    // The same shells, in the same order.
    assert_eq!(shell.pids(cx), pids);
    // The pair is now a column inside the root row: its divider is `0-0`.
    assert_eq!(shape(&shell.tree(cx)), "row[col[left,right]]");
    shell.click(cx, "terminal-divider-toggle-0-0");
    shell.wait(cx, "the panes to sit side by side again", |s, cx| {
        match (s.find(cx, "terminal-pane-0"), s.find(cx, "terminal-pane-1")) {
            (Some(a), Some(b)) => b.left() >= a.right(),
            _ => false,
        }
    });
    assert_eq!(shell.pids(cx), pids);
    assert_eq!(shape(&shell.tree(cx)), "row[left,right]");
}

#[gpui::test]
fn dragging_a_pane_by_its_grip_to_an_edge_splits_without_touching_its_shell(
    cx: &mut TestAppContext,
) {
    let (setup, shell) = two_panes(cx);
    let pids = shell.pids(cx);
    let grip = shell.find(cx, "terminal-pane-grip-0").unwrap().center();
    let target = shell.find(cx, "terminal-pane-1").unwrap();
    // The bottom edge of the right pane.
    let over = point(
        target.left() + target.size.width * 0.5,
        target.top() + target.size.height * 0.95,
    );
    let mut v = shell.visual(cx);
    v.simulate_mouse_down(grip, MouseButton::Left, Modifiers::none());
    v.simulate_mouse_move(
        grip + point(px(10.), px(10.)),
        Some(MouseButton::Left),
        Modifiers::none(),
    );
    v.simulate_mouse_move(over, Some(MouseButton::Left), Modifiers::none());
    shell.wait(cx, "the drop indicator", |s, cx| {
        s.find(cx, "terminal-drop-indicator").is_some()
    });
    let mut v = shell.visual(cx);
    v.simulate_mouse_up(over, MouseButton::Left, Modifiers::none());
    shell.wait(cx, "the panes to rearrange", |s, cx| {
        leaf_ids(&s.tree(cx)) == ["right".to_string(), "left".to_string()]
    });
    // `left` dropped below `right`: stacked, `right` above.
    assert_eq!(shape(&shell.tree(cx)), "row[col[right,left]]");
    shell.panes_ready(cx, 2);
    assert_eq!(shell.pids(cx), [pids[1], pids[0]]);
    assert!(pids.iter().all(|p| alive(*p)));
    let (a, b) = (
        shell.find(cx, "terminal-pane-0").unwrap(),
        shell.find(cx, "terminal-pane-1").unwrap(),
    );
    assert!(b.top() >= a.bottom(), "{a:?} {b:?}");
    assert!(shell.find(cx, "terminal-drop-indicator").is_none());
    assert_eq!(saved_tree(&setup), shell.tree(cx));
}

#[gpui::test]
fn pressing_a_panes_title_gives_it_the_keyboard_and_closing_another_keeps_it(
    cx: &mut TestAppContext,
) {
    let tree = sp(
        "root",
        Orientation::Row,
        vec![c(1., l("a")), c(1., l("b")), c(1., l("c"))],
    );
    let setup = setup(
        "projects/1/terminal",
        Some(serde_json::json!({ "project:1": tree })),
    );
    let shell = open(cx, &setup);
    shell.panes_ready(cx, 3);
    shell.wait(cx, "the first pane's focus", |s, cx| s.focused(cx, 0));

    // Pressing the second pane's header (between the grip and the buttons)
    // moves the border and the keyboard together.
    let press_title = |cx: &mut TestAppContext, pane: usize| {
        let b = shell.find(cx, &format!("terminal-pane-{pane}")).unwrap();
        let title = point(b.left() + px(60.), b.top() + px(12.));
        shell.visual(cx).simulate_click(title, Modifiers::none());
    };
    press_title(cx, 1);
    shell.wait(cx, "the second pane's focus", |s, cx| {
        s.focused(cx, 1) && !s.focused(cx, 0)
    });
    shell.type_line(cx, "echo via-title");
    shell.wait(cx, "the second pane's output", |s, cx| {
        has_line(&s.text(cx, 1), "via-title")
    });
    assert!(!shell.text(cx, 0).contains("via-title"));
    let active = shell.main.read_with(cx, |m, _| m.terminal_view(SCOPE));
    assert_eq!(active, Some(shell.views(cx)[1].clone()));

    // Closing an unfocused pane leaves the keyboard where it was: the first
    // pane is typed in, the middle one closed, the third is not handed it.
    press_title(cx, 0);
    shell.wait(cx, "the first pane's focus", |s, cx| s.focused(cx, 0));
    let pids = shell.pids(cx);
    shell.click(cx, "terminal-pane-close-1");
    shell.panes_ready(cx, 2);
    until("the closed shell to die", || !alive(pids[1]));
    assert_eq!(shell.pids(cx), [pids[0], pids[2]]);
    shell.wait(cx, "the keyboard to stay", |s, cx| {
        s.focused(cx, 0) && !s.focused(cx, 1)
    });
    shell.type_line(cx, "echo still-here");
    shell.wait(cx, "the output", |s, cx| {
        has_line(&s.text(cx, 0), "still-here")
    });
    assert!(!shell.text(cx, 1).contains("still-here"));
}
