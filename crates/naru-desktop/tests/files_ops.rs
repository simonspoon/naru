//! Headless (GPUI TestPlatform) checks of the Files tree's operations (task
//! 2923): new file and new folder from the header, rename / "Move to…" /
//! delete from a row's menu, a row dragged onto a folder, files dropped in
//! from the OS, the tabs following a rename and closing on a delete, and the
//! ported `newFile.ts` / `treeMove.ts` / `fileUpload.ts` rules. Elements are
//! found by the ids the live check reads from the accessibility tree.

use gpui::{
    AppContext as _, Bounds, Entity, ExternalPaths, FileDropEvent, Modifiers, MouseButton, Pixels,
    TestAppContext, VisualTestContext, WindowHandle, point, px,
};
use gpui_component::Root;
use naru::core::Store;
use naru_desktop::Main;
use naru_desktop::data::Data;
use naru_desktop::files::tree::Row;
use naru_desktop::files::tree_ops::{
    Action, Line, MoveDecision, delete_prompt, is_inside, lines, move_target, new_entry_path,
    normalize_dest_dir, rekey, rename_selection, summarize_uploads, upload_target_dir,
};
use naru_desktop::layout::Layout;
use std::path::Path;
use std::time::{Duration, Instant};

// ---- the ported rules -----------------------------------------------------

#[test]
fn new_entry_path_joins_one_trimmed_name_and_refuses_paths() {
    assert_eq!(new_entry_path("", " a.txt ", false), Ok("a.txt".into()));
    assert_eq!(new_entry_path("src", "x.rs", false), Ok("src/x.rs".into()));
    assert_eq!(new_entry_path("", ".env", false), Ok(".env".into()));
    assert_eq!(
        new_entry_path("", "  ", false),
        Err("Enter a file name.".into())
    );
    assert_eq!(
        new_entry_path("", "", true),
        Err("Enter a folder name.".into())
    );
    assert_eq!(
        new_entry_path("", "..", false),
        Err("A file cannot be named . or ..".into())
    );
    for bad in ["a/b", "a\\b", "a\0b"] {
        assert_eq!(
            new_entry_path("", bad, true),
            Err("Enter a single folder name, not a path.".into())
        );
    }
}

#[test]
fn move_target_is_a_noop_in_place_and_refuses_a_folder_into_itself() {
    assert_eq!(
        move_target("a.txt", "sub"),
        MoveDecision::Move("sub/a.txt".into())
    );
    assert_eq!(
        move_target("sub/a.txt", ""),
        MoveDecision::Move("a.txt".into())
    );
    assert_eq!(move_target("a.txt", ""), MoveDecision::Noop);
    assert_eq!(move_target("sub", "sub"), MoveDecision::Noop);
    assert_eq!(
        move_target("sub", "sub/deep"),
        MoveDecision::Refused("Cannot move a folder into itself.")
    );
    // A sibling sharing a prefix is not inside.
    assert_eq!(
        move_target("src", "src2"),
        MoveDecision::Move("src2/src".into())
    );
    assert_eq!(
        move_target("", "x"),
        MoveDecision::Refused("Cannot move the project root.")
    );
    assert!(is_inside("src/a", "src") && is_inside("src", "src") && !is_inside("src2", "src"));
}

#[test]
fn normalize_dest_dir_reads_blank_as_the_root_and_refuses_bad_parts() {
    assert_eq!(normalize_dest_dir(""), Ok(String::new()));
    assert_eq!(normalize_dest_dir(" / "), Ok(String::new()));
    assert_eq!(normalize_dest_dir("/a/b/"), Ok("a/b".into()));
    assert!(normalize_dest_dir("a//b").is_err());
    assert!(normalize_dest_dir("a/../b").is_err());
    assert!(normalize_dest_dir("a\\b").is_err());
}

