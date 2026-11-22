//! Headless (GPUI TestPlatform) checks of the Files tab's Cmd-P quick open
//! and Cmd-Shift-F project search (task 2924): the box ranks the project's
//! files and lists recent ones first, a pick opens the file; the panel finds
//! the hits, a hit opens its file with the caret on its line; and the ported
//! `quickOpen.ts` / `fileSearch.ts` rules.

mod common;

use gpui::{
    AppContext as _, Bounds, Entity, Modifiers, Pixels, TestAppContext, VisualTestContext,
    WindowHandle,
};
use gpui_component::Root;
use naru::core::files::SearchOptions;
use naru::core::{ProjectFileSearch, Store};
use naru_desktop::Main;
use naru_desktop::data::Data;
use naru_desktop::files::quick_open::{
    empty_query_paths, load_recent, match_tier, rank_paths, record_recent, save_recent,
};
use naru_desktop::files::search::{
    MAX_SEARCH_QUERY, ResultRow, search_request_query, search_summary, snippet_segments,
};
use naru_desktop::layout::Layout;
use std::collections::BTreeMap;
use std::path::Path;
use std::time::{Duration, Instant};

fn v(paths: &[&str]) -> Vec<String> {
    paths.iter().map(|s| s.to_string()).collect()
}

// ---- quickOpen.ts, ported ----

#[test]
fn match_tier_orders_exact_name_prefix_name_subsequence_path_subsequence() {
    assert_eq!(match_tier("api.ts", "frontend/src/api.ts"), Some(0));
    assert_eq!(match_tier("api", "frontend/src/api.ts"), Some(1));
    assert_eq!(match_tier("ats", "frontend/src/api.ts"), Some(2));
    assert_eq!(match_tier("srcapi", "frontend/src/api.ts"), Some(3));
    assert_eq!(match_tier("zzz", "frontend/src/api.ts"), None);
}

#[test]
fn match_tier_is_case_insensitive_unless_the_query_has_an_uppercase_letter() {
    assert_eq!(match_tier("filesview", "src/FilesView.tsx"), Some(1));
    assert_eq!(match_tier("FilesView", "src/FilesView.tsx"), Some(1));
    assert_eq!(match_tier("FilesVIEW", "src/FilesView.tsx"), None);
    assert_eq!(match_tier("Readme", "README.md"), None);
}

#[test]
fn match_tier_ignores_whitespace_and_matches_nothing_for_an_empty_query() {
    assert_eq!(match_tier("src api", "src/api.rs"), Some(3));
    assert_eq!(match_tier("", "a.ts"), None);
    assert_eq!(match_tier("   ", "a.ts"), None);
}

#[test]
fn rank_paths_by_tier_then_shorter_path_then_string_order() {
    let paths = v(&[
        "docs/api-notes.md",
        "src/core/api.rs",
        "frontend/src/api.ts",
        "src/api.rs",
        "lib/xapix.ts",
        "a/p/i/z.md",
        "nothing.txt",
    ]);
    assert_eq!(
        rank_paths("api", &paths, 100),
        v(&[
            "src/api.rs",
            "src/core/api.rs",
            "docs/api-notes.md",
            "frontend/src/api.ts",
            "lib/xapix.ts",
            "a/p/i/z.md",
        ])
    );
}

#[test]
fn rank_paths_puts_an_exact_file_name_above_every_prefix_match() {
    assert_eq!(
        rank_paths(
            "mod.rs",
            &v(&["src/modules.rs", "src/core/deep/mod.rs"]),
            100
        ),
        v(&["src/core/deep/mod.rs", "src/modules.rs"])
    );
    assert_eq!(
        rank_paths("mod", &v(&["src/core/deep/mod", "mod.rs"]), 100),
        v(&["src/core/deep/mod", "mod.rs"])
    );
}

#[test]
fn rank_paths_breaks_equal_length_ties_alphabetically_and_honours_the_limit() {
    assert_eq!(
        rank_paths("a", &v(&["b/a.ts", "a/a.ts", "c/a.ts"]), 2),
        v(&["a/a.ts", "b/a.ts"])
    );
    assert!(rank_paths("", &v(&["a.ts"]), 100).is_empty());
}

#[test]
fn record_recent_moves_a_path_to_the_front_capped() {
    assert_eq!(
        record_recent(&v(&["a", "b", "c"]), "b", 20),
        v(&["b", "a", "c"])
    );
    assert_eq!(record_recent(&v(&["a", "b"]), "z", 2), v(&["z", "a"]));
}

