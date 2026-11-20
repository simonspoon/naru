//! Headless (GPUI TestPlatform) checks of the project's Files tab (task
//! 2919): the tree's root rows equal `core::files::tree_level`, an expand
//! shows the directory's children, a click on a file shows its text, the
//! binary / too-large / not-UTF-8 notices, the open file and the expanded
//! directories surviving a tab switch, the width drag and its stored value,
//! and the ported width and limit rules. Elements are found by the ids the
//! live check reads from the accessibility tree.

use gpui::{
    AppContext as _, Bounds, Entity, Modifiers, MouseButton, Pixels, TestAppContext,
    VisualTestContext, WindowHandle, point,
};
use gpui_component::Root;
use naru::core::Store;
use naru::core::files::tree_level;
use naru_desktop::Main;
use naru_desktop::data::Data;
use naru_desktop::files::tree::{
    DEFAULT_TREE_WIDTH, Level, MIN_TREE_WIDTH, NOT_UTF8_NOTICE, Row, clamp_tree_width,
    display_lines, limit_label, notice, rows, stored_tree_width, too_large_notice,
};
use naru_desktop::layout::Layout;
use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::time::{Duration, Instant};

struct Shell {
    window: WindowHandle<Root>,
    main: Entity<Main>,
}

/// Project 1 over `folder`; project 2 has no folder at all.
fn seed(db: &Path, folder: &Path) {
    let mut store = Store::open(db).unwrap();
    store
        .create_project("Alpha", None, None, Some(folder.to_str().unwrap()), None)
        .unwrap();
    store
        .create_project("Bare", None, None, None, None)
        .unwrap();
}

/// A tree with a directory holding a directory, files, an excluded directory
/// and one file each of the three notice kinds.
fn fixture(root: &Path) {
    std::fs::create_dir_all(root.join("src/deep")).unwrap();
    std::fs::create_dir_all(root.join("node_modules/x")).unwrap();
    std::fs::create_dir_all(root.join("empty")).unwrap();
    std::fs::write(root.join("README.md"), "first line\nsecond\n").unwrap();
    std::fs::write(root.join("src/main.rs"), "fn main() {}\n").unwrap();
    std::fs::write(root.join("src/deep/leaf.txt"), "leaf\n").unwrap();
    std::fs::write(root.join("blob.dat"), [0u8, 1, 2, 0, 255]).unwrap();
    std::fs::write(root.join("latin.txt"), [b'a', 0xE9, b'b']).unwrap();
    let big = vec![b'x'; naru::core::files::FILE_EDIT_CAP + 10];
    std::fs::write(root.join("big.txt"), big).unwrap();
}

fn open(cx: &mut TestAppContext, db: &Path, dir: &Path, screen: &str) -> Shell {
    cx.executor().allow_parking();
    let layout = dir.join("layout.json");
    Layout {
        screen: screen.into(),
        ..Layout::default()
    }
    .save(&layout)
    .unwrap();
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
        // Selectors are `&'static str`; a test leaks a few bytes.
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

    /// Opens project 1's Files tab and waits for its root rows.
    fn on_tab(&self, cx: &mut TestAppContext) {
        self.wait(cx, "the tab row", |s, cx| {
            s.find(cx, "project-tab-files").is_some()
        });
        self.click(cx, "project-tab-files");
        self.wait(cx, "the root rows", |s, cx| {
            s.find(cx, "file-row-README.md").is_some()
        });
    }

    fn text(&self, cx: &mut TestAppContext) -> Option<String> {
        self.main.read_with(cx, |m, _| m.files().open_text(1))
    }

    fn open_file(&self, cx: &mut TestAppContext, path: &str) {
        self.click(cx, &format!("file-row-{path}"));
        self.wait(cx, "the file view", |s, cx| {
            s.main
                .read_with(cx, |m, _| m.files().selected(1) == Some(path))
                // A markdown file opens as its preview (task 2926).
                && (s.find(cx, "file-view").is_some() || s.find(cx, "file-markdown").is_some())
        });
    }
}

/// The ids of the `file-row-*` rows on screen out of `candidates`, top to bottom.
fn on_screen(shell: &Shell, cx: &mut TestAppContext, candidates: &[String]) -> Vec<String> {
    let mut at: Vec<(Pixels, String)> = candidates
        .iter()
        .filter_map(|p| {
            shell
                .find(cx, &format!("file-row-{p}"))
                .map(|b| (b.origin.y, p.clone()))
        })
        .collect();
    at.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
    at.into_iter().map(|(_, p)| p).collect()
}

