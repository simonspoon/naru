//! Headless (GPUI TestPlatform) checks of the Files tab's code editor (task
//! 2920): an editable file opens in the editor, typing marks it dirty, Cmd-S
//! writes it through `core::files::write_file` and clears the marker, Ctrl-G
//! moves the caret and the status bar follows, the guard before a dirty tab
//! closes (task 2922), the wrap setting, read-only files staying out of the
//! editor, and the ported rules (`editorLanguage.ts`, `wordWrap.ts`,
//! `editorStatus.ts`, `goToLine.ts`, `fileDirty.ts`).

use gpui::{
    AppContext as _, Bounds, Entity, Modifiers, Pixels, TestAppContext, VisualTestContext,
    WindowHandle,
};
use gpui_component::Root;
use naru::core::Store;
use naru_desktop::Main;
use naru_desktop::data::Data;
use naru_desktop::files::editor::{
    HIGHLIGHT_MAX_CHARS, caret_label, editor_language, go_to, guard_message, highlights_at,
    lines_label, normalize_newlines, parse_go_to_line, path_label, stored_wrap,
};
use naru_desktop::layout::Layout;
use std::path::Path;
use std::time::{Duration, Instant};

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

fn fixture(root: &Path) {
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(
        root.join("src/main.rs"),
        "fn main() {\n    let a = 1;\n    let b = 2;\n    println!(\"{}\", a + b);\n}\n",
    )
    .unwrap();
    std::fs::write(root.join("notes.txt"), "one\r\ntwo\r\n").unwrap();
    std::fs::write(root.join("blob.dat"), [0u8, 1, 2, 0, 255]).unwrap();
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

    fn click(&self, cx: &mut TestAppContext, id: &str) {
        let at = self
            .find(cx, id)
            .unwrap_or_else(|| panic!("no element {id}"))
            .center();
        self.visual(cx).simulate_click(at, Modifiers::none());
    }

    fn on_tab(&self, cx: &mut TestAppContext) {
        self.wait(cx, "the tab row", |s, cx| {
            s.find(cx, "project-tab-files").is_some()
        });
        self.click(cx, "project-tab-files");
        self.wait(cx, "the root rows", |s, cx| {
            s.find(cx, "file-row-src").is_some()
        });
    }

    /// Opens `path` and waits for its editor.
    fn edit(&self, cx: &mut TestAppContext, path: &str) {
        self.click(cx, &format!("file-row-{path}"));
        self.wait(cx, "the editor", |s, cx| {
            s.main.read_with(cx, |m, _| m.file_editor(1).is_some())
                && s.find(cx, "file-status").is_some()
        });
    }

    /// Focuses the editor and puts the caret at the start of the file.
    fn focus_start(&self, cx: &mut TestAppContext) {
        let editor = self.main.read_with(cx, |m, _| m.file_editor(1)).unwrap();
        cx.update_window(self.window.into(), |_, window, cx| {
            editor.update(cx, |s, cx| {
                s.set_cursor_position(gpui_component::input::Position::new(0, 0), window, cx)
            });
        })
        .unwrap();
        cx.run_until_parked();
    }

    fn keys(&self, cx: &mut TestAppContext, keys: &str) {
        self.visual(cx).simulate_keystrokes(keys);
        cx.run_until_parked();
    }

    fn type_text(&self, cx: &mut TestAppContext, text: &str) {
        self.visual(cx).simulate_input(text);
        cx.run_until_parked();
    }

    fn dirty(&self, cx: &mut TestAppContext) -> bool {
        self.main.read_with(cx, |m, _| m.file_dirty(1))
    }

    fn caret(&self, cx: &mut TestAppContext) -> String {
        self.main
            .read_with(cx, |m, cx| m.file_caret(1, cx))
            .unwrap()
    }
}

#[gpui::test]
fn typing_marks_dirty_and_cmd_s_writes_the_file_and_clears_it(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let (db, folder) = (tmp.path().join("naru.db"), tmp.path().join("proj"));
    fixture(&folder);
    seed(&db, &folder);
    let shell = open(cx, &db, tmp.path());
    shell.on_tab(cx);
    shell.click(cx, "file-row-src");
    shell.wait(cx, "src's children", |s, cx| {
        s.find(cx, "file-row-src/main.rs").is_some()
    });
    shell.edit(cx, "src/main.rs");
    assert!(!shell.dirty(cx));
    assert!(shell.find(cx, "file-dirty").is_none());
    assert_eq!(shell.caret(cx), "1:1");

    shell.focus_start(cx);
    shell.type_text(cx, "// EDITOR-MARKER\n");
    shell.wait(cx, "the dirty marker", |s, cx| {
        s.dirty(cx) && s.find(cx, "file-dirty").is_some()
    });
    assert_eq!(shell.caret(cx), "2:1");
    let on_disk = std::fs::read_to_string(folder.join("src/main.rs")).unwrap();
    assert!(!on_disk.contains("EDITOR-MARKER"), "written before Cmd-S");

    shell.keys(cx, "cmd-s");
    shell.wait(cx, "the save", |s, cx| {
        !s.dirty(cx) && s.find(cx, "file-dirty").is_none()
    });
    let on_disk = std::fs::read_to_string(folder.join("src/main.rs")).unwrap();
    assert!(
        on_disk.starts_with("// EDITOR-MARKER\nfn main() {\n"),
        "{on_disk}"
    );
    assert_eq!(
        Some(on_disk),
        shell.main.read_with(cx, |m, cx| m.editor_text(1, cx))
    );

    // Typing back to what is on disk reads clean again.
    shell.type_text(cx, "x");
    shell.wait(cx, "dirty again", |s, cx| s.dirty(cx));
    shell.keys(cx, "backspace");
    shell.wait(cx, "clean again", |s, cx| !s.dirty(cx));
}