#[test]
fn small_rules() {
    assert_eq!(upload_target_dir(None), "");
    assert_eq!(upload_target_dir(Some(("src", true))), "src");
    assert_eq!(upload_target_dir(Some(("src/a.rs", false))), "src");
    assert_eq!(upload_target_dir(Some(("a.rs", false))), "");
    assert_eq!(delete_prompt("a.txt", false), "Delete a.txt?");
    assert_eq!(
        delete_prompt("sub", true),
        "Delete sub and everything in it?"
    );
    assert_eq!(rename_selection("a.txt"), 0..1);
    assert_eq!(rename_selection(".env"), 0..4);
    assert_eq!(rename_selection("Makefile"), 0..8);
    assert_eq!(rekey("src/x/y", "src", "lib"), Some("lib/x/y".into()));
    assert_eq!(rekey("src2", "src", "lib"), None);
    let results = vec![
        ("a".to_string(), None),
        (
            "b".to_string(),
            Some("already exists and was not replaced.".to_string()),
        ),
    ];
    assert_eq!(
        summarize_uploads(&results, 1),
        (
            Some("Uploaded 1 file.".into()),
            vec![
                "b: already exists and was not replaced.".to_string(),
                "Folders cannot be dropped yet.".to_string()
            ]
        )
    );
    assert_eq!(summarize_uploads(&[], 0), (None, vec![]));
}

fn entry(path: &str, depth: usize, is_dir: bool) -> Row {
    Row::Entry {
        path: path.into(),
        name: path.rsplit('/').next().unwrap().into(),
        is_dir,
        depth,
        open: false,
    }
}

#[test]
fn lines_put_the_inline_rows_where_the_web_does() {
    let rows = vec![
        entry("sub", 0, true),
        entry("sub/x", 1, false),
        entry("a", 0, false),
    ];
    // A root create's naming row goes on top, its message under it.
    let create = Action::Create {
        parent: String::new(),
        folder: false,
    };
    let got = lines(rows.clone(), Some(&create), Some("no"));
    assert_eq!(got[0], Line::Create { depth: 0 });
    assert_eq!(
        got[1],
        Line::Error {
            depth: 0,
            text: "no".into()
        }
    );
    // A folder's naming row is its first child.
    let create = Action::Create {
        parent: "sub".into(),
        folder: true,
    };
    let got = lines(rows.clone(), Some(&create), None);
    assert_eq!(got[1], Line::Create { depth: 1 });
    // A delete's prompt sits under its entry.
    let delete = Action::Delete {
        path: "sub/x".into(),
        is_dir: false,
    };
    let got = lines(rows.clone(), Some(&delete), None);
    assert_eq!(
        got[2],
        Line::Confirm {
            depth: 1,
            prompt: "Delete x?".into()
        }
    );
    let mv = Action::Move {
        path: "a".into(),
        is_dir: false,
    };
    assert_eq!(
        *lines(rows.clone(), Some(&mv), None).last().unwrap(),
        Line::MoveTo { depth: 0 }
    );
    // With nothing open, a message goes on top.
    let got = lines(rows, None, Some("gone"));
    assert!(matches!(&got[0], Line::Error { text, .. } if text == "gone"));
}

// ---- the live tab, headless -------------------------------------------------

struct Shell {
    window: WindowHandle<Root>,
    main: Entity<Main>,
}

