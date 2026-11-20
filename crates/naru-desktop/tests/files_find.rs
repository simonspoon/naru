//! Headless (GPUI TestPlatform) checks of the Files editor's find and
//! replace bar (task 2921): Cmd-F counts and steps through the matches,
//! the toggles narrow them, Cmd-Alt-F's Replace and Replace all edit the
//! draft (one undo step for all) and Cmd-S writes it, Escape closes the bar;
//! and the ported `fileFind.ts` rules.

use gpui::{
    AppContext as _, Bounds, Entity, Modifiers, Pixels, TestAppContext, VisualTestContext,
    WindowHandle,
};
use gpui_component::Root;
use naru::core::Store;
use naru_desktop::Main;
use naru_desktop::data::Data;
use naru_desktop::files::find::{
    FindOptions, MAX_FIND_MATCHES, TextEdit, apply_edits, expand_replacement, find_matches,
    match_index_from, match_label, replace_edits, step_match,
};
use naru_desktop::layout::Layout;
use std::path::Path;
use std::time::{Duration, Instant};

const ZEBRAS: &str = "ZEBRA one\nzebra two ZEBRA\nthe ZEBRAS run\n";

fn seed(db: &Path, folder: &Path) {
    let mut store = Store::open(db).unwrap();
    store
        .create_project("Alpha", None, None, Some(folder.to_str().unwrap()), None)
        .unwrap();
}