#[gpui::test]
fn ctrl_g_moves_the_caret_and_the_status_bar_follows(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let (db, folder) = (tmp.path().join("naru.db"), tmp.path().join("proj"));
    fixture(&folder);
    seed(&db, &folder);
    let shell = open(cx, &db, tmp.path());
    shell.on_tab(cx);
    shell.click(cx, "file-row-src");
    shell.wait(cx, "src's children", |s, cx| {
        s.find(cx, "file-row-src/main.rs").is_some()
    });
    shell.edit(cx, "src/main.rs");
    shell.focus_start(cx);
    shell.keys(cx, "ctrl-g");
    shell.wait(cx, "the prompt", |s, cx| s.find(cx, "file-goto").is_some());
    shell.type_text(cx, "3");
    shell.keys(cx, "enter");
    shell.wait(cx, "the jump", |s, cx| s.find(cx, "file-goto").is_none());
    assert_eq!(shell.caret(cx), "3:1");
    assert!(shell.find(cx, "file-status-caret").is_some());

    // line:column, clamped to the end of the line.
    shell.click(cx, "file-status-caret");
    shell.wait(cx, "the prompt", |s, cx| s.find(cx, "file-goto").is_some());
    shell.type_text(cx, "2:99");
    shell.keys(cx, "enter");
    shell.wait(cx, "the jump", |s, cx| s.find(cx, "file-goto").is_none());
    assert_eq!(shell.caret(cx), "2:15");

    // Escape closes the prompt without moving.
    shell.keys(cx, "ctrl-g");
    shell.wait(cx, "the prompt", |s, cx| s.find(cx, "file-goto").is_some());
    shell.keys(cx, "escape");
    shell.wait(cx, "the prompt to close", |s, cx| {
        s.find(cx, "file-goto").is_none()
    });
    assert_eq!(shell.caret(cx), "2:15");
}

#[gpui::test]
fn closing_a_dirty_tab_asks_first(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let (db, folder) = (tmp.path().join("naru.db"), tmp.path().join("proj"));
    fixture(&folder);
    seed(&db, &folder);
    let shell = open(cx, &db, tmp.path());
    shell.on_tab(cx);
    shell.click(cx, "file-row-src");
    shell.wait(cx, "src's children", |s, cx| {
        s.find(cx, "file-row-src/main.rs").is_some()
    });
    shell.edit(cx, "src/main.rs");
    shell.focus_start(cx);
    shell.type_text(cx, "draft ");
    shell.wait(cx, "dirty", |s, cx| s.dirty(cx));

    // Another file just opens a tab beside it: no guard, the draft stays.
    shell.click(cx, "file-row-notes.txt");
    shell.wait(cx, "notes.txt open", |s, cx| {
        s.main
            .read_with(cx, |m, _| m.files().selected(1) == Some("notes.txt"))
            && s.find(cx, "file-tab-src/main.rs").is_some()
    });
    assert!(shell.find(cx, "file-guard").is_none());
    shell.click(cx, "file-tab-src/main.rs");
    shell.wait(cx, "main.rs back", |s, cx| s.dirty(cx));

    // Closing the dirty tab asks first.
    shell.click(cx, "file-tab-close-src/main.rs");
    shell.wait(cx, "the guard", |s, cx| s.find(cx, "file-guard").is_some());
    assert!(shell.find(cx, "file-tab-src/main.rs").is_some());
    assert_eq!(
        shell
            .main
            .read_with(cx, |m, _| m.files().selected(1).map(String::from)),
        Some("src/main.rs".into())
    );
    shell.click(cx, "file-guard-keep");
    shell.wait(cx, "the guard to go", |s, cx| {
        s.find(cx, "file-guard").is_none()
    });
    assert!(shell.dirty(cx));

    // The draft survives a tab switch.
    shell.click(cx, "project-tab-board");
    shell.wait(cx, "the board", |s, cx| s.find(cx, "file-status").is_none());
    shell.click(cx, "project-tab-files");
    shell.wait(cx, "the editor again", |s, cx| {
        s.find(cx, "file-dirty").is_some()
    });

    shell.click(cx, "file-tab-close-src/main.rs");
    shell.wait(cx, "the guard", |s, cx| s.find(cx, "file-guard").is_some());
    shell.click(cx, "file-guard-discard");
    shell.wait(cx, "notes.txt in the editor", |s, cx| {
        s.main
            .read_with(cx, |m, _| m.files().selected(1) == Some("notes.txt"))
            && s.main.read_with(cx, |m, _| m.file_editor(1).is_some())
            && s.find(cx, "file-tab-src/main.rs").is_none()
    });
    assert!(
        !shell
            .main
            .read_with(cx, |m, _| m.files().has_doc(1, "src/main.rs"))
    );
    assert!(!shell.dirty(cx), "a CRLF file opens clean");
    assert_eq!(
        shell.main.read_with(cx, |m, cx| m.editor_text(1, cx)),
        Some("one\ntwo\n".into())
    );
    let on_disk = std::fs::read_to_string(folder.join("src/main.rs")).unwrap();
    assert!(
        !on_disk.contains("draft"),
        "the discarded draft was written"
    );
}