fn open(cx: &mut TestAppContext, db: &Path, dir: &Path) -> Shell {
    cx.executor().allow_parking();
    let layout = dir.join("layout.json");
    Layout {
        screen: "projects/1".into(),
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
        self.visual(cx)
            .debug_bounds(Box::leak(id.to_string().into_boxed_str()))
    }

    fn at(&self, cx: &mut TestAppContext, id: &str) -> gpui::Point<Pixels> {
        self.find(cx, id)
            .unwrap_or_else(|| panic!("no element {id}"))
            .center()
    }

    fn click(&self, cx: &mut TestAppContext, id: &str) {
        let at = self.at(cx, id);
        self.visual(cx).simulate_click(at, Modifiers::none());
        cx.run_until_parked();
    }

    fn right_click(&self, cx: &mut TestAppContext, id: &str) {
        let at = self.at(cx, id);
        let mut v = self.visual(cx);
        v.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
        v.simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
        cx.run_until_parked();
    }

    fn menu(&self, cx: &mut TestAppContext, row: &str, item: &str) {
        self.right_click(cx, &format!("file-row-{row}"));
        self.wait(cx, "the tree menu", |s, cx| s.find(cx, item).is_some());
        self.click(cx, item);
    }

    fn type_enter(&self, cx: &mut TestAppContext, text: &str) {
        self.visual(cx).simulate_input(text);
        cx.run_until_parked();
        self.visual(cx).simulate_keystrokes("enter");
        cx.run_until_parked();
    }

    fn row_shown(&self, cx: &mut TestAppContext, path: &str) -> bool {
        self.find(cx, &format!("file-row-{path}")).is_some()
    }

    fn on_tab(&self, cx: &mut TestAppContext) {
        self.wait(cx, "the tab row", |s, cx| {
            s.find(cx, "project-tab-files").is_some()
        });
        self.click(cx, "project-tab-files");
        self.wait(cx, "the root rows", |s, cx| s.row_shown(cx, "keep.txt"));
    }

    fn selected(&self, cx: &mut TestAppContext) -> Option<String> {
        self.main
            .read_with(cx, |m, _| m.files().selected(1).map(String::from))
    }
}

fn setup(cx: &mut TestAppContext) -> (tempfile::TempDir, std::path::PathBuf, Shell) {
    let tmp = tempfile::tempdir().unwrap();
    let (db, folder) = (tmp.path().join("naru.db"), tmp.path().join("proj"));
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("keep.txt"), "keep\n").unwrap();
    Store::open(&db)
        .unwrap()
        .create_project("Alpha", None, None, Some(folder.to_str().unwrap()), None)
        .unwrap();
    let shell = open(cx, &db, tmp.path());
    shell.on_tab(cx);
    (tmp, folder, shell)
}

