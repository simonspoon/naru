//! Headless (GPUI TestPlatform) checks of the project's Git tab (task 2928):
//! the changed files of a temp repo in the right sections, stage / unstage
//! through the row buttons matching `git status`, discard asking first
//! (Cancel keeps the file, the danger button discards it), the bulk buttons,
//! the repo picker over a folder with two repos, the no-folder and not-a-repo
//! words; and the ported pure rules (`gitWorktree.ts`, `gitRepos.ts`,
//! `discardPlan`). Elements are found by the ids the live check reads.

mod common;

use gpui::{
    AppContext as _, Bounds, Entity, Modifiers, Pixels, TestAppContext, VisualTestContext,
    WindowHandle,
};
use gpui_component::Root;
use naru::core::{GitFile, GitRepo, Store};
use naru_desktop::Main;
use naru_desktop::data::Data;
use naru_desktop::git_view::status::{
    BadgeTone, DiscardItem, PLAN_LIST_MAX, Section, Target, badge_of, bulk_action, default_repo,
    discard_plan, effective_repo, entries_of, failure_prefix, repo_label, show_repo_picker,
    split_sections, status_word, tone_of,
};
use naru_desktop::layout::Layout;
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

/// A repo with one commit holding `a.txt` and `b.txt`.
fn repo(dir: &Path) {
    std::fs::create_dir_all(dir).unwrap();
    git(dir, &["init", "-q", "-b", "main"]);
    std::fs::write(dir.join("a.txt"), "a\n").unwrap();
    std::fs::write(dir.join("b.txt"), "b\n").unwrap();
    git(dir, &["add", "."]);
    git(dir, &["commit", "-q", "-m", "init"]);
}

fn porcelain(dir: &Path) -> String {
    git(dir, &["status", "--porcelain"])
}

/// Project 1 over `folder`; project 2 has no folder; project 3 over a plain
/// directory that is no repo.
fn seed(db: &Path, folder: &Path, plain: &Path) {
    let mut store = Store::open(db).unwrap();
    store
        .create_project("Alpha", None, None, Some(folder.to_str().unwrap()), None)
        .unwrap();
    store
        .create_project("Bare", None, None, None, None)
        .unwrap();
    store
        .create_project("Plain", None, None, Some(plain.to_str().unwrap()), None)
        .unwrap();
}

