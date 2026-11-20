//! The Files tab's open-file tabs and split (task 2922): `tabs.rs`' pure
//! transitions and storage rules, one test per case of the web's
//! `fileTabs.test.ts` and `openFiles.test.ts` (same assertions), then headless
//! (GPUI TestPlatform) checks of the host: three files make three tabs, a
//! close leaves two, open-beside splits, the tabs survive leaving the Files
//! tab and are restored from the layout, the keys and the tab menu.

use gpui::{
    AppContext as _, Bounds, Entity, Modifiers, MouseButton, Pixels, TestAppContext,
    VisualTestContext, WindowHandle,
};
use gpui_component::Root;
use naru::core::Store;
use naru_desktop::Main;
use naru_desktop::data::Data;
use naru_desktop::files::tabs::{
    BulkClose, DEFAULT_RATIO, MAX_RATIO, MIN_RATIO, OPEN_FILES_KEY, Pane, PaneSide, TabRect,
    TabSource, TabsState, activate_tab, bulk_close_targets, clamp_menu, clamp_ratio, close_subtree,
    close_tab, close_tabs, collapse_split, cycle_tab, drop_index, empty, focus_pane,
    load_open_files, move_tab, open_file, open_file_beside, open_paths, rename_subtree,
    save_open_files, set_ratio, split_pane, split_with_tab,
};
use naru_desktop::layout::Layout;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::{Duration, Instant};

use PaneSide::{Left, Right};