fn listing(root: &Path, rel: &str) -> Vec<String> {
    let (entries, _) = tree_level(root.to_str().unwrap(), rel).unwrap();
    entries.into_iter().map(|e| e.path).collect()
}

#[gpui::test]
fn the_root_rows_are_tree_levels_and_an_expand_shows_the_children(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let (db, folder) = (tmp.path().join("naru.db"), tmp.path().join("proj"));
    fixture(&folder);
    seed(&db, &folder);
    let shell = open(cx, &db, tmp.path(), "projects/1");
    shell.on_tab(cx);

    let root = listing(&folder, "");
    assert!(
        !root.iter().any(|p| p == "node_modules"),
        "excluded dir listed"
    );
    assert_eq!(on_screen(&shell, cx, &root), root);
    assert!(shell.find(cx, "file-row-node_modules").is_none());
    assert!(shell.find(cx, "file-row-src/main.rs").is_none());

    shell.click(cx, "file-row-src");
    shell.wait(cx, "src's children", |s, cx| {
        s.find(cx, "file-row-src/main.rs").is_some()
    });
    let kids = listing(&folder, "src");
    assert_eq!(on_screen(&shell, cx, &kids), kids);
    assert!(
        shell
            .main
            .read_with(cx, |m, _| m.files().is_expanded(1, "src"))
    );
    // A second level, and a collapse hides it again.
    shell.click(cx, "file-row-src/deep");
    shell.wait(cx, "deep's children", |s, cx| {
        s.find(cx, "file-row-src/deep/leaf.txt").is_some()
    });
    shell.click(cx, "file-row-src");
    shell.wait(cx, "src to fold", |s, cx| {
        s.find(cx, "file-row-src/main.rs").is_none()
    });
}

#[gpui::test]
fn a_clicked_file_shows_its_text_and_the_notices_say_why_not(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let (db, folder) = (tmp.path().join("naru.db"), tmp.path().join("proj"));
    fixture(&folder);
    seed(&db, &folder);
    let shell = open(cx, &db, tmp.path(), "projects/1");
    shell.on_tab(cx);
    assert!(shell.find(cx, "file-view-empty").is_some());

    shell.open_file(cx, "README.md");
    shell.wait(cx, "the text", |s, cx| s.text(cx).is_some());
    assert_eq!(shell.text(cx).as_deref(), Some("first line\nsecond"));
    assert!(shell.find(cx, "file-view-notice").is_none());

    shell.open_file(cx, "blob.dat");
    shell.wait(cx, "the binary notice", |s, cx| {
        s.main
            .read_with(cx, |m, _| m.files().open_notice(1))
            .is_some()
    });
    assert_eq!(
        shell
            .main
            .read_with(cx, |m, _| m.files().open_notice(1))
            .as_deref(),
        Some("Binary file — cannot display.")
    );
    assert!(shell.find(cx, "file-view-notice").is_some());

    shell.open_file(cx, "big.txt");
    shell.wait(cx, "the too-large notice", |s, cx| {
        s.main
            .read_with(cx, |m, _| m.files().open_notice(1))
            .is_some_and(|n| n.starts_with("Too large to edit here (5 MB limit)."))
    });

    shell.open_file(cx, "latin.txt");
    shell.wait(cx, "the not-UTF-8 notice", |s, cx| {
        s.main
            .read_with(cx, |m, _| m.files().open_notice(1))
            .as_deref()
            == Some(NOT_UTF8_NOTICE)
    });
}

#[gpui::test]
fn the_open_file_and_the_expanded_directories_survive_a_tab_switch(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let (db, folder) = (tmp.path().join("naru.db"), tmp.path().join("proj"));
    fixture(&folder);
    seed(&db, &folder);
    let shell = open(cx, &db, tmp.path(), "projects/1");
    shell.on_tab(cx);
    shell.click(cx, "file-row-src");
    shell.wait(cx, "src's children", |s, cx| {
        s.find(cx, "file-row-src/main.rs").is_some()
    });
    shell.open_file(cx, "src/main.rs");
    shell.wait(cx, "the text", |s, cx| s.text(cx).is_some());

    shell.click(cx, "project-tab-board");
    shell.wait(cx, "the board", |s, cx| {
        s.find(cx, "board").is_some() && s.find(cx, "files-screen").is_none()
    });
    shell.click(cx, "project-tab-files");
    shell.wait(cx, "the tree and the file again", |s, cx| {
        s.find(cx, "file-row-src/main.rs").is_some() && s.find(cx, "file-view").is_some()
    });
    assert_eq!(
        shell
            .main
            .read_with(cx, |m, _| m.files().selected(1).map(String::from)),
        Some("src/main.rs".to_string())
    );
    assert_eq!(shell.text(cx).as_deref(), Some("fn main() {}"));
}

