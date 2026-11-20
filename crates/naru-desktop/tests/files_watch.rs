//! Headless (GPUI TestPlatform) checks of the Files tab following the disk
//! (task 2925): the folder is watched only while the tab is open, a change
//! brings a new entry into the tree and reloads a clean open file, unsaved
//! edits raise the "changed on disk" bar (Reload / Keep mine), a save under
//! the bar is refused, a save checks the disk first, and the ported
//! `diskChange` rule.
//!
//! A change is fired through `Main::files_disk_changed`, what the watch
//! calls on each debounced burst, rather than waited for from FSEvents: a
//! saturated fseventsd delivers seconds late or not at all (naru task 2799).
//! The real OS watch is the live script's (`desktop-files-watch-live.sh`).

use gpui::{
    AppContext as _, Bounds, Entity, Modifiers, Pixels, TestAppContext, VisualTestContext,
    WindowHandle,
};
use gpui_component::Root;
use naru::core::Store;
use naru_desktop::Main;
use naru_desktop::data::Data;
use naru_desktop::files::watch::{DiskChange, conflict_message, disk_change};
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
    std::fs::write(root.join("notes.txt"), "one\ntwo\n").unwrap();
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
            s.find(cx, "file-row-notes.txt").is_some()
        });
    }

    fn edit(&self, cx: &mut TestAppContext, path: &str) {
        self.click(cx, &format!("file-row-{path}"));
        self.wait(cx, "the editor", |s, cx| {
            s.main.read_with(cx, |m, _| m.file_editor(1).is_some())
                && s.find(cx, "file-status").is_some()
        });
    }

    /// What the watch does on a burst.
    fn changed(&self, cx: &mut TestAppContext) {
        let main = self.main.clone();
        cx.update_window(self.window.into(), |_, window, cx| {
            main.update(cx, |m, cx| m.files_disk_changed(1, window, cx));
        })
        .unwrap();
        cx.run_until_parked();
    }

    fn type_at_start(&self, cx: &mut TestAppContext, text: &str) {
        let editor = self.main.read_with(cx, |m, _| m.file_editor(1)).unwrap();
        cx.update_window(self.window.into(), |_, window, cx| {
            editor.update(cx, |s, cx| {
                s.focus(window, cx);
                s.set_cursor_position(gpui_component::input::Position::new(0, 0), window, cx)
            });
        })
        .unwrap();
        cx.run_until_parked();
        self.visual(cx).simulate_input(text);
        cx.run_until_parked();
    }

    fn text(&self, cx: &mut TestAppContext) -> Option<String> {
        self.main.read_with(cx, |m, cx| m.editor_text(1, cx))
    }

    fn dirty(&self, cx: &mut TestAppContext) -> bool {
        self.main.read_with(cx, |m, _| m.file_dirty(1))
    }

    fn conflict(&self, cx: &mut TestAppContext) -> bool {
        self.main.read_with(cx, |m, _| m.file_disk_conflict(1))
    }

    fn watching(&self, cx: &mut TestAppContext) -> Option<i64> {
        self.main.read_with(cx, |m, _| m.files_watching())
    }
}

#[test]
fn disk_change_is_the_webs_rule() {
    // The disk still holds what the draft started from.
    assert_eq!(disk_change("a", "a", "a"), DiskChange::None);
    assert_eq!(disk_change("a", "typed", "a"), DiskChange::None);
    // Clean, or already saying what the disk does: take the disk.
    assert_eq!(disk_change("a", "a", "b"), DiskChange::Reload);
    assert_eq!(disk_change("a", "b", "b"), DiskChange::Reload);
    // Unsaved work under a moved disk: ask.
    assert_eq!(disk_change("a", "typed", "b"), DiskChange::Conflict);
    assert_eq!(conflict_message("src/a.rs"), "a.rs changed on disk.");
    assert_eq!(conflict_message("a.rs"), "a.rs changed on disk.");
}