#[gpui::test]
fn create_rename_move_delete_follow_the_disk(cx: &mut TestAppContext) {
    let (_tmp, folder, shell) = setup(cx);

    // New file from the header: on disk, in the tree, opened.
    shell.click(cx, "files-tree-new-file");
    shell.wait(cx, "the naming row", |s, cx| {
        s.find(cx, "files-tree-new-input").is_some()
    });
    shell.type_enter(cx, "a.txt");
    shell.wait(cx, "a.txt's row", |s, cx| s.row_shown(cx, "a.txt"));
    assert!(folder.join("a.txt").is_file());
    shell.wait(cx, "a.txt to open", |s, cx| {
        s.selected(cx).as_deref() == Some("a.txt")
    });
    assert!(shell.find(cx, "files-tree-new-input").is_none());

    // A refused name stays in the row with the reason.
    shell.click(cx, "files-tree-new-file");
    shell.wait(cx, "the naming row", |s, cx| {
        s.find(cx, "files-tree-new-input").is_some()
    });
    shell.type_enter(cx, "keep.txt");
    shell.wait(cx, "the conflict", |s, cx| {
        s.find(cx, "files-tree-error").is_some()
    });
    shell.visual(cx).simulate_keystrokes("escape");
    shell.wait(cx, "escape to close the row", |s, cx| {
        s.find(cx, "files-tree-new-input").is_none() && s.find(cx, "files-tree-error").is_none()
    });
    assert_eq!(
        shell
            .main
            .read_with(cx, |m, _| m.files().tree_error(1).map(String::from)),
        None
    );

    // New folder.
    shell.click(cx, "files-tree-new-folder");
    shell.wait(cx, "the naming row", |s, cx| {
        s.find(cx, "files-tree-new-input").is_some()
    });
    shell.type_enter(cx, "sub");
    shell.wait(cx, "sub's row", |s, cx| s.row_shown(cx, "sub"));
    assert!(folder.join("sub").is_dir());

    // Rename: the basename is selected, so typing keeps the extension; the
    // open tab follows.
    shell.menu(cx, "a.txt", "files-tree-menu-rename");
    shell.wait(cx, "the rename input", |s, cx| {
        s.find(cx, "files-tree-rename-input").is_some()
    });
    shell.type_enter(cx, "b");
    shell.wait(cx, "b.txt's row", |s, cx| {
        s.row_shown(cx, "b.txt") && !s.row_shown(cx, "a.txt")
    });
    assert!(folder.join("b.txt").is_file() && !folder.join("a.txt").exists());
    shell.wait(cx, "the tab to follow", |s, cx| {
        s.selected(cx).as_deref() == Some("b.txt")
    });

    // Move to… sub: the folder opens to show it, the tab follows.
    shell.menu(cx, "b.txt", "files-tree-menu-move");
    shell.wait(cx, "the move input", |s, cx| {
        s.find(cx, "files-tree-move-input").is_some()
    });
    shell.type_enter(cx, "sub");
    shell.wait(cx, "sub/b.txt's row", |s, cx| {
        s.row_shown(cx, "sub/b.txt") && !s.row_shown(cx, "b.txt")
    });
    assert!(folder.join("sub/b.txt").is_file());
    shell.wait(cx, "the tab to follow", |s, cx| {
        s.selected(cx).as_deref() == Some("sub/b.txt")
    });

    // Drag it back to the root (onto keep.txt's row, whose folder is the root).
    let from = shell.at(cx, "file-row-sub/b.txt");
    let to = shell.at(cx, "file-row-keep.txt");
    {
        let mut v = shell.visual(cx);
        v.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
        v.simulate_mouse_move(
            point(from.x + px(5.), from.y + px(5.)),
            MouseButton::Left,
            Modifiers::none(),
        );
        v.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
        v.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    }
    shell.wait(cx, "the dragged row at the root", |s, cx| {
        s.row_shown(cx, "b.txt") && !s.row_shown(cx, "sub/b.txt")
    });
    assert!(folder.join("b.txt").is_file() && !folder.join("sub/b.txt").exists());

    // And drag it onto sub's row.
    let from = shell.at(cx, "file-row-b.txt");
    let to = shell.at(cx, "file-row-sub");
    {
        let mut v = shell.visual(cx);
        v.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
        v.simulate_mouse_move(
            point(from.x + px(5.), from.y + px(5.)),
            MouseButton::Left,
            Modifiers::none(),
        );
        v.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
        v.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    }
    shell.wait(cx, "the row dropped into sub", |s, cx| {
        s.row_shown(cx, "sub/b.txt")
    });
    assert!(folder.join("sub/b.txt").is_file());

    // Delete asks first; cancel keeps it, delete removes it and its tab.
    shell.menu(cx, "sub/b.txt", "files-tree-menu-delete");
    shell.wait(cx, "the prompt", |s, cx| {
        s.find(cx, "files-tree-confirm").is_some()
    });
    shell.click(cx, "files-tree-confirm-cancel");
    shell.wait(cx, "the prompt to close", |s, cx| {
        s.find(cx, "files-tree-confirm").is_none()
    });
    assert!(folder.join("sub/b.txt").is_file());
    shell.menu(cx, "sub/b.txt", "files-tree-menu-delete");
    shell.wait(cx, "the prompt", |s, cx| {
        s.find(cx, "files-tree-confirm-delete").is_some()
    });
    shell.click(cx, "files-tree-confirm-delete");
    shell.wait(cx, "the row to go", |s, cx| !s.row_shown(cx, "sub/b.txt"));
    assert!(!folder.join("sub/b.txt").exists());
    shell.wait(cx, "its tab to close", |s, cx| s.selected(cx).is_none());

    // A folder's delete takes its contents.
    std::fs::write(folder.join("sub/x.txt"), "x").unwrap();
    shell.menu(cx, "sub", "files-tree-menu-delete");
    shell.wait(cx, "the folder prompt", |s, cx| {
        s.find(cx, "files-tree-confirm-delete").is_some()
    });
    shell.click(cx, "files-tree-confirm-delete");
    shell.wait(cx, "sub to go", |s, cx| !s.row_shown(cx, "sub"));
    assert!(!folder.join("sub").exists());
}