#[gpui::test]
fn wrap_is_stored_and_a_binary_file_stays_read_only(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let (db, folder) = (tmp.path().join("naru.db"), tmp.path().join("proj"));
    fixture(&folder);
    seed(&db, &folder);
    let shell = open(cx, &db, tmp.path());
    shell.on_tab(cx);
    shell.edit(cx, "notes.txt");
    shell.wait(cx, "the wrap toggle", |s, cx| {
        s.find(cx, "file-wrap").is_some()
    });
    shell.click(cx, "file-wrap");
    cx.run_until_parked();
    let layout: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(tmp.path().join("layout.json")).unwrap())
            .unwrap();
    assert_eq!(layout["panels"]["files-word-wrap"], serde_json::json!(true));

    shell.click(cx, "file-row-blob.dat");
    shell.wait(cx, "the binary notice", |s, cx| {
        s.find(cx, "file-view-notice").is_some()
    });
    assert!(shell.main.read_with(cx, |m, _| m.file_editor(1).is_none()));
    assert!(shell.find(cx, "file-status").is_none());
}

#[test]
fn the_ported_rules() {
    // editorLanguage.ts
    assert_eq!(editor_language(Some("rust")), Some("rust"));
    assert_eq!(editor_language(Some("TypeScript")), Some("tsx"));
    assert_eq!(editor_language(Some("javascript")), Some("javascript"));
    assert_eq!(editor_language(Some("makefile")), Some("bash"));
    assert_eq!(editor_language(Some("proto")), Some("proto"));
    assert_eq!(editor_language(Some("csv")), None);
    assert_eq!(editor_language(Some("haskell")), None);
    assert_eq!(editor_language(None), None);
    assert!(highlights_at(HIGHLIGHT_MAX_CHARS));
    assert!(!highlights_at(HIGHLIGHT_MAX_CHARS + 1));
    // wordWrap.ts
    assert!(stored_wrap(Some(&serde_json::json!(true))));
    assert!(!stored_wrap(Some(&serde_json::json!("true"))));
    assert!(!stored_wrap(None));
    // editorStatus.ts
    assert_eq!(normalize_newlines("a\r\nb\rc\n"), "a\nb\nc\n");
    assert_eq!(caret_label(2, 0), "3:1");
    assert_eq!(lines_label(1), "1 line");
    assert_eq!(lines_label(4), "4 lines");
    // goToLine.ts
    assert_eq!(parse_go_to_line("12"), Some((12, 1)));
    assert_eq!(parse_go_to_line(" 3 : 4 "), Some((3, 4)));
    assert_eq!(parse_go_to_line("3,4"), Some((3, 4)));
    assert_eq!(parse_go_to_line("x"), None);
    assert_eq!(parse_go_to_line("3:"), None);
    assert_eq!(parse_go_to_line(""), None);
    let text = "ab\ncdef\n";
    assert_eq!(go_to(text, "0"), Some((0, 0)));
    assert_eq!(go_to(text, "2:3"), Some((1, 2)));
    assert_eq!(go_to(text, "2:99"), Some((1, 4)));
    assert_eq!(go_to(text, "99"), Some((2, 0)));
    assert_eq!(go_to(text, "nope"), None);
    // fileDirty.ts
    assert_eq!(path_label("src/a.rs", true), "src/a.rs — unsaved changes");
    assert_eq!(path_label("src/a.rs", false), "src/a.rs");
    assert_eq!(guard_message("src/a.rs"), "a.rs has unsaved changes.");
}