#[gpui::test]
fn the_folder_is_watched_only_while_the_tab_is_open(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let (db, folder) = (tmp.path().join("naru.db"), tmp.path().join("proj"));
    fixture(&folder);
    seed(&db, &folder);
    let shell = open(cx, &db, tmp.path());
    shell.wait(cx, "the tab row", |s, cx| {
        s.find(cx, "project-tab-files").is_some()
    });
    assert_eq!(shell.watching(cx), None, "watching off the tab");
    shell.on_tab(cx);
    shell.wait(cx, "the watch", |s, cx| s.watching(cx) == Some(1));
    shell.click(cx, "project-tab-board");
    shell.wait(cx, "the watch to stop", |s, cx| s.watching(cx).is_none());
    shell.click(cx, "project-tab-files");
    shell.wait(cx, "the watch again", |s, cx| s.watching(cx) == Some(1));
}

#[gpui::test]
fn a_new_entry_appears_and_a_removed_one_goes(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let (db, folder) = (tmp.path().join("naru.db"), tmp.path().join("proj"));
    fixture(&folder);
    seed(&db, &folder);
    let shell = open(cx, &db, tmp.path());
    shell.on_tab(cx);
    assert!(shell.find(cx, "file-row-new.txt").is_none());
    std::fs::write(folder.join("new.txt"), "").unwrap();
    shell.changed(cx);
    shell.wait(cx, "the new row", |s, cx| {
        s.find(cx, "file-row-new.txt").is_some()
    });
    // An expanded directory's level is read again too.
    shell.click(cx, "file-row-src");
    shell.wait(cx, "src expanded", |s, cx| {
        s.main.read_with(cx, |m, _| m.files().is_expanded(1, "src"))
    });
    std::fs::write(folder.join("src/lib.rs"), "").unwrap();
    std::fs::remove_file(folder.join("new.txt")).unwrap();
    shell.changed(cx);
    shell.wait(cx, "src/lib.rs in, new.txt out", |s, cx| {
        s.find(cx, "file-row-src/lib.rs").is_some() && s.find(cx, "file-row-new.txt").is_none()
    });
}

#[gpui::test]
fn a_clean_open_file_reloads(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let (db, folder) = (tmp.path().join("naru.db"), tmp.path().join("proj"));
    fixture(&folder);
    seed(&db, &folder);
    let shell = open(cx, &db, tmp.path());
    shell.on_tab(cx);
    shell.edit(cx, "notes.txt");
    assert_eq!(shell.text(cx).as_deref(), Some("one\ntwo\n"));
    std::fs::write(folder.join("notes.txt"), "rewritten\r\nelsewhere\r\n").unwrap();
    shell.changed(cx);
    shell.wait(cx, "the reload", |s, cx| {
        s.text(cx).as_deref() == Some("rewritten\nelsewhere\n")
    });
    assert!(!shell.dirty(cx));
    assert!(!shell.conflict(cx));
    assert!(shell.find(cx, "file-disk-conflict").is_none());
}

#[gpui::test]
fn unsaved_edits_raise_the_bar_and_reload_drops_them(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let (db, folder) = (tmp.path().join("naru.db"), tmp.path().join("proj"));
    fixture(&folder);
    seed(&db, &folder);
    let shell = open(cx, &db, tmp.path());
    shell.on_tab(cx);
    shell.edit(cx, "notes.txt");
    shell.type_at_start(cx, "mine ");
    shell.wait(cx, "dirty", |s, cx| s.dirty(cx));
    std::fs::write(folder.join("notes.txt"), "theirs\n").unwrap();
    shell.changed(cx);
    shell.wait(cx, "the bar", |s, cx| {
        s.conflict(cx) && s.find(cx, "file-disk-conflict").is_some()
    });
    // The draft is kept as typed.
    assert_eq!(shell.text(cx).as_deref(), Some("mine one\ntwo\n"));

    // A save under the bar is refused and writes nothing.
    shell.click(cx, "file-save");
    shell.wait(cx, "the refusal", |s, cx| {
        s.find(cx, "file-save-error").is_some()
    });
    assert_eq!(
        std::fs::read_to_string(folder.join("notes.txt")).unwrap(),
        "theirs\n"
    );

    shell.click(cx, "file-disk-reload");
    shell.wait(cx, "the disk's text", |s, cx| {
        s.text(cx).as_deref() == Some("theirs\n")
    });
    assert!(!shell.dirty(cx));
    assert!(shell.find(cx, "file-disk-conflict").is_none());
    assert!(shell.find(cx, "file-save-error").is_none());
}