#[gpui::test]
fn a_project_without_a_folder_says_so(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let (db, folder) = (tmp.path().join("naru.db"), tmp.path().join("proj"));
    fixture(&folder);
    seed(&db, &folder);
    let shell = open(cx, &db, tmp.path(), "projects/2/files");
    shell.wait(cx, "the empty state", |s, cx| {
        s.find(cx, "files-empty").is_some()
    });
    assert!(shell.find(cx, "files-tree").is_none());
}

#[gpui::test]
fn a_dead_folder_says_so(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    seed(&db, &tmp.path().join("gone"));
    let shell = open(cx, &db, tmp.path(), "projects/1/files");
    shell.wait(cx, "the empty state", |s, cx| {
        s.find(cx, "files-empty").is_some()
    });
}

#[gpui::test]
fn dragging_the_edge_resizes_the_tree_and_the_width_is_kept(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let (db, folder) = (tmp.path().join("naru.db"), tmp.path().join("proj"));
    fixture(&folder);
    seed(&db, &folder);
    let shell = open(cx, &db, tmp.path(), "projects/1");
    shell.on_tab(cx);
    assert_eq!(
        shell.main.read_with(cx, |m, _| m.files().width()),
        DEFAULT_TREE_WIDTH
    );

    let from = shell.find(cx, "files-tree-resize").unwrap().center();
    let mut v = shell.visual(cx);
    v.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    v.simulate_mouse_move(
        point(from.x + gpui::px(60.), from.y),
        Some(MouseButton::Left),
        Modifiers::none(),
    );
    v.simulate_mouse_up(
        point(from.x + gpui::px(60.), from.y),
        MouseButton::Left,
        Modifiers::none(),
    );
    let width = shell.main.read_with(cx, |m, _| m.files().width());
    assert_eq!(width, DEFAULT_TREE_WIDTH + 60.);
    let saved = Layout::load(&tmp.path().join("layout.json"));
    assert_eq!(
        saved
            .panels
            .get("files-tree-width")
            .and_then(|w| w.as_f64()),
        Some(f64::from(width))
    );
}

#[test]
fn the_width_is_clamped_to_the_floor_and_the_room() {
    assert_eq!(clamp_tree_width(300., 800.), 300.);
    assert_eq!(clamp_tree_width(100., 800.), MIN_TREE_WIDTH);
    assert_eq!(clamp_tree_width(900., 800.), 800.);
    // No room to grow: the floor wins, never a max below the min.
    assert_eq!(clamp_tree_width(500., 100.), MIN_TREE_WIDTH);
    assert_eq!(clamp_tree_width(f32::NAN, 800.), DEFAULT_TREE_WIDTH);
    assert_eq!(clamp_tree_width(f32::INFINITY, 800.), DEFAULT_TREE_WIDTH);
}

#[test]
fn a_stored_width_is_kept_unless_it_is_missing_or_below_the_floor() {
    use serde_json::json;
    assert_eq!(stored_tree_width(None), DEFAULT_TREE_WIDTH);
    assert_eq!(stored_tree_width(Some(&json!("wide"))), DEFAULT_TREE_WIDTH);
    assert_eq!(stored_tree_width(Some(&json!(159.))), DEFAULT_TREE_WIDTH);
    assert_eq!(stored_tree_width(Some(&json!(160))), 160.);
    assert_eq!(stored_tree_width(Some(&json!(2000.5))), 2000.5);
}

#[test]
fn limits_are_named_as_a_person_would() {
    assert_eq!(limit_label(5 * 1024 * 1024), "5 MB");
    assert_eq!(limit_label(8 * 1024 * 1024), "8 MB");
    assert_eq!(limit_label(2_621_440), "2.5 MB");
    assert_eq!(limit_label(256 * 1024), "256 KB");
    assert_eq!(limit_label(1024 * 1024), "1 MB");
    assert_eq!(
        too_large_notice(5 * 1024 * 1024),
        "Too large to edit here (5 MB limit). This is the start of the file, read-only; Download saves all of it."
    );
    assert!(NOT_UTF8_NOTICE.starts_with("Not UTF-8, so it cannot be edited here."));
}

#[test]
fn a_notice_is_binary_then_truncated_then_not_utf8() {
    let view = |is_binary, truncated, not_utf8| naru::core::FileContentView {
        path: "f".into(),
        is_binary,
        content: String::new(),
        truncated,
        language: None,
        edit_limit: 5 * 1024 * 1024,
        not_utf8,
    };
    assert_eq!(
        notice(&view(true, true, true)).unwrap(),
        "Binary file — cannot display."
    );
    assert!(
        notice(&view(false, true, true))
            .unwrap()
            .starts_with("Too large")
    );
    assert_eq!(
        notice(&view(false, false, true)).as_deref(),
        Some(NOT_UTF8_NOTICE)
    );
    assert_eq!(notice(&view(false, false, false)), None);
}