#[test]
fn empty_query_paths_lists_recent_then_open_then_the_rest() {
    let paths = v(&["README.md", "src/a.ts", "src/b.ts", "src/c.ts"]);
    assert_eq!(
        empty_query_paths(
            &paths,
            false,
            &v(&["src/c.ts", "src/b.ts"]),
            &v(&["src/b.ts", "src/a.ts"]),
            100
        ),
        v(&["src/b.ts", "src/a.ts", "src/c.ts", "README.md"])
    );
    // A remembered path a complete listing no longer holds drops, unless open.
    let mut want = v(&["gone/open.ts"]);
    want.extend(paths.clone());
    assert_eq!(
        empty_query_paths(
            &paths,
            false,
            &v(&["gone/open.ts"]),
            &v(&["gone/x.ts", "gone/open.ts"]),
            100
        ),
        want
    );
    // A truncated listing keeps every remembered path.
    assert_eq!(
        empty_query_paths(&paths, true, &[], &v(&["beyond/cap.ts"]), 2),
        v(&["beyond/cap.ts", "README.md"])
    );
}

#[test]
fn recent_files_round_trip_per_project_and_survive_garbage() {
    let mut panels = BTreeMap::new();
    assert!(save_recent(&mut panels, 1, &v(&["a.ts"])));
    assert!(save_recent(&mut panels, 2, &v(&["b.ts"])));
    assert!(!save_recent(&mut panels, 2, &v(&["b.ts"])));
    assert_eq!(load_recent(&panels, 1), v(&["a.ts"]));
    assert_eq!(load_recent(&panels, 2), v(&["b.ts"]));
    panels.insert("files-recent-files".into(), serde_json::json!("garbage"));
    assert!(load_recent(&panels, 1).is_empty());
    assert!(save_recent(&mut panels, 3, &v(&["c.ts"])));
    assert_eq!(load_recent(&panels, 3), v(&["c.ts"]));
    panels.insert(
        "files-recent-files".into(),
        serde_json::json!({ "1": [1, "x.ts"] }),
    );
    assert_eq!(load_recent(&panels, 1), v(&["x.ts"]));
}

// ---- fileSearch.ts, ported ----

#[test]
fn search_request_query_refuses_only_empty_and_clamps_long() {
    assert_eq!(search_request_query("needle").as_deref(), Some("needle"));
    assert_eq!(search_request_query(""), None);
    assert_eq!(search_request_query("  ").as_deref(), Some("  "));
    assert_eq!(search_request_query(" else {").as_deref(), Some(" else {"));
    let long = "x".repeat(MAX_SEARCH_QUERY + 50);
    assert_eq!(
        search_request_query(&long).unwrap().chars().count(),
        MAX_SEARCH_QUERY
    );
}

fn result(files: &[(&str, &[u32], bool)], total: u32, truncated: bool) -> ProjectFileSearch {
    let files: Vec<_> = files
        .iter()
        .map(|(path, lines, t)| {
            serde_json::json!({
                "path": path, "language": null, "truncated": t,
                "matches": lines.iter().map(|l| serde_json::json!({"line": l, "text": "x"})).collect::<Vec<_>>(),
            })
        })
        .collect();
    serde_json::from_value(serde_json::json!({
        "files": files, "total_matches": total, "truncated": truncated,
    }))
    .unwrap()
}

#[test]
fn search_summary_words_the_result() {
    assert_eq!(search_summary(None), "");
    assert_eq!(search_summary(Some(&result(&[], 0, false))), "No results");
    assert_eq!(
        search_summary(Some(&result(&[("a.rs", &[1], false)], 1, false))),
        "1 result in 1 file"
    );
    assert_eq!(
        search_summary(Some(&result(
            &[("a.rs", &[1, 2], false), ("b.rs", &[3], false)],
            3,
            false
        ))),
        "3 results in 2 files"
    );
    assert_eq!(
        search_summary(Some(&result(&[("a.rs", &[1, 2], true)], 2, true))),
        "2+ results in 1+ file"
    );
}

#[test]
fn snippet_segments_cut_plain_and_matched_runs() {
    let plain = SearchOptions::default();
    let seg = |t: &str, on| (t.to_string(), on);
    assert_eq!(
        snippet_segments("let needle = 1", "needle", plain),
        vec![seg("let ", false), seg("needle", true), seg(" = 1", false)]
    );
    let case = SearchOptions {
        case_sensitive: true,
        whole_word: false,
    };
    assert_eq!(
        snippet_segments("Needle needles", "needle", case),
        vec![seg("Needle ", false), seg("needle", true), seg("s", false)]
    );
    let word = SearchOptions {
        case_sensitive: false,
        whole_word: true,
    };
    assert_eq!(
        snippet_segments("needles needle", "needle", word),
        vec![seg("needles ", false), seg("needle", true)]
    );
    assert_eq!(
        snippet_segments("…eedle = 1", "needle", plain),
        vec![seg("…eedle = 1", false)]
    );
}