#[gpui::test]
fn a_dirty_file_is_not_renamed_under_its_draft(cx: &mut TestAppContext) {
    let (_tmp, folder, shell) = setup(cx);
    shell.click(cx, "file-row-keep.txt");
    shell.wait(cx, "the editor", |s, cx| {
        s.main.read_with(cx, |m, _| m.file_editor(1).is_some())
    });
    let editor = shell.main.read_with(cx, |m, _| m.file_editor(1)).unwrap();
    cx.update_window(shell.window.into(), |_, window, cx| {
        editor.update(cx, |s, cx| {
            s.set_cursor_position(gpui_component::input::Position::new(0, 0), window, cx)
        })
    })
    .unwrap();
    cx.run_until_parked();
    shell.visual(cx).simulate_input("changed");
    cx.run_until_parked();
    shell.wait(cx, "dirty", |s, cx| {
        s.main.read_with(cx, |m, _| m.file_dirty(1))
    });
    shell.menu(cx, "keep.txt", "files-tree-menu-rename");
    shell.wait(cx, "the rename input", |s, cx| {
        s.find(cx, "files-tree-rename-input").is_some()
    });
    shell.type_enter(cx, "other");
    shell.wait(cx, "the refusal", |s, cx| {
        s.find(cx, "files-tree-error").is_some()
    });
    assert!(folder.join("keep.txt").is_file() && !folder.join("other.txt").exists());
}

#[gpui::test]
fn files_dropped_from_the_os_upload_into_the_folder_under_the_pointer(cx: &mut TestAppContext) {
    let (tmp, folder, shell) = setup(cx);
    std::fs::create_dir_all(folder.join("inbox")).unwrap();
    let outside = tmp.path().join("outside");
    std::fs::create_dir_all(outside.join("adir")).unwrap();
    std::fs::write(outside.join("up.bin"), [0u8, 1, 2, 255]).unwrap();
    std::fs::write(outside.join("keep.txt"), "other").unwrap();
    // The new folder shows after a refresh of the tab.
    shell.click(cx, "project-tab-board");
    shell.on_tab(cx);
    shell.wait(cx, "inbox's row", |s, cx| s.row_shown(cx, "inbox"));

    let at = shell.at(cx, "file-row-inbox");
    let drop = |paths: Vec<std::path::PathBuf>| {
        let mut v = shell.visual(cx);
        v.simulate_event(FileDropEvent::Entered {
            position: at,
            paths: ExternalPaths(paths.into_iter().collect()),
        });
        v.simulate_event(FileDropEvent::Pending { position: at });
        v.simulate_event(FileDropEvent::Submit { position: at });
    };
    drop(vec![outside.join("up.bin"), outside.join("adir")]);
    shell.wait(cx, "the upload into inbox", |s, cx| {
        s.row_shown(cx, "inbox/up.bin")
    });
    assert_eq!(
        std::fs::read(folder.join("inbox/up.bin")).unwrap(),
        [0u8, 1, 2, 255]
    );
    shell.wait(cx, "the summary", |s, cx| {
        s.find(cx, "files-tree-upload-note").is_some()
    });
    // The folder was refused, said at the tree's top.
    assert!(shell.find(cx, "files-tree-error").is_some());
    assert_eq!(
        shell
            .main
            .read_with(cx, |m, _| m.files().tree_error(1).map(String::from)),
        Some("Folders cannot be dropped yet.".to_string())
    );
    assert!(!folder.join("inbox/adir").exists());

    // A taken name at the root is left as it is.
    let at = shell.at(cx, "file-row-keep.txt");
    {
        let mut v = shell.visual(cx);
        v.simulate_event(FileDropEvent::Entered {
            position: at,
            paths: ExternalPaths([outside.join("keep.txt")].into_iter().collect()),
        });
        v.simulate_event(FileDropEvent::Submit { position: at });
    }
    shell.wait(cx, "the skip", |s, cx| {
        s.main.read_with(cx, |m, _| {
            m.files().tree_error(1) == Some("keep.txt: already exists and was not replaced.")
        })
    });
    assert_eq!(
        std::fs::read_to_string(folder.join("keep.txt")).unwrap(),
        "keep\n"
    );
}
