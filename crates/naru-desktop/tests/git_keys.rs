//! The Git tab's list keys (task 3000): the pure rules ported from
//! `gitSearch.ts` (`gitKeyAction`, `stepIndex`) and the item lists, then
//! headless over temp repos: `j` / `k` / arrows through the working tree
//! (headers included, clamped), Enter opening a file and Escape closing its
//! diff, `[` `]`, a section collapsing on Enter, `/` and Escape with the files
//! filter, History's commit, file and diff levels, and the Refs panel's rows,
//! Enter picking a worktree and Escape returning to the content. Elements are
//! found by the ids the live check reads.

mod common;

use gpui::{
    AppContext as _, Bounds, Entity, Modifiers, Pixels, TestAppContext, VisualTestContext,
    WindowHandle,
};
use gpui_component::Root;
use naru::core::{GitFile, Store};
use naru_desktop::Main;
use naru_desktop::data::Data;
use naru_desktop::git_view::nav::{Action, Cur, file_items, key_action, step_index, tree_items};
use naru_desktop::git_view::status::{GIT_KEYS, Section, entries_of};
use naru_desktop::git_view::tree::{Row, section_rows};
use naru_desktop::layout::Layout;
use std::collections::HashSet;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

struct Shell {
    window: WindowHandle<Root>,
    main: Entity<Main>,
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

/// A repo with two commits: `a.txt` and `b.txt`, then `a.txt` changed and
/// `c.txt` added.
fn repo(dir: &Path) {
    std::fs::create_dir_all(dir).unwrap();
    git(dir, &["init", "-q", "-b", "main"]);
    std::fs::write(dir.join("a.txt"), "a\n").unwrap();
    std::fs::write(dir.join("b.txt"), "b\n").unwrap();
    git(dir, &["add", "."]);
    git(dir, &["commit", "-q", "-m", "init"]);
    std::fs::write(dir.join("a.txt"), "a two\n").unwrap();
    std::fs::write(dir.join("c.txt"), "c\n").unwrap();
    git(dir, &["add", "."]);
    git(dir, &["commit", "-q", "-m", "second"]);
}

fn seed(db: &Path, folder: &Path) {
    let mut store = Store::open(db).unwrap();
    store
        .create_project("Alpha", None, None, Some(folder.to_str().unwrap()), None)
        .unwrap();
}

fn open(cx: &mut TestAppContext, db: &Path, dir: &Path) -> Shell {
    cx.executor().allow_parking();
    let layout = dir.join("layout.json");
    Layout {
        screen: "projects/1/git".into(),
        window: Some(naru_desktop::layout::Rect {
            x: 0.,
            y: 0.,
            w: 1000.,
            h: 800.,
        }),
        ..Layout::default()
    }
    .save(&layout)
    .unwrap();
    let (window, main) = cx.update(|cx| {
        gpui_component::init(cx);
        common::open_main(cx, Data::open(db.to_path_buf()), layout).expect("open the main window")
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

    fn has(&self, cx: &mut TestAppContext, id: &str) -> bool {
        self.find(cx, id).is_some()
    }

    fn wait_for(&self, cx: &mut TestAppContext, id: &str) {
        let id = id.to_string();
        self.wait(cx, &id.clone(), move |s, cx| s.has(cx, &id));
    }

    fn wait_gone(&self, cx: &mut TestAppContext, id: &str) {
        let id = id.to_string();
        self.wait(cx, &format!("{id} to go"), move |s, cx| !s.has(cx, &id));
    }

    /// Presses keys (GPUI keystroke syntax) and lets the tab settle.
    fn press(&self, cx: &mut TestAppContext, keys: &str) {
        cx.simulate_keystrokes(self.window.into(), keys);
        cx.run_until_parked();
    }

    fn cursor(&self, cx: &mut TestAppContext) -> Option<Cur> {
        self.main.read_with(cx, |m, _| m.git_cursor(1).cloned())
    }

    fn wait_cursor(&self, cx: &mut TestAppContext, want: Option<Cur>) {
        self.wait(cx, &format!("the cursor to be {want:?}"), move |s, cx| {
            s.cursor(cx) == want
        });
    }
}

fn file(path: &str, status: &str) -> GitFile {
    GitFile {
        path: path.into(),
        orig_path: None,
        status: status.into(),
        submodule: false,
    }
}

fn changes(path: &str) -> Cur {
    Cur::File(Section::Changes, path.into())
}

#[test]
fn the_key_rules_are_the_webs() {
    // gitKeyAction.
    for (k, a) in [
        ("ArrowDown", Action::Down),
        ("j", Action::Down),
        ("ArrowUp", Action::Up),
        ("k", Action::Up),
        ("Escape", Action::Back),
        ("ArrowLeft", Action::Back),
        ("/", Action::Search),
        ("[", Action::PrevFile),
        ("]", Action::NextFile),
        ("?", Action::Help),
    ] {
        assert_eq!(key_action(k), Some(a), "{k}");
    }
    for k in ["Enter", "x", "ArrowRight", "J", "Tab"] {
        assert_eq!(key_action(k), None, "{k}");
    }
    // stepIndex.
    assert_eq!(step_index(-1, 0, 1), -1);
    assert_eq!(step_index(3, 0, -1), -1);
    assert_eq!(step_index(-1, 4, 1), 0);
    assert_eq!(step_index(-1, 4, -1), 3);
    assert_eq!(step_index(0, 4, -1), 0);
    assert_eq!(step_index(3, 4, 1), 3);
    assert_eq!(step_index(1, 4, 1), 2);
    assert_eq!(step_index(2, 4, -1), 1);
}

#[test]
fn the_items_are_headers_then_rows_and_files_skip_the_headers() {
    let mut entries = Vec::new();
    for (p, s) in [("a.txt", " M"), ("d/b.txt", " M"), ("d/c.txt", " M")] {
        entries.extend(entries_of(&file(p, s)));
    }
    let tree = section_rows(
        Section::Changes,
        &entries,
        true,
        &HashSet::new(),
        false,
        500,
    );
    assert!(matches!(tree.rows[0], Row::Dir { .. }));
    let items = tree_items(&[
        (Section::Changes, true, tree.rows.clone()),
        (
            Section::Untracked,
            true,
            section_rows(
                Section::Untracked,
                &entries_of(&file("n.txt", "??")),
                false,
                &HashSet::new(),
                false,
                500,
            )
            .rows,
        ),
    ]);
    assert_eq!(
        items,
        vec![
            Cur::Section(Section::Changes),
            Cur::Dir(Section::Changes, "d/".into()),
            changes("d/b.txt"),
            changes("d/c.txt"),
            changes("a.txt"),
            Cur::Section(Section::Untracked),
            Cur::File(Section::Untracked, "n.txt".into()),
        ]
    );
    assert_eq!(
        file_items(&items),
        vec![
            changes("d/b.txt"),
            changes("d/c.txt"),
            changes("a.txt"),
            Cur::File(Section::Untracked, "n.txt".into()),
        ]
    );
    // A closed section keeps its header and drops its rows.
    let closed = tree_items(&[(Section::Changes, false, tree.rows)]);
    assert_eq!(closed, vec![Cur::Section(Section::Changes)]);
}

#[test]
fn the_sheet_lists_the_list_keys_the_desktop_honours() {
    let keys: Vec<&str> = GIT_KEYS.iter().map(|(k, _)| *k).collect();
    for k in ["↑ ↓  or  k j", "Enter", "Esc  or  ←", "/", "[  ]", "?"] {
        assert!(keys.contains(&k), "{k}");
    }
    // Not honoured: the branch filter and a branch / stash pick.
    assert!(!keys.contains(&"Refs panel: /"));
    assert!(!keys.contains(&"Refs panel: Enter"));
}

#[gpui::test]
fn the_working_tree_keys_move_open_and_go_back(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let folder = tmp.path().join("repo");
    repo(&folder);
    std::fs::write(folder.join("a.txt"), "a changed\n").unwrap();
    std::fs::write(folder.join("b.txt"), "b changed\n").unwrap();
    std::fs::write(folder.join("new.txt"), "new\n").unwrap();
    let db = tmp.path().join("naru.db");
    seed(&db, &folder);
    let shell = open(cx, &db, tmp.path());
    shell.wait_for(cx, "git-file-untracked-new.txt");

    // The click on the header leaves focus on the screen: j lands on the
    // first item, a section header; the next on its first file.
    shell.click(cx, "git-branch");
    assert_eq!(shell.cursor(cx), None);
    shell.press(cx, "j");
    shell.wait_cursor(cx, Some(Cur::Section(Section::Changes)));
    shell.press(cx, "j");
    shell.wait_cursor(cx, Some(changes("a.txt")));
    shell.press(cx, "down");
    shell.wait_cursor(cx, Some(changes("b.txt")));
    shell.press(cx, "k");
    shell.wait_cursor(cx, Some(changes("a.txt")));
    shell.press(cx, "up up up");
    shell.wait_cursor(cx, Some(Cur::Section(Section::Changes)));
    // Clamped at the end.
    shell.press(cx, "j j j j j j j");
    shell.wait_cursor(cx, Some(Cur::File(Section::Untracked, "new.txt".into())));

    // Enter on a section header folds it; again opens it.
    shell.press(cx, "k");
    shell.wait_cursor(cx, Some(Cur::Section(Section::Untracked)));
    shell.press(cx, "enter");
    shell.wait_gone(cx, "git-file-untracked-new.txt");
    shell.press(cx, "enter");
    shell.wait_for(cx, "git-file-untracked-new.txt");

    // Enter on a file opens its diff and hands focus to it.
    shell.press(cx, "k");
    shell.wait_cursor(cx, Some(changes("b.txt")));
    shell.press(cx, "enter");
    shell.wait(cx, "b.txt to be picked", |s, cx| {
        s.main.read_with(cx, |m, _| {
            m.git_list_selection(1)
                .is_some_and(|s| s.primary == "b.txt")
        })
    });
    shell.wait_for(cx, "git-diff-split");
    // Focus is on the diff: Escape closes it and puts the cursor on its row.
    shell.press(cx, "escape");
    shell.wait_for(cx, "git-diff-empty");
    assert_eq!(shell.cursor(cx), Some(changes("b.txt")));
    assert!(
        shell
            .main
            .read_with(cx, |m, _| m.git_list_selection(1).is_none())
    );

    // [ and ] open the previous / next changed file, headers skipped; with
    // nothing open ] opens the first.
    let picked = |shell: &Shell, cx: &mut TestAppContext, section: Section, path: &str| {
        let path = path.to_string();
        shell.wait(cx, &format!("{path} to be picked"), move |s, cx| {
            s.main.read_with(cx, |m, _| {
                m.git_list_selection(1)
                    .is_some_and(|s| s.section == section && s.primary == path)
            })
        });
    };
    shell.press(cx, "]");
    picked(&shell, cx, Section::Changes, "a.txt");
    shell.press(cx, "]");
    picked(&shell, cx, Section::Changes, "b.txt");
    shell.press(cx, "]");
    picked(&shell, cx, Section::Untracked, "new.txt");
    shell.press(cx, "[");
    picked(&shell, cx, Section::Changes, "b.txt");
    shell.press(cx, "[");
    picked(&shell, cx, Section::Changes, "a.txt");
    // Clamped: [ on the first stays.
    shell.press(cx, "[");
    assert!(shell.main.read_with(cx, |m, _| {
        m.git_list_selection(1)
            .is_some_and(|s| s.primary == "a.txt")
    }));

    // / focuses the filter, where keys type; Escape hands focus to the list.
    shell.press(cx, "escape");
    shell.click(cx, "git-branch");
    shell.press(cx, "/");
    // Keys type while in the box: ? does not open the sheet.
    shell.press(cx, "?");
    shell.wait(cx, "the filter to read ?", |s, cx| {
        s.main.read_with(cx, |m, _| m.git_filter(1) == "?")
    });
    assert!(!shell.main.read_with(cx, |m, _| m.git_keys_open()));
    shell.press(cx, "backspace b");
    shell.wait(cx, "the filter to read b", |s, cx| {
        s.main.read_with(cx, |m, _| m.git_filter(1) == "b")
    });
    shell.press(cx, "escape");
    shell.wait(cx, "a cursor on the list", |s, cx| s.cursor(cx).is_some());
    // Typing is over: j moves, the filter keeps its text.
    shell.press(cx, "j");
    shell.run_filter_check(cx);
}

impl Shell {
    fn run_filter_check(&self, cx: &mut TestAppContext) {
        assert_eq!(
            self.main.read_with(cx, |m, _| m.git_filter(1).to_string()),
            "b"
        );
    }
}

#[gpui::test]
fn history_keys_walk_commit_file_and_diff_and_back(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let folder = tmp.path().join("repo");
    repo(&folder);
    let db = tmp.path().join("naru.db");
    seed(&db, &folder);
    let shell = open(cx, &db, tmp.path());
    shell.wait_for(cx, "git-mode-history");
    shell.click(cx, "git-mode-history");
    let hashes = || -> Vec<String> {
        git(&folder, &["log", "--format=%H"])
            .lines()
            .map(String::from)
            .collect()
    };
    let newest = hashes()[0].clone();
    shell.wait_for(cx, &format!("git-commit-{newest}"));

    // j lands on the newest commit; Enter opens it and moves to its first file.
    shell.click(cx, "git-history");
    shell.press(cx, "j");
    shell.wait_cursor(cx, Some(Cur::Commit(newest.clone())));
    shell.press(cx, "enter");
    shell.wait(cx, "the commit's files", |s, cx| {
        s.main.read_with(cx, |m, _| {
            m.git_history_files(1).is_some_and(|f| !f.is_empty())
        })
    });
    let files = shell
        .main
        .read_with(cx, |m, _| m.git_history_files(1).unwrap());
    assert_eq!(files, vec!["a.txt".to_string(), "c.txt".to_string()]);
    shell.wait_cursor(cx, Some(Cur::CommitFile("a.txt".into())));
    // Left is back a level from the detail: the commit closes.
    shell.press(cx, "left");
    shell.wait_cursor(cx, Some(Cur::Commit(newest.clone())));
    assert_eq!(
        shell
            .main
            .read_with(cx, |m, _| m.git_history_selected(1).map(String::from)),
        None
    );
    // Left on the commit list is not ours.
    shell.press(cx, "left");
    shell.wait_cursor(cx, Some(Cur::Commit(newest.clone())));

    // Open again, step to the second file, open it: its diff takes focus.
    shell.press(cx, "enter");
    shell.wait_cursor(cx, Some(Cur::CommitFile("a.txt".into())));
    shell.press(cx, "j");
    shell.wait_cursor(cx, Some(Cur::CommitFile("c.txt".into())));
    shell.press(cx, "j");
    shell.wait_cursor(cx, Some(Cur::CommitFile("c.txt".into())));
    shell.press(cx, "enter");
    shell.wait(cx, "c.txt's diff", |s, cx| {
        s.main
            .read_with(cx, |m, _| m.git_history_file(1) == Some("c.txt"))
    });
    // [ steps back to a.txt.
    shell.press(cx, "[");
    shell.wait(cx, "a.txt's diff", |s, cx| {
        s.main
            .read_with(cx, |m, _| m.git_history_file(1) == Some("a.txt"))
    });
    // Escape: diff -> its file row (the commit stays), then file -> commit row.
    shell.press(cx, "escape");
    shell.wait(cx, "the diff to close", |s, cx| {
        s.main.read_with(cx, |m, _| m.git_history_file(1).is_none())
    });
    assert!(
        shell
            .main
            .read_with(cx, |m, _| m.git_history_selected(1).is_some())
    );
    shell.press(cx, "escape");
    shell.wait_cursor(cx, Some(Cur::Commit(newest)));
    assert!(
        shell
            .main
            .read_with(cx, |m, _| m.git_history_selected(1).is_none())
    );

    // / focuses the search box, where ? types instead of showing the sheet.
    shell.press(cx, "/");
    shell.press(cx, "?");
    shell.press(cx, "escape");
    assert!(!shell.main.read_with(cx, |m, _| m.git_keys_open()));
}

#[gpui::test]
fn refs_panel_keys_move_pick_a_worktree_and_return(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let folder = tmp.path().join("repo");
    repo(&folder);
    let wt = tmp.path().join("wt");
    git(
        &folder,
        &["worktree", "add", "-q", wt.to_str().unwrap(), "-b", "side"],
    );
    let db = tmp.path().join("naru.db");
    seed(&db, &folder);
    let shell = open(cx, &db, tmp.path());
    shell.wait_for(cx, "git-refs-toggle");
    shell.click(cx, "git-refs-toggle");
    shell.wait_for(cx, "git-refs");
    shell.wait(cx, "a worktree row", |s, cx| {
        s.main.read_with(cx, |m, _| {
            m.refs_of(1).is_some_and(|r| r.data.worktrees.len() == 2)
        })
    });
    // Opening the panel puts the cursor on the worktree in effect.
    let is_worktree = |c: Option<Cur>| matches!(c, Some(Cur::Ref(k)) if k.starts_with("worktree:"));
    shell.wait(cx, "the cursor in the panel", |s, cx| {
        is_worktree(s.cursor(cx))
    });
    shell.click(cx, "git-refs-branches");
    // Up from there walks the stash-less rows: stashes none, branches above.
    shell.press(cx, "k");
    shell.wait(
        cx,
        "a branch row",
        |s, cx| matches!(s.cursor(cx), Some(Cur::Ref(k)) if k.starts_with("branch:")),
    );
    shell.press(cx, "j");
    shell.wait(cx, "back on a worktree", |s, cx| is_worktree(s.cursor(cx)));
    // Down to the linked worktree and Enter: it is the one the tab reads.
    shell.press(cx, "j");
    shell.wait(cx, "the linked worktree row", |s, cx| {
        matches!(s.cursor(cx), Some(Cur::Ref(k)) if k.starts_with("worktree:") && k.ends_with("/wt"))
    });
    shell.press(cx, "enter");
    shell.wait(cx, "the worktree to be picked", |s, cx| {
        s.main.read_with(cx, |m, _| {
            m.git().worktree(1).is_some_and(|w| w.ends_with("/wt"))
        })
    });
    // Escape returns to the content; the panel stays.
    shell.press(cx, "escape");
    shell.wait_cursor(cx, None);
    assert!(shell.has(cx, "git-refs"));
}