// ---- the live screen, headless ----

fn fixture(root: &Path) {
    std::fs::create_dir_all(root.join("docs")).unwrap();
    std::fs::create_dir_all(root.join("sub")).unwrap();
    std::fs::write(root.join("zebra.txt"), "stripes\n").unwrap();
    std::fs::write(root.join("docs/zebra-notes.md"), "notes\n").unwrap();
    std::fs::write(root.join("docs/the-zeb.txt"), "zeb\n").unwrap();
    std::fs::write(root.join("a.txt"), "one\nhere OKAPI-1 is\nthree\n").unwrap();
    std::fs::write(root.join("sub/b.md"), "x\ny\nand OKAPI-1\n").unwrap();
}

struct Shell {
    window: WindowHandle<Root>,
    main: Entity<Main>,
}

impl Shell {
    fn start(cx: &mut TestAppContext) -> (tempfile::TempDir, Shell) {
        let tmp = tempfile::tempdir().unwrap();
        let (db, folder) = (tmp.path().join("naru.db"), tmp.path().join("proj"));
        fixture(&folder);
        let mut store = Store::open(&db).unwrap();
        store
            .create_project("Alpha", None, None, Some(folder.to_str().unwrap()), None)
            .unwrap();
        cx.executor().allow_parking();
        let layout = tmp.path().join("layout.json");
        Layout {
            screen: "projects/1".into(),
            ..Layout::default()
        }
        .save(&layout)
        .unwrap();
        let (window, main) = cx.update(|cx| {
            gpui_component::init(cx);
            common::open_main(cx, Data::open(db.to_path_buf()), layout)
                .expect("open the main window")
        });
        let shell = Shell { window, main };
        shell.wait(cx, "the tab row", |s, cx| {
            s.find(cx, "project-tab-files").is_some()
        });
        shell.click(cx, "project-tab-files");
        shell.wait(cx, "the root rows", |s, cx| {
            s.find(cx, "file-row-zebra.txt").is_some()
        });
        (tmp, shell)
    }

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

    fn keys(&self, cx: &mut TestAppContext, keys: &str) {
        self.visual(cx).simulate_keystrokes(keys);
        cx.run_until_parked();
    }

    fn type_text(&self, cx: &mut TestAppContext, text: &str) {
        self.visual(cx).simulate_input(text);
        cx.run_until_parked();
    }

    fn results(&self, cx: &mut TestAppContext) -> Vec<String> {
        self.main.read_with(cx, |m, _| m.quick_open_results())
    }

    fn selected(&self, cx: &mut TestAppContext) -> Option<String> {
        self.main
            .read_with(cx, |m, _| m.files().selected(1).map(String::from))
    }

    fn caret(&self, cx: &mut TestAppContext) -> Option<String> {
        self.main.read_with(cx, |m, cx| m.file_caret(1, cx))
    }
}

#[gpui::test]
fn cmd_p_ranks_files_lists_recent_first_and_opens_a_pick(cx: &mut TestAppContext) {
    let (_tmp, shell) = Shell::start(cx);
    // Something looked at before: it heads the empty box.
    shell.click(cx, "file-row-a.txt");
    shell.wait(cx, "a.txt open", |s, cx| {
        s.selected(cx).as_deref() == Some("a.txt")
    });

    shell.keys(cx, "cmd-p");
    shell.wait(cx, "the listing", |s, cx| {
        s.main.read_with(cx, |m, _| m.quick_open_listed())
            && s.find(cx, "files-quick-open").is_some()
    });
    assert_eq!(shell.results(cx).first().map(String::as_str), Some("a.txt"));

    shell.type_text(cx, "zeb");
    assert_eq!(
        shell.results(cx),
        v(&["zebra.txt", "docs/zebra-notes.md", "docs/the-zeb.txt"])
    );
    assert_eq!(shell.results(cx)[0], "zebra.txt");
    assert!(shell.find(cx, "quick-open-row-0").is_some());

    // Down then Enter opens the second; the box goes.
    let second = shell.results(cx)[1].clone();
    shell.keys(cx, "down");
    shell.keys(cx, "enter");
    shell.wait(cx, "the pick to open", |s, cx| {
        s.selected(cx).as_deref() == Some(second.as_str())
            && s.find(cx, "files-quick-open").is_none()
    });

    // Escape closes without opening anything.
    shell.keys(cx, "cmd-p");
    shell.wait(cx, "the box again", |s, cx| {
        s.find(cx, "files-quick-open").is_some()
    });
    // The last opened file now heads the empty box.
    assert_eq!(shell.results(cx)[0], second);
    shell.keys(cx, "escape");
    shell.wait(cx, "the box to close", |s, cx| {
        s.find(cx, "files-quick-open").is_none()
    });
    assert_eq!(shell.selected(cx).as_deref(), Some(second.as_str()));
}