fn open(cx: &mut TestAppContext, db: &Path, dir: &Path, screen: &str) -> Shell {
    cx.executor().allow_parking();
    let layout = dir.join("layout.json");
    // Tall enough for the Untracked rows under the shell header and the
    // commit box (task 2942); the tab scrolls, but a test clicks without
    // scrolling.
    Layout {
        screen: screen.into(),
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
}

#[gpui::test]
fn the_working_tree_is_grouped_and_stage_unstage_discard_match_git(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let folder = tmp.path().join("repo");
    repo(&folder);
    std::fs::write(folder.join("a.txt"), "a changed\n").unwrap();
    std::fs::write(folder.join("new.txt"), "new\n").unwrap();
    let plain = tmp.path().join("plain");
    std::fs::create_dir_all(&plain).unwrap();
    let db = tmp.path().join("naru.db");
    seed(&db, &folder, &plain);
    let shell = open(cx, &db, tmp.path(), "projects/1/git");

    // Modified in Changes, untracked in Untracked, nothing staged.
    shell.wait_for(cx, "git-file-changes-a.txt");
    assert!(shell.has(cx, "git-file-untracked-new.txt"));
    assert!(shell.has(cx, "git-section-changes"));
    assert!(shell.has(cx, "git-section-untracked"));
    assert!(!shell.has(cx, "git-section-staged"));
    assert!(shell.has(cx, "git-branch"));
    shell.main.read_with(cx, |m, _| {
        let v = m.git().view(1).unwrap();
        assert_eq!(v.status.branch, "main");
        assert_eq!(v.files.len(), 2);
        // A lone repo: no picker.
        assert_eq!(m.git().repos(1).len(), 1);
    });
    assert!(!shell.has(cx, "git-repos"));

    // Stage the modified file: it moves to Staged, as git says.
    shell.click(cx, "git-stage-changes-a.txt");
    shell.wait_for(cx, "git-file-staged-a.txt");
    assert!(!shell.has(cx, "git-file-changes-a.txt"));
    assert!(
        porcelain(&folder).contains("M  a.txt"),
        "{}",
        porcelain(&folder)
    );

    // Unstage it again.
    shell.click(cx, "git-unstage-staged-a.txt");
    shell.wait_for(cx, "git-file-changes-a.txt");
    assert!(
        porcelain(&folder).contains(" M a.txt"),
        "{}",
        porcelain(&folder)
    );

    // Discard asks first; Cancel keeps the file.
    shell.click(cx, "git-discard-untracked-new.txt");
    shell.wait_for(cx, "git-confirm");
    shell.main.read_with(cx, |m, _| {
        let plan = m.git().pending(1).unwrap();
        assert_eq!(plan.title, "Delete untracked file?");
        assert_eq!(plan.confirm_label, "Delete file");
        assert_eq!(plan.paths, vec!["new.txt".to_string()]);
    });
    shell.click(cx, "git-confirm-cancel");
    shell.wait_gone(cx, "git-confirm");
    assert!(folder.join("new.txt").exists());

    // Confirmed, it is deleted; then the modified file is discarded too.
    shell.click(cx, "git-discard-untracked-new.txt");
    shell.wait_for(cx, "git-confirm-confirm");
    shell.click(cx, "git-confirm-confirm");
    shell.wait_gone(cx, "git-file-untracked-new.txt");
    assert!(!folder.join("new.txt").exists());
    shell.click(cx, "git-discard-changes-a.txt");
    shell.wait_for(cx, "git-confirm-confirm");
    shell.main.read_with(cx, |m, _| {
        assert_eq!(
            m.git().pending(1).unwrap().title,
            "Discard changes to 1 file?"
        );
    });
    shell.click(cx, "git-confirm-confirm");
    shell.wait_for(cx, "git-clean");
    assert_eq!(porcelain(&folder), "");
    assert_eq!(
        std::fs::read_to_string(folder.join("a.txt")).unwrap(),
        "a\n"
    );

    // Bulk: a change made outside shows on the next read (here: a db
    // change); Stage all stages it, Unstage all takes it back.
    std::fs::write(folder.join("b.txt"), "b changed\n").unwrap();
    std::fs::write(folder.join("c.txt"), "c\n").unwrap();
    {
        let mut store = Store::open(&db).unwrap();
        store
            .create_project("Poke", None, None, None, None)
            .unwrap();
    }
    shell.wait_for(cx, "git-bulk-changes");
    shell.click(cx, "git-bulk-changes");
    shell.wait_for(cx, "git-file-staged-c.txt");
    assert!(shell.has(cx, "git-file-staged-b.txt"));
    let st = porcelain(&folder);
    assert!(st.contains("M  b.txt") && st.contains("A  c.txt"), "{st}");
    shell.click(cx, "git-bulk-staged");
    shell.wait_for(cx, "git-file-untracked-c.txt");
    assert!(shell.has(cx, "git-file-changes-b.txt"));
    assert!(shell.main.read_with(cx, |m, _| m.git().alert(1).is_none()));
}

#[gpui::test]
fn the_keys_button_and_the_question_mark_key_show_the_keys_sheet(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let folder = tmp.path().join("repo");
    repo(&folder);
    std::fs::write(folder.join("a.txt"), "a changed\n").unwrap();
    let plain = tmp.path().join("plain");
    std::fs::create_dir_all(&plain).unwrap();
    let db = tmp.path().join("naru.db");
    seed(&db, &folder, &plain);
    let shell = open(cx, &db, tmp.path(), "projects/1/git");
    let open_now = |cx: &mut TestAppContext| shell.main.read_with(cx, |m, _| m.git_keys_open());

    // The button opens and closes the sheet.
    shell.wait_for(cx, "git-keys-button");
    assert!(!shell.has(cx, "git-keys-pop"));
    shell.click(cx, "git-keys-button");
    shell.wait_for(cx, "git-keys-pop");
    shell.click(cx, "git-keys-button");
    shell.wait_gone(cx, "git-keys-pop");

    // The click left focus on the screen: ? opens it, Escape closes it.
    cx.simulate_keystrokes(shell.window.into(), "?");
    shell.wait_for(cx, "git-keys-pop");
    cx.simulate_keystrokes(shell.window.into(), "escape");
    shell.wait_gone(cx, "git-keys-pop");
    // ? again, and in History too.
    shell.click(cx, "git-mode-history");
    cx.simulate_keystrokes(shell.window.into(), "?");
    shell.wait_for(cx, "git-keys-pop");
    cx.simulate_keystrokes(shell.window.into(), "?");
    shell.wait_gone(cx, "git-keys-pop");
    shell.click(cx, "git-mode-tree");

    // Typing ? in a box types it, the sheet stays shut.
    shell.wait_for(cx, "git-files-filter");
    shell.click(cx, "git-files-filter");
    cx.simulate_keystrokes(shell.window.into(), "?");
    shell.wait(cx, "the filter to read ?", |s, cx| {
        s.main.read_with(cx, |m, _| m.git_filter(1) == "?")
    });
    assert!(!open_now(cx));
}

#[gpui::test]
fn the_repo_picker_switches_between_repos(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let folder = tmp.path().join("multi");
    repo(&folder);
    let nested = folder.join("libs/inner");
    repo(&nested);
    std::fs::write(nested.join("only-inner.txt"), "x\n").unwrap();
    let plain = tmp.path().join("plain");
    std::fs::create_dir_all(&plain).unwrap();
    let db = tmp.path().join("naru.db");
    seed(&db, &folder, &plain);
    let shell = open(cx, &db, tmp.path(), "projects/1/git");

    // The folder's own repo is the default; the nested one is untracked in it.
    shell.wait_for(cx, "git-repos");
    assert!(shell.has(cx, "git-repo-."));
    assert!(shell.has(cx, "git-repo-libs/inner"));
    shell
        .main
        .read_with(cx, |m, _| assert_eq!(m.git().repo(1), Some(".")));
    shell.click(cx, "git-repo-libs/inner");
    shell.wait_for(cx, "git-file-untracked-only-inner.txt");
    shell.main.read_with(cx, |m, _| {
        assert_eq!(m.git().repo(1), Some("libs/inner"));
        assert!(m.git().dir(1).unwrap().ends_with("libs/inner"));
    });
}

#[gpui::test]
fn no_folder_and_not_a_repo_say_so(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let folder = tmp.path().join("repo");
    repo(&folder);
    let plain = tmp.path().join("plain");
    std::fs::create_dir_all(&plain).unwrap();
    let db = tmp.path().join("naru.db");
    seed(&db, &folder, &plain);
    let shell = open(cx, &db, tmp.path(), "projects/2/git");
    shell.wait_for(cx, "git-empty");
    drop(shell);
    let shell = open(cx, &db, tmp.path(), "projects/3/git");
    shell.wait_for(cx, "git-empty");
    shell
        .main
        .read_with(cx, |m, _| assert!(m.git().view(3).is_none()));
}

// ---- the pure rules ----

fn file(status: &str, path: &str) -> GitFile {
    GitFile {
        status: status.into(),
        path: path.into(),
        orig_path: None,
        submodule: false,
    }
}

#[test]
fn entries_land_in_the_web_sections() {
    let s = |st: &str| -> Vec<Section> {
        entries_of(&file(st, "p"))
            .iter()
            .map(|e| e.section)
            .collect()
    };
    assert_eq!(s("M."), vec![Section::Staged]);
    assert_eq!(s(".M"), vec![Section::Changes]);
    assert_eq!(s("MM"), vec![Section::Staged, Section::Changes]);
    assert_eq!(s("??"), vec![Section::Untracked]);
    assert_eq!(s("UU"), vec![Section::Conflicts]);
    assert_eq!(s("AA"), vec![Section::Conflicts]);
    assert_eq!(s("DD"), vec![Section::Conflicts]);
    assert_eq!(s(".."), vec![Section::Changes]);
    let all = split_sections(&[file(".M", "a"), file("??", "b"), file("A.", "c")]);
    let keys: Vec<(Section, usize)> = all.iter().map(|(k, e)| (*k, e.len())).collect();
    assert_eq!(
        keys,
        vec![
            (Section::Conflicts, 0),
            (Section::Staged, 1),
            (Section::Changes, 1),
            (Section::Untracked, 1)
        ]
    );
}

#[test]
fn words_and_badges_are_the_webs() {
    let e = |st: &str, i: usize| entries_of(&file(st, "p"))[i].clone();
    assert_eq!(status_word(&e("M.", 0)), "modified");
    assert_eq!(status_word(&e("RD", 1)), "deleted");
    assert_eq!(status_word(&e("T.", 0)), "type changed");
    assert_eq!(status_word(&e("??", 0)), "untracked");
    assert_eq!(status_word(&e("UD", 0)), "deleted by them");
    assert_eq!(status_word(&e("AU", 0)), "added by us");
    assert_eq!(status_word(&e("X.", 0)), "X");
    assert_eq!(badge_of(&e("??", 0)), 'U');
    assert_eq!(badge_of(&e("UU", 0)), '!');
    assert_eq!(badge_of(&e("A.", 0)), 'A');
    // The tones `.git-wt-badge.tone-*` colours (`gitWorktree.ts` `TONES`).
    assert_eq!(tone_of(&e("M.", 0)), BadgeTone::Modified);
    assert_eq!(tone_of(&e("A.", 0)), BadgeTone::Added);
    assert_eq!(tone_of(&e("R.", 0)), BadgeTone::Renamed);
    assert_eq!(tone_of(&e("C.", 0)), BadgeTone::Copied);
    assert_eq!(tone_of(&e("T.", 0)), BadgeTone::Typechange);
    assert_eq!(tone_of(&e("??", 0)), BadgeTone::Untracked);
    assert_eq!(tone_of(&e("UU", 0)), BadgeTone::Conflict);
    assert_eq!(tone_of(&e("X.", 0)), BadgeTone::Unknown);
}

#[test]
fn the_repo_picker_rules_are_gitrepos_ts() {
    let r = |p: &str, b: Option<&str>| GitRepo {
        path: p.into(),
        branch: b.map(String::from),
    };
    assert_eq!(default_repo(&[]), None);
    assert_eq!(
        default_repo(&[r("a", None), r(".", None)]).as_deref(),
        Some(".")
    );
    assert_eq!(
        default_repo(&[r("b", None), r("a", None)]).as_deref(),
        Some("b")
    );
    let repos = [r(".", Some("main")), r("libs/x", None)];
    assert_eq!(
        effective_repo(&repos, Some("libs/x")).as_deref(),
        Some("libs/x")
    );
    assert_eq!(effective_repo(&repos, Some("gone")).as_deref(), Some("."));
    assert_eq!(effective_repo(&repos, None).as_deref(), Some("."));
    assert!(show_repo_picker(&repos));
    assert!(!show_repo_picker(&repos[..1]));
    assert_eq!(repo_label(&repos[0]), ". (main)");
    assert_eq!(repo_label(&repos[1]), "libs/x");
}

#[test]
fn bulk_buttons_speak_for_the_repo_only_without_conflicts() {
    let paths = vec!["a".to_string()];
    assert_eq!(
        bulk_action(Section::Changes, &paths, false),
        Some(("Stage all".into(), Target::All))
    );
    assert_eq!(
        bulk_action(Section::Staged, &paths, false),
        Some(("Unstage all".into(), Target::All))
    );
    assert_eq!(
        bulk_action(Section::Untracked, &paths, false),
        Some(("Stage all".into(), Target::Paths(paths.clone())))
    );
    assert_eq!(
        bulk_action(Section::Changes, &paths, true),
        Some(("Stage all".into(), Target::Paths(paths.clone())))
    );
    assert_eq!(bulk_action(Section::Conflicts, &paths, false), None);
}

#[test]
fn the_discard_plan_is_the_webs() {
    let item = |p: &str, untracked: bool, folder: bool, also: bool| DiscardItem {
        path: p.into(),
        untracked,
        folder,
        also_staged: also,
    };
    let p = discard_plan(&[item("a", false, false, false)], "/w", "main");
    assert_eq!(p.title, "Discard changes to 1 file?");
    assert_eq!(p.confirm_label, "Discard file");
    assert_eq!(
        p.consequences,
        vec!["The working tree copy is reset to the staged version. Staged changes are kept."]
    );
    assert_eq!(p.irreversible, "This cannot be undone.");
    let p = discard_plan(&[item("a", false, false, true)], "/w", "main");
    assert_eq!(
        p.consequences[1],
        "This file also has staged changes: only its unstaged edits are lost; the staged ones are kept."
    );
    let p = discard_plan(
        &[item("a", true, false, false), item("b", true, false, false)],
        "/w",
        "m",
    );
    assert_eq!(p.title, "Delete 2 untracked files?");
    assert_eq!(p.confirm_label, "Delete 2 files");
    assert_eq!(
        p.consequences,
        vec!["2 untracked files are deleted from disk."]
    );
    let p = discard_plan(&[item("d/", true, true, false)], "/w", "m");
    assert_eq!(p.title, "Delete untracked folder?");
    assert_eq!(
        p.consequences,
        vec!["The untracked folder and everything in it is deleted from disk."]
    );
    let p = discard_plan(
        &[
            item("a", false, false, false),
            item("b", true, false, false),
        ],
        "/w",
        "m",
    );
    assert_eq!(p.title, "Discard 2 items?");
    assert_eq!(p.confirm_label, "Discard 2 items");
    let many: Vec<DiscardItem> = (0..13)
        .map(|i| item(&format!("f{i}"), false, false, false))
        .collect();
    let p = discard_plan(&many, "/w", "m");
    assert_eq!(p.listed.len(), PLAN_LIST_MAX);
    assert_eq!(p.more, 3);
    assert_eq!(p.paths.len(), 13);
}

#[test]
fn failure_prefixes_are_the_webs() {
    assert_eq!(
        failure_prefix("stage", &Target::All, "/w"),
        "Could not stage all changes in /w:"
    );
    assert_eq!(
        failure_prefix("unstage", &Target::All, "/w"),
        "Could not unstage all staged files in /w:"
    );
    assert_eq!(
        failure_prefix("discard", &Target::Paths(vec!["a".into()]), "/w"),
        "Could not discard changes to 1 file in /w:"
    );
    assert_eq!(
        failure_prefix("delete", &Target::Paths(vec!["a".into(), "b".into()]), "/w"),
        "Could not delete 2 items in /w:"
    );
}