fn fixture(root: &Path) {
    std::fs::create_dir_all(root).unwrap();
    std::fs::write(root.join("zoo.txt"), ZEBRAS).unwrap();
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

struct Shell {
    window: WindowHandle<Root>,
    main: Entity<Main>,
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
            s.find(cx, "file-row-zoo.txt").is_some()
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
}

impl Shell {
    fn count(&self, cx: &mut TestAppContext) -> Option<String> {
        self.main.read_with(cx, |m, _| m.find_label(1))
    }

    fn text(&self, cx: &mut TestAppContext) -> String {
        self.main
            .read_with(cx, |m, cx| m.editor_text(1, cx))
            .unwrap()
    }

    fn selected(&self, cx: &mut TestAppContext) -> String {
        let editor = self.main.read_with(cx, |m, _| m.file_editor(1)).unwrap();
        editor.read_with(cx, |s, _| s.selected_value().to_string())
    }

    fn start(cx: &mut TestAppContext) -> (tempfile::TempDir, Shell) {
        let tmp = tempfile::tempdir().unwrap();
        let (db, folder) = (tmp.path().join("naru.db"), tmp.path().join("proj"));
        fixture(&folder);
        seed(&db, &folder);
        let shell = open(cx, &db, tmp.path());
        shell.on_tab(cx);
        shell.edit(cx, "zoo.txt");
        shell.focus_start(cx);
        (tmp, shell)
    }
}

#[gpui::test]
fn cmd_f_counts_steps_and_toggles_narrow(cx: &mut TestAppContext) {
    let (_tmp, shell) = Shell::start(cx);
    shell.keys(cx, "cmd-f");
    shell.wait(cx, "the find bar", |s, cx| {
        s.find(cx, "file-find").is_some()
    });
    assert_eq!(shell.count(cx).as_deref(), Some("No results"));
    shell.type_text(cx, "ZEBRA");
    // Case folded by default: ZEBRA, zebra, ZEBRA, ZEBRA(S).
    assert_eq!(shell.count(cx).as_deref(), Some("1 of 4"));
    assert_eq!(shell.selected(cx), "ZEBRA");
    shell.click(cx, "file-find-case");
    shell.wait(cx, "match case", |s, cx| {
        s.count(cx).as_deref() == Some("1 of 3")
    });
    shell.click(cx, "file-find-word");
    shell.wait(cx, "whole word", |s, cx| {
        s.count(cx).as_deref() == Some("1 of 2")
    });
    shell.click(cx, "file-find-word");
    shell.wait(cx, "back to 3", |s, cx| {
        s.count(cx).as_deref() == Some("1 of 3")
    });

    // Enter steps on, wrapping; Shift-Enter steps back.
    shell.keys(cx, "enter");
    assert_eq!(shell.count(cx).as_deref(), Some("2 of 3"));
    shell.keys(cx, "enter");
    shell.keys(cx, "enter");
    assert_eq!(shell.count(cx).as_deref(), Some("1 of 3"));
    shell.keys(cx, "shift-enter");
    assert_eq!(shell.count(cx).as_deref(), Some("3 of 3"));
    shell.click(cx, "file-find-prev");
    shell.wait(cx, "prev", |s, cx| s.count(cx).as_deref() == Some("2 of 3"));

    // Regex: a pattern, and an invalid one is said, not thrown.
    shell.click(cx, "file-find-regex");
    shell.keys(cx, "cmd-a");
    shell.type_text(cx, "ZEBRA\\b");
    // The anchor followed the last step (the second match), so it stays.
    shell.wait(cx, "the regex count", |s, cx| {
        s.count(cx).as_deref() == Some("2 of 2")
    });
    shell.type_text(cx, "(");
    shell.wait(cx, "the invalid regex", |s, cx| {
        s.find(cx, "file-find-count").is_some() && s.count(cx).as_deref() == Some("No results")
    });

    // Escape closes the bar and hands the caret back to the code.
    shell.keys(cx, "escape");
    shell.wait(cx, "the bar to close", |s, cx| {
        s.find(cx, "file-find").is_none()
    });
    assert_eq!(shell.count(cx), None);
    assert_eq!(shell.text(cx), ZEBRAS, "finding edited the file");
}

#[gpui::test]
fn replace_and_replace_all_edit_the_draft_and_cmd_s_writes_it(cx: &mut TestAppContext) {
    let (tmp, shell) = Shell::start(cx);
    let file = tmp.path().join("proj/zoo.txt");
    shell.keys(cx, "cmd-alt-f");
    shell.wait(cx, "the replace row", |s, cx| {
        s.find(cx, "file-replace-all").is_some()
    });
    shell.type_text(cx, "ZEBRA");
    shell.click(cx, "file-find-case");
    shell.wait(cx, "match case", |s, cx| {
        s.count(cx).as_deref() == Some("1 of 3")
    });

    // Replace one: the current match, then on to the next.
    shell.keys(cx, "cmd-alt-f");
    shell.type_text(cx, "OKAPI");
    shell.click(cx, "file-replace-one");
    shell.wait(cx, "one replaced", |s, cx| {
        s.count(cx).as_deref() == Some("1 of 2")
    });
    assert_eq!(
        shell.text(cx),
        "OKAPI one\nzebra two ZEBRA\nthe ZEBRAS run\n"
    );
    assert!(shell.dirty(cx));

    shell.click(cx, "file-replace-all");
    shell.wait(cx, "all replaced", |s, cx| {
        s.count(cx).as_deref() == Some("No results")
    });
    assert_eq!(
        shell.text(cx),
        "OKAPI one\nzebra two OKAPI\nthe OKAPIS run\n"
    );
    let note = shell.visual(cx).debug_bounds("file-find-note");
    assert!(note.is_some());

    shell.keys(cx, "cmd-s");
    shell.wait(cx, "the save", |s, cx| !s.dirty(cx));
    let on_disk = std::fs::read_to_string(&file).unwrap();
    assert_eq!(on_disk.matches("ZEBRA").count(), 0, "{on_disk}");
    assert_eq!(on_disk.matches("OKAPI").count(), 3, "{on_disk}");
}

#[test]
fn literal_matches_fold_case_and_honour_whole_word() {
    let plain = FindOptions::default();
    let r = find_matches("aXa xa XA", "xa", plain, MAX_FIND_MATCHES);
    assert_eq!(r.matches, vec![1..3, 4..6, 7..9]);
    let case = FindOptions {
        case_sensitive: true,
        ..plain
    };
    assert_eq!(
        find_matches("aXa xa XA", "xa", case, 10).matches,
        vec![4..6]
    );
    let word = FindOptions {
        whole_word: true,
        ..plain
    };
    assert_eq!(
        find_matches("don don't donut", "don", word, 10).matches,
        vec![0..3, 4..7]
    );
    // A boundary only where the query itself is a word character.
    assert_eq!(find_matches("f(x)", "(x", word, 10).matches, vec![1..3]);
    // Never overlapping; an empty query matches nothing.
    assert_eq!(
        find_matches("aaaa", "aa", plain, 10).matches,
        vec![0..2, 2..4]
    );
    assert!(find_matches("abc", "", plain, 10).matches.is_empty());
    // Byte offsets stay exact past multi-byte text.
    assert_eq!(
        find_matches("é ZÉ zé", "zé", plain, 10).matches,
        vec![3..6, 7..10]
    );
}

#[test]
fn the_cap_says_more_and_replace_ignores_it() {
    let text = "a".repeat(5);
    let r = find_matches(&text, "a", FindOptions::default(), 3);
    assert_eq!((r.matches.len(), r.capped), (3, true));
    assert_eq!(match_label(Some(0), 3, true), "1 of 3+");
    let exact = find_matches(&text, "a", FindOptions::default(), 5);
    assert!(!exact.capped);
    let big = "a".repeat(MAX_FIND_MATCHES + 5);
    let edits = replace_edits(&big, "a", "b", FindOptions::default(), None).unwrap();
    assert_eq!(edits.len(), MAX_FIND_MATCHES + 5);
}

#[test]
fn regex_mode_skips_empty_matches_and_reports_errors() {
    let re = FindOptions {
        regex: true,
        ..FindOptions::default()
    };
    assert_eq!(
        find_matches("a1b22", r"\d+", re, 10).matches,
        vec![1..2, 3..5]
    );
    assert!(find_matches("abc", "x*", re, 10).matches.is_empty());
    assert_eq!(find_matches("ab\ncd", "^c", re, 10).matches, vec![3..4]);
    let bad = find_matches("abc", "(", re, 10);
    assert!(bad.error.is_some() && bad.matches.is_empty());
    assert!(replace_edits("abc", "(", "x", re, None).is_err());
    let word = FindOptions {
        whole_word: true,
        ..re
    };
    assert_eq!(
        find_matches("cat catalog", "cat", word, 10).matches,
        vec![0..3]
    );
}

#[test]
fn replacement_templates_and_edits() {
    let g = [Some("ab"), Some("a"), None];
    assert_eq!(
        expand_replacement("[$1|$2|$&|$$|$9|$12]", &g),
        "[a||ab|$|$9|a2]"
    );
    let re = FindOptions {
        regex: true,
        ..FindOptions::default()
    };
    let edits = replace_edits("k=v x=y", r"(\w)=(\w)", "$2=$1", re, None).unwrap();
    assert_eq!(apply_edits("k=v x=y", &edits), "v=k y=x");
    // Only a real match is replaced; a stale one replaces nothing.
    let lit = FindOptions::default();
    let one = replace_edits("aa aa", "aa", "b", lit, Some(3..5)).unwrap();
    assert_eq!(
        one,
        vec![TextEdit {
            range: 3..5,
            text: "b".into()
        }]
    );
    assert!(
        replace_edits("aa aa", "aa", "b", lit, Some(1..3))
            .unwrap()
            .is_empty()
    );
    // Literal replacements are verbatim.
    let lit_edits = replace_edits("a", "a", "$&", lit, None).unwrap();
    assert_eq!(apply_edits("a", &lit_edits), "$&");
}

#[test]
fn landing_stepping_and_the_label() {
    let m = vec![2..3, 5..6, 9..10];
    assert_eq!(match_index_from(&m, 0, true), Some(0));
    assert_eq!(match_index_from(&m, 5, true), Some(1));
    assert_eq!(match_index_from(&m, 10, true), Some(0));
    assert_eq!(match_index_from(&m, 5, false), Some(0));
    assert_eq!(match_index_from(&m, 0, false), Some(2));
    assert_eq!(match_index_from(&[], 0, true), None);
    assert_eq!(step_match(3, Some(2), true), Some(0));
    assert_eq!(step_match(3, Some(0), false), Some(2));
    assert_eq!(step_match(3, None, false), Some(2));
    assert_eq!(step_match(3, Some(7), true), Some(0));
    assert_eq!(step_match(0, Some(0), true), None);
    assert_eq!(match_label(None, 0, false), "No results");
    assert_eq!(match_label(Some(0), 3, false), "1 of 3");
    assert_eq!(match_label(Some(9), 3, false), "3 of 3");
}