#[gpui::test]
fn cmd_shift_f_finds_the_hits_and_a_hit_opens_at_its_line(cx: &mut TestAppContext) {
    let (_tmp, shell) = Shell::start(cx);
    // The Files keys dispatch from the screen's focus: open a file first.
    shell.click(cx, "file-row-zebra.txt");
    shell.wait(cx, "zebra.txt open", |s, cx| s.caret(cx).is_some());
    shell.keys(cx, "cmd-shift-f");
    shell.wait(cx, "the panel", |s, cx| {
        s.find(cx, "files-search").is_some()
    });
    assert_eq!(
        shell
            .main
            .read_with(cx, |m, _| m.search_label(1))
            .as_deref(),
        Some("Press Enter to search")
    );
    shell.type_text(cx, "OKAPI-1");
    shell.keys(cx, "enter");
    shell.wait(cx, "the results", |s, cx| {
        s.main.read_with(cx, |m, _| m.search_label(1)).as_deref() == Some("2 results in 2 files")
    });
    let hits: Vec<(String, u32)> = shell
        .main
        .read_with(cx, |m, _| m.search_rows(1))
        .into_iter()
        .filter_map(|r| match r {
            ResultRow::Hit { path, line, .. } => Some((path, line)),
            _ => None,
        })
        .collect();
    assert_eq!(hits, vec![("a.txt".into(), 2), ("sub/b.md".into(), 3)]);
    shell.wait(cx, "the hit rows", |s, cx| {
        s.find(cx, "file-search-hit-sub/b.md-0").is_some()
    });

    shell.click(cx, "file-search-hit-sub/b.md-0");
    shell.wait(cx, "b.md open at line 3", |s, cx| {
        s.selected(cx).as_deref() == Some("sub/b.md") && s.caret(cx).as_deref() == Some("3:1")
    });

    // Match case on a lowercase query finds none.
    shell.click(cx, "files-search-case");
    shell.keys(cx, "cmd-a");
    shell.type_text(cx, "okapi-1");
    shell.keys(cx, "enter");
    shell.wait(cx, "no results", |s, cx| {
        s.main.read_with(cx, |m, _| m.search_label(1)).as_deref() == Some("No results")
    });

    // Escape closes the panel; the tree is back.
    shell.keys(cx, "escape");
    shell.wait(cx, "the panel to close", |s, cx| {
        s.find(cx, "files-search").is_none() && s.find(cx, "file-row-zebra.txt").is_some()
    });
    assert!(!shell.main.read_with(cx, |m, _| m.search_open(1)));
}

#[gpui::test]
fn the_tree_head_buttons_open_go_to_file_and_toggle_the_search(cx: &mut TestAppContext) {
    let (_tmp, shell) = Shell::start(cx);
    // ⇢ opens the Cmd-P box, with nothing opened first.
    shell.click(cx, "files-tree-quick-open");
    shell.wait(cx, "the box", |s, cx| {
        s.main.read_with(cx, |m, _| m.quick_open_listed())
            && s.find(cx, "files-quick-open").is_some()
    });
    shell.keys(cx, "escape");
    shell.wait(cx, "the box to close", |s, cx| {
        s.find(cx, "files-quick-open").is_none()
    });

    // ⌕ opens the panel in the tree's place, and a second press closes it.
    shell.click(cx, "files-tree-search");
    shell.wait(cx, "the panel", |s, cx| {
        s.find(cx, "files-search").is_some() && s.find(cx, "file-row-zebra.txt").is_none()
    });
    assert!(shell.main.read_with(cx, |m, _| m.search_open(1)));
    shell.click(cx, "files-tree-search");
    shell.wait(cx, "the panel to close", |s, cx| {
        s.find(cx, "files-search").is_none() && s.find(cx, "file-row-zebra.txt").is_some()
    });
    assert!(!shell.main.read_with(cx, |m, _| m.search_open(1)));
}
