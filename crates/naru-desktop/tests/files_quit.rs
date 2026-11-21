//! Headless (GPUI TestPlatform) checks of the quit guard (task 2967): a quit
//! with an unsaved Files draft is refused and names the file, a clean app and
//! a discarded draft quit, a second quit with the guard up goes through.

use gpui::{
    AppContext as _, Bounds, Entity, Modifiers, Pixels, TestAppContext, VisualTestContext,
    WindowHandle,
};
use gpui_component::Root;
use naru::core::Store;
use naru_desktop::Main;
use naru_desktop::data::Data;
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

    fn type_text(&self, cx: &mut TestAppContext, text: &str) {
        self.visual(cx).simulate_input(text);
        cx.run_until_parked();
    }

    fn dirty(&self, cx: &mut TestAppContext) -> bool {
        self.main.read_with(cx, |m, _| m.file_dirty(1))
    }

    /// Asks the quit guard as Cmd-Q would; `true` is a quit that may go.
    fn quit(&self, cx: &mut TestAppContext) -> bool {
        let main = self.main.clone();
        cx.update_window(self.window.into(), |_, window, cx| {
            main.update(cx, |m, cx| m.quit_gate(Vec::new(), window, cx))
        })
        .unwrap()
    }
}

fn dirty_main(cx: &mut TestAppContext) -> (Shell, tempfile::TempDir) {
    let tmp = tempfile::tempdir().unwrap();
    let (db, folder) = (tmp.path().join("naru.db"), tmp.path().join("proj"));
    fixture(&folder);
    seed(&db, &folder);
    let shell = open(cx, &db, tmp.path());
    shell.on_tab(cx);
    (shell, tmp)
}

#[gpui::test]
fn a_clean_app_may_quit(cx: &mut TestAppContext) {
    let (shell, _tmp) = dirty_main(cx);
    assert!(shell.quit(cx));
}

#[gpui::test]
fn a_dirty_draft_blocks_the_quit_and_names_the_file(cx: &mut TestAppContext) {
    let (shell, _tmp) = dirty_main(cx);
    shell.click(cx, "file-row-src");
    shell.wait(cx, "src's children", |s, cx| {
        s.find(cx, "file-row-src/main.rs").is_some()
    });
    shell.edit(cx, "src/main.rs");
    shell.focus_start(cx);
    shell.type_text(cx, "draft ");
    shell.wait(cx, "dirty", |s, cx| s.dirty(cx));
    assert_eq!(
        shell.main.read_with(cx, |m, _| m.dirty_files()),
        vec![(1, "src/main.rs".to_string())]
    );

    assert!(!shell.quit(cx), "the first quit is refused");
    shell.wait(cx, "the guard", |s, cx| s.find(cx, "file-guard").is_some());
    assert!(shell.find(cx, "file-guard-discard").is_some());
    assert!(shell.dirty(cx), "the draft is untouched");

    // Keep editing: the guard goes, the draft stays, a later quit asks again.
    shell.click(cx, "file-guard-keep");
    shell.wait(cx, "the guard gone", |s, cx| {
        s.find(cx, "file-guard").is_none()
    });
    assert!(shell.dirty(cx));
    assert!(!shell.quit(cx));
    shell.wait(cx, "the guard again", |s, cx| {
        s.find(cx, "file-guard").is_some()
    });

    // A second quit with the guard up goes through.
    assert!(shell.quit(cx));
}

#[gpui::test]
fn discard_and_quit_lets_the_quit_go(cx: &mut TestAppContext) {
    let (shell, _tmp) = dirty_main(cx);
    shell.click(cx, "file-row-notes.txt");
    shell.wait(cx, "the editor", |s, cx| {
        s.main.read_with(cx, |m, _| m.file_editor(1).is_some())
            && s.find(cx, "file-status").is_some()
    });
    shell.focus_start(cx);
    shell.type_text(cx, "draft ");
    shell.wait(cx, "dirty", |s, cx| s.dirty(cx));

    assert!(!shell.quit(cx));
    shell.wait(cx, "the guard", |s, cx| s.find(cx, "file-guard").is_some());
    shell.click(cx, "file-guard-discard");
    // The discard closes the guard and the draft is given up for the quit.
    shell.wait(cx, "the guard gone", |s, cx| {
        s.find(cx, "file-guard").is_none()
    });
    let main = shell.main.clone();
    let allowed = cx
        .update_window(shell.window.into(), |_, window, cx| {
            main.update(cx, |m, cx| {
                m.quit_gate(vec![(1, "notes.txt".to_string())], window, cx)
            })
        })
        .unwrap();
    assert!(allowed, "the discarded draft is not asked about again");
}

#[gpui::test]
fn a_guard_left_behind_on_another_tab_does_not_arm_the_next_quit(cx: &mut TestAppContext) {
    let (shell, _tmp) = dirty_main(cx);
    shell.click(cx, "file-row-notes.txt");
    shell.wait(cx, "the editor", |s, cx| {
        s.main.read_with(cx, |m, _| m.file_editor(1).is_some())
            && s.find(cx, "file-status").is_some()
    });
    shell.focus_start(cx);
    shell.type_text(cx, "draft ");
    shell.wait(cx, "dirty", |s, cx| s.dirty(cx));
    assert!(!shell.quit(cx));
    shell.wait(cx, "the guard", |s, cx| s.find(cx, "file-guard").is_some());

    // Leave the tab with the guard up: the next quit asks again, and brings
    // the Files tab and its guard back.
    shell.click(cx, "project-tab-board");
    shell.wait(cx, "the guard out of sight", |s, cx| {
        s.find(cx, "file-guard").is_none()
    });
    assert!(!shell.quit(cx), "an unseen guard must not let the quit go");
    shell.wait(cx, "the guard back", |s, cx| {
        s.find(cx, "file-guard").is_some()
    });
    assert!(shell.quit(cx), "seen, a second quit goes through");
}