fn v(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

fn pane(tabs: &[&str], active: Option<&str>) -> Pane {
    Pane {
        tabs: v(tabs),
        active: active.map(String::from),
    }
}

/// Three files open in one pane, the last one active: what three tree clicks
/// leave behind.
fn three() -> TabsState {
    ["a.rs", "b.ts", "c.md"]
        .iter()
        .fold(empty(), |acc, p| open_file(&acc, p))
}

/// `three()` split, so both panes hold something.
fn split() -> TabsState {
    split_pane(&three()).unwrap()
}

fn src(side: PaneSide, path: &str) -> TabSource {
    TabSource {
        side,
        path: path.into(),
    }
}

/// Every invariant `TabsState` documents, asserted on a result rather than
/// assumed.
fn well_formed(state: &TabsState) {
    if state.right.is_none() {
        assert_eq!(state.focused, Left);
    }
    for pane in [Some(&state.left), state.right.as_ref()]
        .into_iter()
        .flatten()
    {
        let unique: BTreeSet<_> = pane.tabs.iter().collect();
        assert_eq!(unique.len(), pane.tabs.len());
        match &pane.active {
            None => assert!(pane.tabs.is_empty()),
            Some(a) => assert!(pane.tabs.contains(a)),
        }
    }
}

// fileTabs.test.ts: openFile

#[test]
fn open_file_appends_and_activates_in_click_order() {
    let s = three();
    assert_eq!(s.left.tabs, v(&["a.rs", "b.ts", "c.md"]));
    assert_eq!(s.left.active.as_deref(), Some("c.md"));
    assert!(s.right.is_none());
    well_formed(&s);
}

#[test]
fn open_file_reopening_an_open_file_activates_it_without_adding_a_tab() {
    let s = open_file(&three(), "a.rs");
    assert_eq!(s.left.tabs, v(&["a.rs", "b.ts", "c.md"]));
    assert_eq!(s.left.active.as_deref(), Some("a.rs"));
    well_formed(&s);
}

#[test]
fn open_file_opens_into_whichever_pane_has_focus() {
    let s = open_file(&split(), "d.py");
    assert_eq!(s.focused, Right);
    assert_eq!(s.right.as_ref().unwrap().tabs, v(&["c.md", "d.py"]));
    assert_eq!(s.left.tabs, v(&["a.rs", "b.ts", "c.md"]));
    well_formed(&s);
}

#[test]
fn open_file_refocuses_the_other_pane_rather_than_duplicating_a_file_it_holds() {
    // Right pane focused, holding only c.md; a.rs lives in the left pane.
    let s = open_file(&split(), "a.rs");
    assert_eq!(s.focused, Left);
    assert_eq!(s.left.active.as_deref(), Some("a.rs"));
    assert_eq!(s.right.as_ref().unwrap().tabs, v(&["c.md"]));
    well_formed(&s);
}

// closeTab

#[test]
fn close_tab_activates_the_right_hand_neighbour() {
    let s = close_tab(&activate_tab(&three(), Left, "b.ts"), Left, "b.ts");
    assert_eq!(s.left.tabs, v(&["a.rs", "c.md"]));
    assert_eq!(s.left.active.as_deref(), Some("c.md"));
    well_formed(&s);
}

#[test]
fn close_tab_falls_back_to_the_left_hand_neighbour_for_the_last_tab() {
    let s = close_tab(&three(), Left, "c.md");
    assert_eq!(s.left.active.as_deref(), Some("b.ts"));
    well_formed(&s);
}

#[test]
fn close_tab_leaves_the_active_tab_alone_when_closing_another_one() {
    let s = close_tab(&three(), Left, "a.rs");
    assert_eq!(s.left.active.as_deref(), Some("c.md"));
    well_formed(&s);
}

#[test]
fn close_tab_closing_everything_in_a_single_pane_leaves_the_empty_state() {
    let s = ["c.md", "b.ts", "a.rs"]
        .iter()
        .fold(three(), |acc, p| close_tab(&acc, Left, p));
    assert!(s.left.tabs.is_empty());
    assert_eq!(s.left.active, None);
    assert!(s.right.is_none());
    well_formed(&s);
}

#[test]
fn close_tab_collapses_the_split_when_a_pane_empties_survivor_keeps_its_tabs() {
    let s = close_tab(&split(), Right, "c.md");
    assert!(s.right.is_none());
    assert_eq!(s.focused, Left);
    assert_eq!(s.left.tabs, v(&["a.rs", "b.ts", "c.md"]));
    well_formed(&s);
}

#[test]
fn close_tab_collapses_onto_the_right_pane_when_the_left_one_empties() {
    let mut s = split();
    for p in ["a.rs", "b.ts", "c.md"] {
        s = close_tab(&s, Left, p);
    }
    assert!(s.right.is_none());
    assert_eq!(s.left.tabs, v(&["c.md"]));
    assert_eq!(s.left.active.as_deref(), Some("c.md"));
    well_formed(&s);
}

#[test]
fn close_tab_is_a_no_op_for_a_path_that_pane_does_not_hold() {
    let s = three();
    assert_eq!(close_tab(&s, Left, "nope.rs"), s);
    assert_eq!(close_tab(&s, Right, "a.rs"), s);
}

// renameSubtree

#[test]
fn rename_subtree_keeps_a_renamed_file_in_place_active_and_open() {
    let s = rename_subtree(&activate_tab(&three(), Left, "b.ts"), "b.ts", "z.ts");
    assert_eq!(s.left.tabs, v(&["a.rs", "z.ts", "c.md"]));
    assert_eq!(s.left.active.as_deref(), Some("z.ts"));
    well_formed(&s);
}

#[test]
fn rename_subtree_rewrites_every_tab_under_a_renamed_directory_in_both_panes() {
    let mut s = ["src/a.rs", "src/deep/b.rs", "src2/keep.rs"]
        .iter()
        .fold(empty(), |acc, p| open_file(&acc, p));
    s = split_pane(&s).unwrap(); // right pane holds src2/keep.rs
    s = open_file(&s, "src/a.rs"); // ...and re-focuses left, where it lives
    s = rename_subtree(&s, "src", "lib");
    assert_eq!(
        s.left.tabs,
        v(&["lib/a.rs", "lib/deep/b.rs", "src2/keep.rs"])
    );
    assert_eq!(s.left.active.as_deref(), Some("lib/a.rs"));
    // A sibling whose name merely starts with the renamed one is untouched:
    // `src2` is not under `src`.
    assert_eq!(s.right.as_ref().unwrap().tabs, v(&["src2/keep.rs"]));
    well_formed(&s);
}

#[test]
fn rename_subtree_follows_a_move_across_directories_in_both_panes() {
    // A move is a rename whose parent changed: `src/a.rs` -> `lib/src/a.rs`.
    let mut s = ["src/a.rs", "src/deep/b.rs"]
        .iter()
        .fold(empty(), |acc, p| open_file(&acc, p));
    s = split_pane(&s).unwrap(); // right pane copies the active src/deep/b.rs
    s = rename_subtree(&s, "src", "lib/src");
    assert_eq!(s.left.tabs, v(&["lib/src/a.rs", "lib/src/deep/b.rs"]));
    let right = s.right.clone().unwrap();
    assert_eq!(right.tabs, v(&["lib/src/deep/b.rs"]));
    assert_eq!(right.active.as_deref(), Some("lib/src/deep/b.rs"));
    // ...and a single file moved up to the root.
    s = rename_subtree(&s, "lib/src/a.rs", "a.rs");
    assert_eq!(s.left.tabs, v(&["a.rs", "lib/src/deep/b.rs"]));
    well_formed(&s);
}

#[test]
fn rename_subtree_drops_the_duplicate_when_a_rename_lands_on_an_already_open_path() {
    let s = rename_subtree(&three(), "a.rs", "c.md");
    assert_eq!(s.left.tabs, v(&["c.md", "b.ts"]));
    assert_eq!(s.left.active.as_deref(), Some("c.md"));
    well_formed(&s);
}

#[test]
fn rename_subtree_dedupes_per_pane_leaving_the_other_pane_its_own_copy() {
    // Both panes hold c.md (split_pane copies it); renaming a.rs onto it must
    // collide in the left pane only.
    let s = rename_subtree(&split(), "a.rs", "c.md");
    assert_eq!(s.left.tabs, v(&["c.md", "b.ts"]));
    assert_eq!(s.right.as_ref().unwrap().tabs, v(&["c.md"]));
    well_formed(&s);
}

#[test]
fn rename_subtree_is_a_no_op_for_an_unopened_path_or_a_rename_to_the_same_name() {
    let s = three();
    assert_eq!(rename_subtree(&s, "nope.rs", "other.rs"), s);
    assert_eq!(rename_subtree(&s, "a.rs", "a.rs"), s);
    assert_eq!(rename_subtree(&empty(), "a.rs", "b.rs").left.active, None);
}

// closeSubtree

#[test]
fn close_subtree_closes_one_file_exactly_as_close_tab_would() {
    let s = close_subtree(&activate_tab(&three(), Left, "b.ts"), "b.ts");
    assert_eq!(s.left.tabs, v(&["a.rs", "c.md"]));
    assert_eq!(s.left.active.as_deref(), Some("c.md"));
    well_formed(&s);
}

#[test]
fn close_subtree_closes_every_tab_under_a_deleted_directory_and_keeps_the_rest() {
    let opened = ["src/a.rs", "src/deep/b.rs", "src2/keep.rs"]
        .iter()
        .fold(empty(), |acc, p| open_file(&acc, p));
    let s = close_subtree(&opened, "src");
    assert_eq!(s.left.tabs, v(&["src2/keep.rs"]));
    assert_eq!(s.left.active.as_deref(), Some("src2/keep.rs"));
    well_formed(&s);
}

#[test]
fn close_subtree_collapses_the_split_when_it_empties_a_pane() {
    let s = close_subtree(&split(), "c.md");
    assert!(s.right.is_none());
    assert_eq!(s.focused, Left);
    assert_eq!(s.left.tabs, v(&["a.rs", "b.ts"]));
    well_formed(&s);
}

#[test]
fn close_subtree_empties_both_panes_of_a_split_without_stranding_one() {
    // Every open path is under `src`, so the loop has to keep going after the
    // collapse renamed the survivor to `left`.
    let mut s = ["src/a.rs", "src/b.rs"]
        .iter()
        .fold(empty(), |acc, p| open_file(&acc, p));
    s = split_pane(&s).unwrap();
    s = close_subtree(&s, "src");
    assert!(s.right.is_none());
    assert!(s.left.tabs.is_empty());
    assert_eq!(s.left.active, None);
    well_formed(&s);
}

#[test]
fn close_subtree_is_a_no_op_when_nothing_under_the_target_is_open() {
    let s = three();
    assert_eq!(close_subtree(&s, "src"), s);
    assert_eq!(close_subtree(&s, "a"), s);
}

// splitPane / collapseSplit

#[test]
fn split_pane_copies_the_active_tab_into_a_new_focused_right_pane() {
    let s = split();
    let right = s.right.clone().unwrap();
    assert_eq!(right.tabs, v(&["c.md"]));
    assert_eq!(right.active.as_deref(), Some("c.md"));
    assert_eq!(s.left.tabs, v(&["a.rs", "b.ts", "c.md"]));
    assert_eq!(s.focused, Right);
    assert_eq!(s.ratio, DEFAULT_RATIO);
    well_formed(&s);
}

#[test]
fn split_pane_refuses_to_split_twice_or_with_nothing_open() {
    assert_eq!(split_pane(&split()), None);
    assert_eq!(split_pane(&empty()), None);
}

#[test]
fn collapse_split_collapses_onto_the_focused_pane() {
    assert_eq!(collapse_split(&split()).left.tabs, v(&["c.md"]));
    assert_eq!(
        collapse_split(&focus_pane(&split(), Left)).left.tabs,
        v(&["a.rs", "b.ts", "c.md"])
    );
    well_formed(&collapse_split(&split()));
}

#[test]
fn collapse_split_is_a_no_op_with_no_split_to_collapse() {
    let s = three();
    assert_eq!(collapse_split(&s), s);
}

// splitWithTab

#[test]
fn split_with_tab_moves_the_dragged_tab_into_a_new_right_pane() {
    let s = split_with_tab(&three(), &src(Left, "a.rs")).unwrap();
    assert_eq!(s.left.tabs, v(&["b.ts", "c.md"]));
    assert_eq!(s.right.as_ref().unwrap().tabs, v(&["a.rs"]));
    assert_eq!(s.focused, Right);
    well_formed(&s);
}

#[test]
fn split_with_tab_refuses_when_it_would_empty_the_source_pane_or_when_already_split() {
    let one = open_file(&empty(), "a.rs");
    assert_eq!(split_with_tab(&one, &src(Left, "a.rs")), None);
    assert_eq!(split_with_tab(&split(), &src(Left, "a.rs")), None);
}

// dropIndex

fn rects() -> Vec<TabRect> {
    vec![
        TabRect {
            left: 0.,
            right: 100.,
        },
        TabRect {
            left: 100.,
            right: 200.,
        },
        TabRect {
            left: 200.,
            right: 300.,
        },
    ]
}

#[test]
fn drop_index_is_the_midpoint_scheme() {
    let r = rects();
    assert_eq!(drop_index(&r, 10.), 0);
    assert_eq!(drop_index(&r, 49.), 0);
    assert_eq!(drop_index(&r, 51.), 1);
    assert_eq!(drop_index(&r, 149.), 1);
    assert_eq!(drop_index(&r, 151.), 2);
    assert_eq!(drop_index(&r, 290.), 3);
}

#[test]
fn drop_index_clamps_outside_the_strip_without_a_special_case() {
    let r = rects();
    assert_eq!(drop_index(&r, -500.), 0);
    assert_eq!(drop_index(&r, 5000.), 3);
    assert_eq!(drop_index(&[], 42.), 0);
}

// moveTab

#[test]
fn move_tab_reorders_within_a_strip() {
    let s = move_tab(&three(), &src(Left, "c.md"), Left, 0).unwrap();
    assert_eq!(s.left.tabs, v(&["c.md", "a.rs", "b.ts"]));
    assert_eq!(s.left.active.as_deref(), Some("c.md"));
    well_formed(&s);
}

#[test]
fn move_tab_accounts_for_the_dragged_tab_leaving_its_own_slot_on_a_rightward_move() {
    let s = move_tab(&three(), &src(Left, "a.rs"), Left, 3).unwrap();
    assert_eq!(s.left.tabs, v(&["b.ts", "c.md", "a.rs"]));
    well_formed(&s);
}

#[test]
fn move_tab_writes_nothing_for_a_drop_on_itself_or_back_at_its_own_index() {
    let s = three();
    assert_eq!(move_tab(&s, &src(Left, "b.ts"), Left, 1), None);
    assert_eq!(move_tab(&s, &src(Left, "b.ts"), Left, 2), None);
    assert_eq!(move_tab(&s, &src(Left, "a.rs"), Left, 0), None);
    assert_eq!(move_tab(&s, &src(Left, "c.md"), Left, 3), None);
}

#[test]
fn move_tab_writes_nothing_for_an_unknown_tab_or_a_pane_that_is_not_there() {
    let s = three();
    assert_eq!(move_tab(&s, &src(Left, "nope.rs"), Left, 0), None);
    assert_eq!(move_tab(&s, &src(Left, "a.rs"), Right, 0), None);
}

#[test]
fn move_tab_moves_across_panes_at_the_drop_index_and_activates_it_there() {
    let s = move_tab(&split(), &src(Left, "a.rs"), Right, 1).unwrap();
    assert_eq!(s.left.tabs, v(&["b.ts", "c.md"]));
    let right = s.right.clone().unwrap();
    assert_eq!(right.tabs, v(&["c.md", "a.rs"]));
    assert_eq!(right.active.as_deref(), Some("a.rs"));
    assert_eq!(s.focused, Right);
    well_formed(&s);
}

#[test]
fn move_tab_never_mints_a_third_copy_when_the_destination_already_holds_the_path() {
    // Left and right both hold c.md after a split; dragging the left copy
    // across just closes it, since the right pane is already showing it.
    assert_eq!(move_tab(&split(), &src(Left, "c.md"), Right, 0), None);
    let first = move_tab(&split(), &src(Left, "a.rs"), Right, 0).unwrap();
    let s = move_tab(&first, &src(Left, "c.md"), Right, 0).unwrap();
    assert_eq!(s.left.tabs, v(&["b.ts"]));
    let right = s.right.clone().unwrap();
    assert_eq!(right.tabs, v(&["a.rs", "c.md"]));
    assert_eq!(right.active.as_deref(), Some("c.md"));
    well_formed(&s);
}

#[test]
fn move_tab_collapses_the_split_when_the_cross_pane_move_empties_the_source() {
    let both = split_with_tab(&three(), &src(Left, "a.rs")).unwrap();
    let s = move_tab(&both, &src(Right, "a.rs"), Left, 0).unwrap();
    assert!(s.right.is_none());
    assert_eq!(s.left.tabs, v(&["a.rs", "b.ts", "c.md"]));
    assert_eq!(s.left.active.as_deref(), Some("a.rs"));
    well_formed(&s);
}

// ratio

#[test]
fn ratio_clamps_to_a_pane_neither_side_can_zero_out() {
    assert_eq!(clamp_ratio(0.), MIN_RATIO);
    assert_eq!(clamp_ratio(1.), MAX_RATIO);
    assert_eq!(clamp_ratio(0.4), 0.4);
    assert_eq!(clamp_ratio(f64::NAN), DEFAULT_RATIO);
}

#[test]
fn ratio_only_applies_while_split() {
    let s = three();
    assert_eq!(set_ratio(&s, 0.3), s);
    assert_eq!(set_ratio(&split(), 0.3).ratio, 0.3);
}

// openPaths

#[test]
fn open_paths_deduplicates_the_path_a_split_has_in_both_panes() {
    let mut paths = open_paths(&split());
    paths.sort();
    assert_eq!(paths, v(&["a.rs", "b.ts", "c.md"]));
    assert!(open_paths(&empty()).is_empty());
}

// focusPane

#[test]
fn focus_pane_cannot_focus_a_pane_that_does_not_exist() {
    let s = three();
    assert_eq!(focus_pane(&s, Right), s);
    assert_eq!(focus_pane(&split(), Left).focused, Left);
}

// cycleTab

#[test]
fn cycle_tab_steps_forward_and_back_through_the_strip() {
    let s = three(); // 'c.md' active, last of three
    assert_eq!(
        cycle_tab(&s, Left, false).unwrap().left.active.as_deref(),
        Some("b.ts")
    );
    assert_eq!(
        cycle_tab(&s, Left, true).unwrap().left.active.as_deref(),
        Some("a.rs")
    );
}

#[test]
fn cycle_tab_wraps_at_both_ends_rather_than_stopping() {
    let first = activate_tab(&three(), Left, "a.rs");
    assert_eq!(
        cycle_tab(&first, Left, false)
            .unwrap()
            .left
            .active
            .as_deref(),
        Some("c.md")
    );
    assert_eq!(
        cycle_tab(&first, Left, true)
            .unwrap()
            .left
            .active
            .as_deref(),
        Some("b.ts")
    );
}

#[test]
fn cycle_tab_steps_the_named_pane_only_and_focuses_it() {
    let s = TabsState {
        left: pane(&["a.rs", "b.ts"], Some("a.rs")),
        right: Some(pane(&["c.md", "d.go"], Some("c.md"))),
        focused: Left,
        ratio: DEFAULT_RATIO,
    };
    let next = cycle_tab(&s, Right, true).unwrap();
    assert_eq!(next.right.as_ref().unwrap().active.as_deref(), Some("d.go"));
    assert_eq!(next.left.active.as_deref(), Some("a.rs"));
    assert_eq!(next.focused, Right);
}

#[test]
fn cycle_tab_is_a_no_op_with_nothing_to_step_to() {
    assert_eq!(cycle_tab(&empty(), Left, true), None);
    assert_eq!(cycle_tab(&three(), Right, true), None); // unsplit
    // A one-tab pane would wrap onto the tab already showing.
    assert_eq!(cycle_tab(&split(), Right, true), None);
}

#[test]
fn cycle_tab_leaves_a_well_formed_state() {
    let s = cycle_tab(&three(), Left, true).unwrap();
    well_formed(&s);
    assert_eq!(s.left.tabs, v(&["a.rs", "b.ts", "c.md"]));
}

// bulkCloseTargets

#[test]
fn bulk_close_targets_names_each_actions_tabs_in_strip_order_in_that_pane_only() {
    let none = BTreeSet::new();
    let s = three();
    assert_eq!(
        bulk_close_targets(&s, Left, "b.ts", BulkClose::Others, &none),
        v(&["a.rs", "c.md"])
    );
    assert_eq!(
        bulk_close_targets(&s, Left, "a.rs", BulkClose::Right, &none),
        v(&["b.ts", "c.md"])
    );
    assert_eq!(
        bulk_close_targets(&s, Left, "b.ts", BulkClose::All, &none),
        v(&["a.rs", "b.ts", "c.md"])
    );
    // split(): right pane holds only c.md.
    assert_eq!(
        bulk_close_targets(&split(), Right, "c.md", BulkClose::All, &none),
        v(&["c.md"])
    );
}

#[test]
fn bulk_close_targets_saved_skips_dirty_tabs() {
    let dirty = BTreeSet::from(["b.ts".to_string()]);
    assert_eq!(
        bulk_close_targets(&three(), Left, "a.rs", BulkClose::Saved, &dirty),
        v(&["a.rs", "c.md"])
    );
}

#[test]
fn bulk_close_targets_is_empty_a_disabled_item_when_the_action_would_do_nothing() {
    let none = BTreeSet::new();
    let s = three();
    assert!(bulk_close_targets(&s, Left, "c.md", BulkClose::Right, &none).is_empty());
    assert!(bulk_close_targets(&split(), Right, "c.md", BulkClose::Others, &none).is_empty());
    let all_dirty: BTreeSet<String> = ["a.rs", "b.ts", "c.md"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    assert!(bulk_close_targets(&s, Left, "a.rs", BulkClose::Saved, &all_dirty).is_empty());
    assert!(bulk_close_targets(&s, Right, "a.rs", BulkClose::All, &none).is_empty()); // unsplit
    assert!(bulk_close_targets(&s, Left, "nope", BulkClose::All, &none).is_empty());
}

// closeTabs

#[test]
fn close_tabs_closes_the_set_and_activates_by_close_tabs_rule() {
    let s = activate_tab(&three(), Left, "a.rs");
    // a.rs active and closed with b.ts: its right neighbour that survives is c.md.
    let next = close_tabs(&s, Left, &v(&["a.rs", "b.ts"]));
    assert_eq!(next.left, pane(&["c.md"], Some("c.md")));
    well_formed(&next);
    // Closing to the right of the active tab leaves it active.
    let right = close_tabs(&s, Left, &v(&["b.ts", "c.md"]));
    assert_eq!(right.left, pane(&["a.rs"], Some("a.rs")));
}

#[test]
fn close_tabs_closing_all_of_the_only_pane_leaves_the_empty_state() {
    let next = close_tabs(&three(), Left, &v(&["a.rs", "b.ts", "c.md"]));
    assert_eq!(next, empty());
}

#[test]
fn close_tabs_emptying_the_right_pane_collapses_the_split() {
    let next = close_tabs(&split(), Right, &v(&["c.md"]));
    assert!(next.right.is_none());
    assert_eq!(next.left.tabs, v(&["a.rs", "b.ts", "c.md"]));
    assert_eq!(next.focused, Left);
}

#[test]
fn close_tabs_emptying_the_left_pane_collapses_onto_the_right_and_never_reaches_into_it() {
    let s = TabsState {
        left: pane(&["a.rs", "b.ts"], Some("a.rs")),
        right: Some(pane(&["b.ts", "c.md"], Some("b.ts"))),
        focused: Left,
        ratio: DEFAULT_RATIO,
    };
    // A stray extra path after the collapse must not close the survivor's copy.
    let next = close_tabs(&s, Left, &v(&["a.rs", "b.ts", "c.md"]));
    assert!(next.right.is_none());
    assert_eq!(next.left, pane(&["b.ts", "c.md"], Some("b.ts")));
    well_formed(&next);
}

#[test]
fn close_tabs_a_path_open_in_both_panes_closes_only_in_the_named_one() {
    let next = close_tabs(&split(), Left, &v(&["c.md"]));
    assert_eq!(next.left.tabs, v(&["a.rs", "b.ts"]));
    assert_eq!(next.right.as_ref().unwrap().tabs, v(&["c.md"]));
    assert!(open_paths(&next).contains(&"c.md".to_string()));
}

// clampMenu

#[test]
fn clamp_menu_leaves_a_menu_that_fits_where_it_was_opened() {
    assert_eq!(clamp_menu(100., 50., 180., 150., 1280., 800.), (100., 50.));
}

#[test]
fn clamp_menu_pulls_a_menu_back_inside_the_right_and_bottom_edges_and_at_phone_width() {
    assert_eq!(
        clamp_menu(1250., 780., 180., 150., 1280., 800.),
        (1096., 646.)
    );
    assert_eq!(clamp_menu(300., 10., 180., 150., 375., 667.), (191., 10.));
    // Wider than the viewport: pinned to the left margin rather than off-screen.
    assert_eq!(clamp_menu(10., 10., 400., 150., 375., 667.).0, 4.);
}

// openFileBeside

#[test]
fn open_file_beside_opens_a_split_with_just_that_file_when_there_is_room() {
    let s = open_file_beside(&three(), "d.py", true);
    assert_eq!(s.left.tabs, v(&["a.rs", "b.ts", "c.md"]));
    assert_eq!(s.right, Some(pane(&["d.py"], Some("d.py"))));
    assert_eq!(s.focused, Right);
    well_formed(&s);
}

#[test]
fn open_file_beside_falls_back_to_an_ordinary_open_when_it_cannot_split_or_nothing_is_open() {
    assert_eq!(
        open_file_beside(&three(), "d.py", false),
        open_file(&three(), "d.py")
    );
    let none = open_file_beside(&empty(), "d.py", true);
    assert!(none.right.is_none());
    assert_eq!(none.left.tabs, v(&["d.py"]));
}

#[test]
fn open_file_beside_opens_into_the_unfocused_pane_of_a_split_and_focuses_it() {
    // split(): right pane focused, holding c.md.
    let s = open_file_beside(&split(), "d.py", true);
    assert_eq!(s.focused, Left);
    assert_eq!(s.left.tabs, v(&["a.rs", "b.ts", "c.md", "d.py"]));
    assert_eq!(s.left.active.as_deref(), Some("d.py"));
    assert_eq!(s.right.as_ref().unwrap().tabs, v(&["c.md"]));
    well_formed(&s);
}

// openFiles.test.ts

type Panels = BTreeMap<String, Value>;

/// Writes a raw (possibly corrupt) entry map the way a hand-edit or an older
/// shape would leave it.
fn seed(entries: Value) -> Panels {
    let mut p = Panels::new();
    p.insert(OPEN_FILES_KEY.to_string(), entries);
    p
}

fn stored_split() -> TabsState {
    TabsState {
        left: pane(&["a.ts", "b.ts"], Some("b.ts")),
        right: Some(pane(&["c.ts"], Some("c.ts"))),
        focused: Right,
        ratio: 0.4,
    }
}

fn entry(left: Value, right: Value, focused: &str, ratio: Value) -> Value {
    json!({ "left": left, "right": right, "focused": focused, "ratio": ratio })
}

#[test]
fn load_open_files_is_empty_for_an_absent_key_malformed_json_and_a_non_object() {
    assert_eq!(load_open_files(&Panels::new(), 1, false), empty());
    for raw in [json!("{not json"), json!(["a"]), json!(null)] {
        assert_eq!(load_open_files(&seed(raw), 1, false), empty());
    }
}

#[test]
fn load_open_files_is_empty_for_garbage_entry_shapes() {
    let p = seed(json!({"1": "nope", "2": 42, "3": null, "4": [], "5": {}}));
    for id in 1..=5 {
        assert_eq!(load_open_files(&p, id, false), empty());
    }
}

#[test]
fn load_open_files_round_trips_a_saved_state() {
    let mut p = Panels::new();
    save_open_files(&mut p, 7, &stored_split());
    assert_eq!(load_open_files(&p, 7, false), stored_split());
}

#[test]
fn load_open_files_repairs_an_active_that_is_not_in_its_pane() {
    let p = seed(json!({"7": entry(
        json!({"tabs": ["a.ts", "b.ts"], "active": "gone.ts"}), json!(null), "left", json!(0.5))}));
    assert_eq!(
        load_open_files(&p, 7, false).left,
        pane(&["a.ts", "b.ts"], Some("a.ts"))
    );
}

#[test]
fn load_open_files_nulls_the_active_of_an_empty_pane_and_drops_an_empty_right_pane() {
    let p = seed(json!({"7": entry(
        json!({"tabs": [], "active": "a.ts"}),
        json!({"tabs": [], "active": "c.ts"}), "right", json!(0.5))}));
    assert_eq!(load_open_files(&p, 7, false), empty());
}

#[test]
fn load_open_files_promotes_the_right_pane_when_only_the_left_is_empty() {
    let p = seed(json!({"7": entry(
        json!({"tabs": [], "active": null}),
        json!({"tabs": ["c.ts"], "active": "c.ts"}), "right", json!(0.5))}));
    let s = load_open_files(&p, 7, false);
    assert_eq!(s.left, pane(&["c.ts"], Some("c.ts")));
    assert!(s.right.is_none());
    assert_eq!(s.focused, Left);
}

#[test]
fn load_open_files_dedupes_a_pane_and_drops_non_string_tabs() {
    let p = seed(json!({"7": entry(
        json!({"tabs": ["a.ts", "a.ts", 3, null, "", "b.ts"], "active": "b.ts"}),
        json!(null), "left", json!(0.5))}));
    assert_eq!(
        load_open_files(&p, 7, false).left,
        pane(&["a.ts", "b.ts"], Some("b.ts"))
    );
}

#[test]
fn load_open_files_clamps_an_out_of_range_or_non_numeric_ratio() {
    let with = |ratio: Value| {
        let mut e = serde_json::to_value(stored_split()).unwrap();
        e["ratio"] = ratio;
        e
    };
    let p = seed(json!({"1": with(json!(5)), "2": with(json!(-1)), "3": with(json!("wide"))}));
    assert_eq!(load_open_files(&p, 1, false).ratio, MAX_RATIO);
    assert_eq!(load_open_files(&p, 2, false).ratio, MIN_RATIO);
    assert_eq!(load_open_files(&p, 3, false).ratio, DEFAULT_RATIO);
}

#[test]
fn load_open_files_never_reports_right_focus_without_a_right_pane() {
    let p = seed(json!({"7": entry(
        json!({"tabs": ["a.ts"], "active": "a.ts"}), json!(null), "right", json!(0.5))}));
    assert_eq!(load_open_files(&p, 7, false).focused, Left);
}

#[test]
fn load_open_files_folds_a_stored_split_on_the_narrow_tier_keeping_the_focused_pane() {
    let mut p = Panels::new();
    save_open_files(&mut p, 7, &stored_split());
    let s = load_open_files(&p, 7, true);
    assert!(s.right.is_none());
    assert_eq!(s.left, pane(&["c.ts"], Some("c.ts")));
    assert_eq!(s.focused, Left);
}

#[test]
fn load_open_files_keeps_projects_isolated() {
    let mut p = Panels::new();
    save_open_files(&mut p, 1, &stored_split());
    assert_eq!(load_open_files(&p, 2, false), empty());
    let z = TabsState {
        left: pane(&["z.ts"], Some("z.ts")),
        ..empty()
    };
    save_open_files(&mut p, 2, &z);
    assert_eq!(load_open_files(&p, 1, false), stored_split());
    assert_eq!(load_open_files(&p, 2, false).left.tabs, v(&["z.ts"]));
}

#[test]
fn save_open_files_removes_the_entry_for_an_empty_state_instead_of_storing_one() {
    let mut p = Panels::new();
    save_open_files(&mut p, 1, &stored_split());
    save_open_files(&mut p, 2, &stored_split());
    save_open_files(&mut p, 1, &empty());
    let keys: Vec<&String> = p[OPEN_FILES_KEY].as_object().unwrap().keys().collect();
    assert_eq!(keys, ["2"]);
}

#[test]
fn save_open_files_writes_nothing_at_all_when_an_empty_state_has_no_entry_to_remove() {
    let mut p = Panels::new();
    assert!(!save_open_files(&mut p, 1, &empty()));
    assert!(!p.contains_key(OPEN_FILES_KEY));
}

// The host.

struct Shell {
    window: WindowHandle<Root>,
    main: Entity<Main>,
}

fn seed_db(db: &Path, folder: &Path) {
    let mut store = Store::open(db).unwrap();
    store
        .create_project("Alpha", None, None, Some(folder.to_str().unwrap()), None)
        .unwrap();
}

fn fixture(root: &Path) {
    std::fs::create_dir_all(root).unwrap();
    for (name, text) in [
        ("a.txt", "alpha\n"),
        ("b.txt", "bravo\n"),
        ("c.txt", "charlie\n"),
    ] {
        std::fs::write(root.join(name), text).unwrap();
    }
}

/// Opens the main window on project 1; `stored` seeds the layout's panels.
fn open(cx: &mut TestAppContext, db: &Path, dir: &Path, stored: Option<Value>) -> Shell {
    cx.executor().allow_parking();
    let layout = dir.join("layout.json");
    let mut saved = Layout {
        screen: "projects/1".into(),
        ..Layout::default()
    };
    if let Some(v) = stored {
        saved.panels.insert(OPEN_FILES_KEY.into(), v);
    }
    saved.save(&layout).unwrap();
    let (window, main) = cx.update(|cx| {
        gpui_component::init(cx);
        naru_desktop::open_main(cx, Data::open(db.to_path_buf()), layout)
            .expect("open the main window")
    });
    Shell { window, main }
}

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

    fn click_with(&self, cx: &mut TestAppContext, id: &str, modifiers: Modifiers) {
        let at = self
            .find(cx, id)
            .unwrap_or_else(|| panic!("no element {id}"))
            .center();
        self.visual(cx).simulate_click(at, modifiers);
    }

    fn click(&self, cx: &mut TestAppContext, id: &str) {
        self.click_with(cx, id, Modifiers::none());
    }

    fn right_click(&self, cx: &mut TestAppContext, id: &str) {
        let at = self
            .find(cx, id)
            .unwrap_or_else(|| panic!("no element {id}"))
            .center();
        let mut v = self.visual(cx);
        v.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
        v.simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
    }

    fn on_tab(&self, cx: &mut TestAppContext) {
        self.wait(cx, "the tab row", |s, cx| {
            s.find(cx, "project-tab-files").is_some()
        });
        self.click(cx, "project-tab-files");
        self.wait(cx, "the root rows", |s, cx| {
            s.find(cx, "file-row-a.txt").is_some()
        });
    }

    fn tabs(&self, cx: &mut TestAppContext) -> TabsState {
        self.main
            .read_with(cx, |m, _| m.files().tabs(1).cloned())
            .expect("project 1's tabs")
    }

    /// Opens `path` from the tree and waits for its tab.
    fn open_tab(&self, cx: &mut TestAppContext, path: &str) {
        self.click(cx, &format!("file-row-{path}"));
        self.wait(cx, "the tab", |s, cx| {
            s.find(cx, &format!("file-tab-{path}")).is_some()
        });
    }

    fn focus_editor(&self, cx: &mut TestAppContext) {
        self.wait(cx, "the editor", |s, cx| {
            s.main.read_with(cx, |m, _| m.file_editor(1).is_some())
        });
        let editor = self.main.read_with(cx, |m, _| m.file_editor(1)).unwrap();
        cx.update_window(self.window.into(), |_, window, cx| {
            editor.update(cx, |s, cx| {
                s.set_cursor_position(gpui_component::input::Position::new(0, 0), window, cx)
            });
        })
        .unwrap();
        cx.run_until_parked();
    }
}

fn project(tmp: &Path) -> (std::path::PathBuf, std::path::PathBuf) {
    let (db, folder) = (tmp.join("naru.db"), tmp.join("proj"));
    fixture(&folder);
    seed_db(&db, &folder);
    (db, folder)
}

#[gpui::test]
fn three_files_make_three_tabs_and_a_close_leaves_two(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let (db, _) = project(tmp.path());
    let shell = open(cx, &db, tmp.path(), None);
    shell.on_tab(cx);
    for path in ["a.txt", "b.txt", "c.txt"] {
        shell.open_tab(cx, path);
    }
    let s = shell.tabs(cx);
    assert_eq!(s.left.tabs, v(&["a.txt", "b.txt", "c.txt"]));
    assert_eq!(s.left.active.as_deref(), Some("c.txt"));
    assert!(shell.find(cx, "files-pane-left").is_some());
    assert!(shell.find(cx, "files-pane-right").is_none());

    // Re-opening one only activates it.
    shell.click(cx, "file-row-a.txt");
    shell.wait(cx, "a.txt active", |s, cx| {
        s.main
            .read_with(cx, |m, _| m.files().selected(1) == Some("a.txt"))
    });
    assert_eq!(shell.tabs(cx).left.tabs.len(), 3);

    shell.click(cx, "file-tab-close-b.txt");
    shell.wait(cx, "two tabs", |s, cx| {
        s.find(cx, "file-tab-b.txt").is_none()
    });
    assert_eq!(shell.tabs(cx).left.tabs, v(&["a.txt", "c.txt"]));
    assert!(
        !shell
            .main
            .read_with(cx, |m, _| m.files().has_doc(1, "b.txt"))
    );
    // The state is kept in the layout file.
    cx.run_until_parked();
    let stored: Value =
        serde_json::from_str(&std::fs::read_to_string(tmp.path().join("layout.json")).unwrap())
            .unwrap();
    assert_eq!(
        stored["panels"][OPEN_FILES_KEY]["1"]["left"]["tabs"],
        json!(["a.txt", "c.txt"])
    );
}

#[gpui::test]
fn open_beside_makes_a_right_pane_holding_the_file(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let (db, _) = project(tmp.path());
    let shell = open(cx, &db, tmp.path(), None);
    shell.on_tab(cx);
    shell.open_tab(cx, "a.txt");
    shell.click_with(
        cx,
        "file-row-c.txt",
        Modifiers {
            platform: true,
            ..Modifiers::none()
        },
    );
    shell.wait(cx, "the right pane", |s, cx| {
        s.find(cx, "files-pane-right").is_some() && s.find(cx, "file-tab-right-c.txt").is_some()
    });
    let s = shell.tabs(cx);
    assert_eq!(s.left.tabs, v(&["a.txt"]));
    assert_eq!(s.right, Some(pane(&["c.txt"], Some("c.txt"))));
    assert_eq!(s.focused, Right);
    assert!(shell.find(cx, "files-split-resize").is_some());

    // Clicking in the left pane focuses it.
    shell.click(cx, "file-tab-a.txt");
    shell.wait(cx, "the left pane focused", |s, cx| {
        s.tabs(cx).focused == Left
    });
    // Unsplit sits in the right strip, so pressing it focuses that pane,
    // which is the one that survives (the web's collapse-onto-focused).
    shell.click(cx, "files-unsplit");
    shell.wait(cx, "no right pane", |s, cx| {
        s.find(cx, "files-pane-right").is_none()
    });
    assert_eq!(shell.tabs(cx).left.tabs, v(&["c.txt"]));
}

#[gpui::test]
fn the_split_button_copies_the_active_file_into_a_right_pane(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let (db, _) = project(tmp.path());
    let shell = open(cx, &db, tmp.path(), None);
    shell.on_tab(cx);
    shell.open_tab(cx, "a.txt");
    shell.click(cx, "files-split");
    shell.wait(cx, "the right pane", |s, cx| {
        s.find(cx, "file-tab-right-a.txt").is_some()
    });
    // One document, though two tabs show it: both panes paint it.
    assert_eq!(shell.tabs(cx).right, Some(pane(&["a.txt"], Some("a.txt"))));
    assert!(shell.find(cx, "file-view-alt").is_some());
}

#[gpui::test]
fn the_tabs_survive_leaving_the_files_tab_and_returning(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let (db, _) = project(tmp.path());
    let shell = open(cx, &db, tmp.path(), None);
    shell.on_tab(cx);
    shell.open_tab(cx, "a.txt");
    shell.click_with(
        cx,
        "file-row-b.txt",
        Modifiers {
            platform: true,
            ..Modifiers::none()
        },
    );
    shell.wait(cx, "the right pane", |s, cx| {
        s.find(cx, "file-tab-right-b.txt").is_some()
    });
    let before = shell.tabs(cx);

    shell.click(cx, "project-tab-board");
    shell.wait(cx, "the board", |s, cx| {
        s.find(cx, "files-pane-left").is_none()
    });
    shell.click(cx, "project-tab-files");
    shell.wait(cx, "the tabs again", |s, cx| {
        s.find(cx, "file-tab-a.txt").is_some() && s.find(cx, "file-tab-right-b.txt").is_some()
    });
    assert_eq!(shell.tabs(cx), before);
}

#[gpui::test]
fn the_tabs_are_restored_from_the_layout(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let (db, _) = project(tmp.path());
    let stored = json!({"1": {
        "left": {"tabs": ["a.txt", "b.txt"], "active": "b.txt"},
        "right": {"tabs": ["c.txt"], "active": "c.txt"},
        "focused": "left",
        "ratio": 0.4,
    }});
    let shell = open(cx, &db, tmp.path(), Some(stored));
    shell.on_tab(cx);
    shell.wait(cx, "the restored tabs", |s, cx| {
        s.find(cx, "file-tab-a.txt").is_some()
            && s.find(cx, "file-tab-b.txt").is_some()
            && s.find(cx, "file-tab-right-c.txt").is_some()
    });
    let s = shell.tabs(cx);
    assert_eq!(s.left, pane(&["a.txt", "b.txt"], Some("b.txt")));
    assert_eq!(s.right, Some(pane(&["c.txt"], Some("c.txt"))));
    assert_eq!(s.ratio, 0.4);
    // Every restored file is read: the focused one shows its text.
    shell.wait(cx, "the active file read", |s, cx| {
        s.main.read_with(cx, |m, _| {
            m.files().open_text(1).as_deref() == Some("bravo")
        })
    });
}

#[gpui::test]
fn cmd_w_and_ctrl_tab_act_on_the_focused_panes_tabs(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let (db, _) = project(tmp.path());
    let shell = open(cx, &db, tmp.path(), None);
    shell.on_tab(cx);
    for path in ["a.txt", "b.txt", "c.txt"] {
        shell.open_tab(cx, path);
    }
    shell.focus_editor(cx);
    let keys = |cx: &mut TestAppContext, k: &str| {
        shell.visual(cx).simulate_keystrokes(k);
        cx.run_until_parked();
    };
    keys(cx, "ctrl-tab");
    assert_eq!(shell.tabs(cx).left.active.as_deref(), Some("a.txt"));
    keys(cx, "ctrl-shift-tab");
    assert_eq!(shell.tabs(cx).left.active.as_deref(), Some("c.txt"));
    keys(cx, "cmd-w");
    shell.wait(cx, "c.txt closed", |s, cx| {
        s.find(cx, "file-tab-c.txt").is_none()
    });
    assert_eq!(shell.tabs(cx).left.tabs, v(&["a.txt", "b.txt"]));
    assert_eq!(shell.tabs(cx).left.active.as_deref(), Some("b.txt"));
}

#[gpui::test]
fn the_tab_menu_closes_others_and_disables_what_would_do_nothing(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let (db, _) = project(tmp.path());
    let shell = open(cx, &db, tmp.path(), None);
    shell.on_tab(cx);
    for path in ["a.txt", "b.txt", "c.txt"] {
        shell.open_tab(cx, path);
    }
    shell.right_click(cx, "file-tab-c.txt");
    shell.wait(cx, "the menu", |s, cx| {
        s.find(cx, "file-tab-menu-others").is_some()
    });
    // Nothing is right of the last tab: that item is not a button.
    let right = shell.find(cx, "file-tab-menu-right").unwrap();
    shell
        .visual(cx)
        .simulate_click(right.center(), Modifiers::none());
    cx.run_until_parked();
    assert_eq!(shell.tabs(cx).left.tabs.len(), 3);

    shell.click(cx, "file-tab-menu-others");
    shell.wait(cx, "only c.txt left", |s, cx| {
        s.find(cx, "file-tab-a.txt").is_none() && s.find(cx, "file-tab-menu").is_none()
    });
    assert_eq!(shell.tabs(cx).left.tabs, v(&["c.txt"]));
}

#[gpui::test]
fn unsplit_over_a_dirty_file_asks_and_discard_finishes_the_fold(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let (db, folder) = project(tmp.path());
    let shell = open(cx, &db, tmp.path(), None);
    shell.on_tab(cx);
    shell.open_tab(cx, "a.txt");
    shell.focus_editor(cx);
    shell.visual(cx).simulate_input("draft ");
    cx.run_until_parked();
    shell.wait(cx, "a.txt dirty", |s, cx| {
        s.main.read_with(cx, |m, _| m.file_dirty(1))
    });
    // b.txt beside it; the Unsplit button (in the right strip) keeps the
    // right pane, so the left one, holding the dirty a.txt, goes.
    shell.click_with(
        cx,
        "file-row-b.txt",
        Modifiers {
            platform: true,
            ..Modifiers::none()
        },
    );
    shell.wait(cx, "the right pane", |s, cx| {
        s.find(cx, "files-unsplit").is_some()
    });
    shell.click(cx, "files-unsplit");
    shell.wait(cx, "the guard", |s, cx| s.find(cx, "file-guard").is_some());
    assert!(shell.tabs(cx).right.is_some(), "folded before the answer");

    shell.click(cx, "file-guard-keep");
    shell.wait(cx, "the guard to go", |s, cx| {
        s.find(cx, "file-guard").is_none()
    });
    assert!(shell.tabs(cx).right.is_some());

    shell.click(cx, "files-unsplit");
    shell.wait(cx, "the guard", |s, cx| s.find(cx, "file-guard").is_some());
    shell.click(cx, "file-guard-discard");
    shell.wait(cx, "the split gone", |s, cx| {
        s.find(cx, "files-pane-right").is_none()
    });
    assert_eq!(shell.tabs(cx).left.tabs, v(&["b.txt"]));
    assert!(
        !shell
            .main
            .read_with(cx, |m, _| m.files().has_doc(1, "a.txt"))
    );
    assert_eq!(
        std::fs::read_to_string(folder.join("a.txt")).unwrap(),
        "alpha\n"
    );
}