#[gpui::test]
fn keep_mine_keeps_the_draft_and_the_next_save_overwrites(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let (db, folder) = (tmp.path().join("naru.db"), tmp.path().join("proj"));
    fixture(&folder);
    seed(&db, &folder);
    let shell = open(cx, &db, tmp.path());
    shell.on_tab(cx);
    shell.edit(cx, "notes.txt");
    shell.type_at_start(cx, "mine ");
    shell.wait(cx, "dirty", |s, cx| s.dirty(cx));
    std::fs::write(folder.join("notes.txt"), "theirs\n").unwrap();
    shell.changed(cx);
    shell.wait(cx, "the bar", |s, cx| {
        s.find(cx, "file-disk-conflict").is_some()
    });
    shell.click(cx, "file-disk-keep");
    shell.wait(cx, "the bar to go", |s, cx| {
        s.find(cx, "file-disk-conflict").is_none()
    });
    assert!(shell.dirty(cx));
    assert_eq!(shell.text(cx).as_deref(), Some("mine one\ntwo\n"));
    // The same disk again is no news now.
    shell.changed(cx);
    assert!(!shell.conflict(cx));
    shell.click(cx, "file-save");
    shell.wait(cx, "the save", |s, cx| !s.dirty(cx));
    assert_eq!(
        std::fs::read_to_string(folder.join("notes.txt")).unwrap(),
        "mine one\ntwo\n"
    );
}

#[gpui::test]
fn a_save_reads_the_disk_first(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let (db, folder) = (tmp.path().join("naru.db"), tmp.path().join("proj"));
    fixture(&folder);
    seed(&db, &folder);
    let shell = open(cx, &db, tmp.path());
    shell.on_tab(cx);
    shell.edit(cx, "notes.txt");
    shell.type_at_start(cx, "mine ");
    shell.wait(cx, "dirty", |s, cx| s.dirty(cx));
    // Changed, and no burst delivered yet.
    std::fs::write(folder.join("notes.txt"), "theirs\n").unwrap();
    shell.click(cx, "file-save");
    shell.wait(cx, "the bar", |s, cx| {
        s.find(cx, "file-disk-conflict").is_some()
    });
    assert_eq!(
        std::fs::read_to_string(folder.join("notes.txt")).unwrap(),
        "theirs\n"
    );
    assert!(shell.dirty(cx));
}

#[gpui::test]
fn typing_back_to_the_disk_under_the_bar_clears_it(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let (db, folder) = (tmp.path().join("naru.db"), tmp.path().join("proj"));
    fixture(&folder);
    seed(&db, &folder);
    let shell = open(cx, &db, tmp.path());
    shell.on_tab(cx);
    shell.edit(cx, "notes.txt");
    shell.type_at_start(cx, "x");
    shell.wait(cx, "dirty", |s, cx| s.dirty(cx));
    std::fs::write(folder.join("notes.txt"), "theirs\n").unwrap();
    shell.changed(cx);
    shell.wait(cx, "the bar", |s, cx| s.conflict(cx));
    // Undoing the edit leaves nothing worth keeping: the disk is taken.
    shell.visual(cx).simulate_keystrokes("backspace");
    cx.run_until_parked();
    shell.wait(cx, "the disk's text", |s, cx| {
        s.text(cx).as_deref() == Some("theirs\n") && !s.conflict(cx)
    });
    assert!(!shell.dirty(cx));
}