#[test]
fn lines_drop_the_final_newline_the_return_and_tabs() {
    assert_eq!(display_lines("a\nb\n"), ["a", "b"]);
    assert_eq!(display_lines("a\r\nb"), ["a", "b"]);
    assert_eq!(display_lines("\tx"), ["    x"]);
    assert_eq!(display_lines("a\n\nb\n"), ["a", "", "b"]);
    assert!(display_lines("").is_empty());
}

#[test]
fn rows_follow_the_expanded_directories_and_say_what_is_missing() {
    use naru::core::FileTreeEntry;
    let e = |path: &str, is_dir| FileTreeEntry {
        name: path.rsplit('/').next().unwrap().to_string(),
        path: path.to_string(),
        is_dir,
    };
    let loaded = |entries, truncated| Level::Loaded { entries, truncated };
    let mut levels = HashMap::new();
    levels.insert(
        String::new(),
        loaded(vec![e("d", true), e("f", false)], false),
    );
    let mut open = BTreeSet::new();
    let paths = |rows: &[Row]| -> Vec<String> {
        rows.iter()
            .map(|r| match r {
                Row::Entry { path, depth, .. } => format!("{depth}:{path}"),
                Row::Note { text, depth, .. } => format!("{depth}:{text}"),
            })
            .collect()
    };
    assert_eq!(paths(&rows(&levels, &open)), ["0:d", "0:f"]);
    open.insert("d".to_string());
    assert_eq!(paths(&rows(&levels, &open)), ["0:d", "1:Loading…", "0:f"]);
    levels.insert("d".into(), Level::Failed);
    assert_eq!(
        paths(&rows(&levels, &open)),
        ["0:d", "1:Failed to load.", "0:f"]
    );
    levels.insert("d".into(), loaded(vec![], false));
    assert_eq!(
        paths(&rows(&levels, &open)),
        ["0:d", "1:This folder is empty.", "0:f"]
    );
    levels.insert("d".into(), loaded(vec![e("d/x", false)], true));
    assert_eq!(
        paths(&rows(&levels, &open)),
        [
            "0:d",
            "1:d/x",
            "1:This folder is larger than what's shown here.",
            "0:f"
        ]
    );
    // An empty root is a row of its own.
    levels.insert(String::new(), loaded(vec![], false));
    assert_eq!(paths(&rows(&levels, &open)), ["0:This folder is empty."]);
}

#[test]
fn a_root_that_is_not_loaded_says_so_instead_of_a_blank_tree() {
    let text = |levels: &HashMap<String, Level>| match rows(levels, &BTreeSet::new()).as_slice() {
        [Row::Note { text, .. }] => *text,
        other => panic!("{other:?}"),
    };
    let mut levels = HashMap::new();
    assert_eq!(text(&levels), "Loading…");
    levels.insert(String::new(), Level::Loading);
    assert_eq!(text(&levels), "Loading…");
    levels.insert(String::new(), Level::Failed);
    assert_eq!(text(&levels), "Failed to load.");
}

#[gpui::test]
fn a_stored_width_wider_than_the_screen_leaves_the_view_its_room(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let (db, folder) = (tmp.path().join("naru.db"), tmp.path().join("proj"));
    fixture(&folder);
    seed(&db, &folder);
    // The layout file is read by `open`; add the stored width to it.
    let layout = tmp.path().join("layout.json");
    let mut saved = Layout {
        screen: "projects/1".into(),
        ..Layout::default()
    };
    saved.panels.insert("files-tree-width".into(), 5000.into());
    saved.save(&layout).unwrap();
    cx.executor().allow_parking();
    let (window, main) = cx.update(|cx| {
        gpui_component::init(cx);
        naru_desktop::open_main(cx, Data::open(db.clone()), layout).unwrap()
    });
    let shell = Shell { window, main };
    shell.on_tab(cx);
    shell.wait(cx, "the width to fit the screen", |s, cx| {
        let (Some(screen), Some(tree)) = (s.find(cx, "files-screen"), s.find(cx, "files-tree"))
        else {
            return false;
        };
        screen.size.width - tree.size.width >= gpui::px(320.)
    });
    let at = shell.find(cx, "file-view-empty").unwrap();
    let screen = shell.find(cx, "files-screen").unwrap();
    assert!(
        at.right() <= screen.right(),
        "the view sits past the screen"
    );
}
