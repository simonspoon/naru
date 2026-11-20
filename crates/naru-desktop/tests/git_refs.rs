//! Headless (GPUI TestPlatform) checks of the Git tab's Refs panel (task
//! 2933): the rows of a temp repo, create / switch (with the main-checkout
//! confirm and the stash-and-switch offer) / rename / delete (merged, and the
//! unmerged refusal then a forced delete), stash push / apply / pop / drop
//! with their confirms, the worktrees list; and the ported pure rules
//! (`gitRefs.ts`, `gitActions.ts`), mirroring `gitRefs.test.ts`. Elements are
//! found by the ids the live check reads.

use gpui::{
    AppContext as _, Bounds, Entity, Modifiers, Pixels, TestAppContext, VisualTestContext,
    WindowHandle,
};
use gpui_component::Root;
use naru::core::git::RefErr;
use naru::core::{GitBranch, GitBranchKind, GitStash, GitStatus, GitWorktree, Store};
use naru_desktop::Main;
use naru_desktop::data::Data;
use naru_desktop::git_view::refs::{
    Job, NewBranchSource, RefCtx, RefVerb, SwitchInfo, branch_name_problem, branch_target_line,
    busy_text, create_switch_plan, default_switch, delete_branch_plan, delete_reason, drop_plan,
    failure_prefix, is_unborn, new_branch_reason, new_branch_title, offers_stash_switch,
    operation_reason, ref_ctx_of, ref_label, rename_reason, stash_apply_reason,
    stash_message_problem, stash_push_reason, stash_target_line, switch_plan, switch_reason,
    switch_to_it_reason, write_off_reason,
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

fn head(dir: &Path) -> String {
    git(dir, &["symbolic-ref", "--short", "HEAD"])
        .trim()
        .to_string()
}

fn branches(dir: &Path) -> Vec<String> {
    git(dir, &["branch", "--format=%(refname:short)"])
        .lines()
        .map(String::from)
        .collect()
}

fn stashes(dir: &Path) -> usize {
    git(dir, &["stash", "list"]).lines().count()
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
        // Tall enough for the stash rows under the shell header (task 2942),
        // as tests/git.rs.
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
        naru_desktop::open_main(cx, Data::open(db.to_path_buf()), layout)
            .expect("open the main window")
    });
    let shell = Shell { window, main };
    // The panel is hidden until the header's toggle is pressed.
    shell.wait_for(cx, "git-refs-toggle");
    shell.click(cx, "git-refs-toggle");
    shell.wait_for(cx, "git-refs");
    shell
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
        let deadline = Instant::now() + Duration::from_secs(15);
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

    /// Waits for `id`, then clicks it.
    fn press(&self, cx: &mut TestAppContext, id: &str) {
        self.wait_for(cx, id);
        self.click(cx, id);
    }

    fn type_text(&self, cx: &mut TestAppContext, text: &str) {
        cx.simulate_input(self.window.into(), text);
    }

    /// The Refs panel's confirm title, once one is open.
    fn confirm_title(&self, cx: &mut TestAppContext) -> String {
        self.wait_for(cx, "git-ref-confirm");
        self.main.read_with(cx, |m, _| {
            m.refs_of(1)
                .and_then(|r| r.confirm_title().map(String::from))
                .expect("a confirm is open")
        })
    }
}

#[gpui::test]
fn branches_are_listed_and_create_switch_rename_delete_match_git(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let folder = tmp.path().join("repo");
    repo(&folder);
    let db = tmp.path().join("naru.db");
    seed(&db, &folder);
    let shell = open(cx, &db, tmp.path());

    // The panel, its headings and the current branch's row.
    shell.wait_for(cx, "git-branch-row-main");
    for id in [
        "git-refs",
        "git-refs-branches",
        "git-refs-stashes",
        "git-refs-worktrees",
        "git-branch-new",
        "git-stash-push",
        "git-branch-switch-main",
    ] {
        assert!(shell.has(cx, id), "{id}");
    }
    let wt_path = shell.main.read_with(cx, |m, _| {
        let r = m.refs_of(1).unwrap();
        assert_eq!(r.data.branches.len(), 1);
        assert_eq!(r.data.worktrees.len(), 1);
        r.data.worktrees[0].path.clone()
    });
    assert!(shell.has(cx, &format!("git-worktree-row-{wt_path}")));

    // A name git would refuse shows its problem and the submit button is off.
    shell.click(cx, "git-branch-new");
    shell.wait_for(cx, "git-form");
    for id in [
        "git-form-input",
        "git-form-switch",
        "git-form-cancel",
        "git-form-submit",
    ] {
        assert!(shell.has(cx, id), "{id}");
    }
    shell.type_text(cx, "main");
    shell.wait_for(cx, "git-form-problem");
    shell.click(cx, "git-form-submit");
    shell.wait(cx, "a moment", |_, _| true);
    assert!(shell.has(cx, "git-form"), "a refused name keeps the form");
    assert_eq!(branches(&folder), ["main"]);
    shell.click(cx, "git-form-cancel");
    shell.wait_gone(cx, "git-form");

    // Create with "Switch to it" turned off: the branch exists, HEAD stays.
    shell.click(cx, "git-branch-new");
    shell.wait_for(cx, "git-form");
    shell.type_text(cx, "feat/one");
    shell.wait_gone(cx, "git-form-problem");
    shell.click(cx, "git-form-switch");
    shell.click(cx, "git-form-submit");
    shell.wait_for(cx, "git-branch-row-feat/one");
    assert_eq!(branches(&folder), ["feat/one", "main"]);
    assert_eq!(head(&folder), "main");

    // Switching from the main checkout asks first; Escape says no.
    shell.click(cx, "git-branch-switch-feat/one");
    assert_eq!(shell.confirm_title(cx), "Switch to feat/one?");
    cx.simulate_keystrokes(shell.window.into(), "escape");
    shell.wait_gone(cx, "git-ref-confirm");
    assert_eq!(head(&folder), "main");
    shell.click(cx, "git-branch-switch-feat/one");
    shell.press(cx, "git-ref-confirm-cancel");
    shell.wait_gone(cx, "git-ref-confirm");
    assert_eq!(head(&folder), "main");
    shell.click(cx, "git-branch-switch-feat/one");
    shell.press(cx, "git-ref-confirm-confirm");
    shell.wait(cx, "HEAD on feat/one", |_, _| head(&folder) == "feat/one");
    shell.wait(cx, "the view on feat/one", |_, cx| {
        shell.main.read_with(cx, |m, _| {
            m.git()
                .view(1)
                .is_some_and(|v| v.status.branch == "feat/one")
        })
    });

    // Rename the current branch through the form (the name is selected).
    shell.press(cx, "git-branch-rename-feat/one");
    shell.wait_for(cx, "git-form");
    shell.type_text(cx, "feat/two");
    shell.press(cx, "git-form-submit");
    shell.wait_for(cx, "git-branch-row-feat/two");
    assert_eq!(branches(&folder), ["feat/two", "main"]);
    assert_eq!(head(&folder), "feat/two");

    // The current branch cannot be deleted: the control is off, nothing opens.
    shell.click(cx, "git-branch-delete-feat/two");
    shell.wait(cx, "a moment", |_, _| true);
    assert!(!shell.has(cx, "git-ref-confirm"));

    // Back on main; delete (merged) asks, Cancel keeps it, a yes deletes it.
    shell.click(cx, "git-branch-switch-main");
    shell.press(cx, "git-ref-confirm-confirm");
    shell.wait(cx, "HEAD on main", |_, _| head(&folder) == "main");
    shell.wait(cx, "the view on main", |_, cx| {
        shell.main.read_with(cx, |m, _| {
            m.git().view(1).is_some_and(|v| v.status.branch == "main")
        })
    });
    shell.press(cx, "git-branch-delete-feat/two");
    assert_eq!(shell.confirm_title(cx), "Delete branch feat/two?");
    shell.click(cx, "git-ref-confirm-cancel");
    shell.wait_gone(cx, "git-ref-confirm");
    assert_eq!(branches(&folder), ["feat/two", "main"]);
    shell.click(cx, "git-branch-delete-feat/two");
    shell.press(cx, "git-ref-confirm-confirm");
    shell.wait_gone(cx, "git-branch-row-feat/two");
    assert_eq!(branches(&folder), ["main"]);
    assert!(shell.main.read_with(cx, |m, _| m.git().alert(1).is_none()));
}

#[gpui::test]
fn an_unmerged_delete_is_refused_then_forced_with_the_reported_hash(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let folder = tmp.path().join("repo");
    repo(&folder);
    git(&folder, &["switch", "-q", "-c", "side"]);
    std::fs::write(folder.join("c.txt"), "c\n").unwrap();
    git(&folder, &["add", "."]);
    git(&folder, &["commit", "-q", "-m", "only on side"]);
    git(&folder, &["switch", "-q", "main"]);
    let db = tmp.path().join("naru.db");
    seed(&db, &folder);
    let shell = open(cx, &db, tmp.path());

    shell.press(cx, "git-branch-delete-side");
    assert_eq!(shell.confirm_title(cx), "Delete branch side?");
    shell.click(cx, "git-ref-confirm-confirm");
    // Git refuses; the second dialog lists the commit and offers force.
    shell.wait(cx, "the force dialog", |s, cx| {
        s.has(cx, "git-ref-confirm")
            && s.main.read_with(cx, |m, _| {
                m.refs_of(1)
                    .and_then(|r| r.confirm_title().map(|t| t == "Force delete branch side?"))
                    == Some(true)
            })
    });
    shell.main.read_with(cx, |m, _| {
        let plan = m.refs_of(1).unwrap().confirm_plan().unwrap();
        assert_eq!(plan.confirm_label, "Force delete branch");
        assert_eq!(plan.listed.len(), 1);
        assert!(
            plan.listed[0].ends_with("only on side"),
            "{:?}",
            plan.listed
        );
        assert!(plan.consequences[1].starts_with("1 commit becomes unreachable"));
    });
    assert!(branches(&folder).contains(&"side".to_string()));
    // Cancel keeps it.
    shell.click(cx, "git-ref-confirm-cancel");
    shell.wait_gone(cx, "git-ref-confirm");
    assert!(branches(&folder).contains(&"side".to_string()));

    shell.click(cx, "git-branch-delete-side");
    shell.press(cx, "git-ref-confirm-confirm");
    shell.wait(cx, "the force dialog", |s, cx| {
        s.main.read_with(cx, |m, _| {
            m.refs_of(1).and_then(|r| r.confirm_title()) == Some("Force delete branch side?")
        })
    });
    shell.click(cx, "git-ref-confirm-confirm");
    shell.wait_gone(cx, "git-branch-row-side");
    assert_eq!(branches(&folder), ["main"]);
    assert!(shell.main.read_with(cx, |m, _| m.git().alert(1).is_none()));
}

#[gpui::test]
fn a_switch_refused_by_local_changes_offers_stash_and_switch(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let folder = tmp.path().join("repo");
    repo(&folder);
    git(&folder, &["switch", "-q", "-c", "other"]);
    std::fs::write(folder.join("a.txt"), "other a\n").unwrap();
    git(&folder, &["commit", "-q", "-am", "other a"]);
    git(&folder, &["switch", "-q", "main"]);
    std::fs::write(folder.join("a.txt"), "dirty a\n").unwrap();
    let db = tmp.path().join("naru.db");
    seed(&db, &folder);
    let shell = open(cx, &db, tmp.path());

    shell.press(cx, "git-branch-switch-other");
    shell.press(cx, "git-ref-confirm-confirm");
    // Git refuses (the switch would overwrite a.txt): the alert says so and
    // the offer shows; HEAD did not move.
    shell.wait_for(cx, "git-alert");
    shell.wait_for(cx, "git-ref-stash-switch");
    assert_eq!(head(&folder), "main");
    assert_eq!(stashes(&folder), 0);
    shell.click(cx, "git-ref-stash-switch");
    assert_eq!(shell.confirm_title(cx), "Stash and switch to other?");
    shell.click(cx, "git-ref-confirm-confirm");
    shell.wait(cx, "HEAD on other", |_, _| head(&folder) == "other");
    assert_eq!(stashes(&folder), 1);
    assert_eq!(git(&folder, &["status", "--porcelain"]), "");
    shell.wait_for(cx, "git-stash-row-0");
    shell.wait_gone(cx, "git-ref-stash-switch");
    // The stash holds the person's change.
    assert_eq!(git(&folder, &["show", "stash@{0}:a.txt"]), "dirty a\n");
}

#[gpui::test]
fn stash_push_apply_pop_and_drop_match_git_and_ask_when_they_must(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let folder = tmp.path().join("repo");
    repo(&folder);
    let db = tmp.path().join("naru.db");
    seed(&db, &folder);
    let shell = open(cx, &db, tmp.path());
    shell.wait_for(cx, "git-stash-push");

    // A clean tree: stashing says so, as a notice, and makes nothing.
    shell.click(cx, "git-stash-push");
    shell.wait_for(cx, "git-form");
    assert!(shell.has(cx, "git-form-untracked"));
    assert!(!shell.has(cx, "git-form-switch"));
    shell.click(cx, "git-form-submit");
    shell.wait_for(cx, "git-notice");
    shell.main.read_with(cx, |m, _| {
        assert_eq!(
            m.refs_of(1).unwrap().notice(),
            Some("No local changes to stash.")
        );
    });
    assert_eq!(stashes(&folder), 0);
    shell.click(cx, "git-notice-close");
    shell.wait_gone(cx, "git-notice");

    // A change, stashed with a message through the form.
    std::fs::write(folder.join("a.txt"), "a changed\n").unwrap();
    shell.click(cx, "git-stash-push");
    shell.wait_for(cx, "git-form");
    shell.type_text(cx, "wip one");
    shell.click(cx, "git-form-submit");
    shell.wait_for(cx, "git-stash-row-0");
    assert_eq!(stashes(&folder), 1);
    assert!(git(&folder, &["stash", "list"]).contains("wip one"));
    assert_eq!(git(&folder, &["status", "--porcelain"]), "");
    assert_eq!(
        std::fs::read_to_string(folder.join("a.txt")).unwrap(),
        "a\n"
    );

    // Apply onto a clean tree runs without asking and keeps the stash.
    shell.click(cx, "git-stash-apply-0");
    shell.wait(cx, "a.txt applied", |_, _| {
        std::fs::read_to_string(folder.join("a.txt")).unwrap() == "a changed\n"
    });
    assert_eq!(stashes(&folder), 1);
    assert!(!shell.has(cx, "git-ref-confirm"));

    // Pop onto a dirty tree asks (the web's rule, `confirmed` in core): a
    // change to another file is dirt; Cancel keeps the stash, a yes pops it.
    git(&folder, &["checkout", "--", "a.txt"]);
    std::fs::write(folder.join("b.txt"), "b changed\n").unwrap();
    shell.wait(cx, "the dirty view", |s, cx| {
        s.main.read_with(cx, |m, _| {
            m.git().view(1).is_some_and(|v| !v.files.is_empty())
        })
    });
    shell.click(cx, "git-stash-pop-0");
    assert_eq!(shell.confirm_title(cx), "Pop stash@{0}?");
    shell.click(cx, "git-ref-confirm-cancel");
    shell.wait_gone(cx, "git-ref-confirm");
    assert_eq!(stashes(&folder), 1);
    assert_eq!(
        std::fs::read_to_string(folder.join("a.txt")).unwrap(),
        "a\n"
    );
    shell.click(cx, "git-stash-pop-0");
    shell.press(cx, "git-ref-confirm-confirm");
    shell.wait_gone(cx, "git-stash-row-0");
    assert_eq!(stashes(&folder), 0);
    assert_eq!(
        std::fs::read_to_string(folder.join("a.txt")).unwrap(),
        "a changed\n"
    );
    assert_eq!(
        std::fs::read_to_string(folder.join("b.txt")).unwrap(),
        "b changed\n"
    );

    // Drop always asks.
    shell.click(cx, "git-stash-push");
    shell.wait_for(cx, "git-form");
    shell.click(cx, "git-form-submit");
    shell.wait_for(cx, "git-stash-row-0");
    assert_eq!(stashes(&folder), 1);
    shell.click(cx, "git-stash-drop-0");
    assert_eq!(shell.confirm_title(cx), "Drop stash@{0}?");
    shell.click(cx, "git-ref-confirm-cancel");
    shell.wait_gone(cx, "git-ref-confirm");
    assert_eq!(stashes(&folder), 1);
    shell.click(cx, "git-stash-drop-0");
    shell.press(cx, "git-ref-confirm-confirm");
    shell.wait_gone(cx, "git-stash-row-0");
    assert_eq!(stashes(&folder), 0);
    assert!(shell.main.read_with(cx, |m, _| m.git().alert(1).is_none()));
}

#[gpui::test]
fn linked_worktrees_are_listed_and_their_branches_are_off(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let folder = tmp.path().join("repo");
    repo(&folder);
    let linked = tmp.path().join("linked");
    git(
        &folder,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "wt2",
            linked.to_str().unwrap(),
        ],
    );
    let db = tmp.path().join("naru.db");
    seed(&db, &folder);
    let shell = open(cx, &db, tmp.path());

    shell.wait_for(cx, "git-branch-row-wt2");
    let paths = shell.main.read_with(cx, |m, _| {
        let w = &m.refs_of(1).unwrap().data.worktrees;
        assert_eq!(w.len(), 2);
        assert!(w[0].is_main);
        assert_eq!(w[1].branch.as_deref(), Some("wt2"));
        w.iter().map(|w| w.path.clone()).collect::<Vec<_>>()
    });
    for p in &paths {
        assert!(shell.has(cx, &format!("git-worktree-row-{p}")), "{p}");
    }
    // wt2 is checked out elsewhere: its switch and delete do nothing.
    shell.click(cx, "git-branch-switch-wt2");
    shell.click(cx, "git-branch-delete-wt2");
    shell.wait(cx, "a moment", |_, _| true);
    assert!(!shell.has(cx, "git-ref-confirm"));
    assert_eq!(head(&folder), "main");
    assert!(branches(&folder).contains(&"wt2".to_string()));
}

// ---- the pure rules ----

const WT: &str = "/Users/me/app";

fn ctx() -> RefCtx {
    RefCtx {
        worktree: Some(WT.into()),
        branch: "main".into(),
        detached: false,
        is_main: true,
        linked: 2,
        operation: None,
        dirty: Some(false),
        stale: false,
    }
}

fn branch(name: &str) -> GitBranch {
    GitBranch {
        name: name.into(),
        kind: GitBranchKind::Local,
        remote: None,
        hash: "a".repeat(40),
        short_hash: "aaaaaaa".into(),
        date: "2026-01-01T00:00:00Z".into(),
        subject: "s".into(),
        upstream: None,
        upstream_gone: false,
        ahead: None,
        behind: None,
        is_head: false,
        worktree: None,
        merged: None,
    }
}

fn wt(path: &str, f: impl FnOnce(&mut GitWorktree)) -> GitWorktree {
    let mut w = GitWorktree {
        path: path.into(),
        branch: Some("main".into()),
        head: "a".repeat(40),
        is_current: false,
        is_main: false,
        detached: false,
        bare: false,
        locked: false,
        lock_reason: None,
        prunable: false,
        prunable_reason: None,
    };
    f(&mut w);
    w
}

fn stash(index: u32, message: &str) -> GitStash {
    GitStash {
        index,
        name: format!("stash@{{{index}}}"),
        hash: "b".repeat(40),
        message: message.into(),
        branch: Some("main".into()),
        date: "2026-01-01T00:00:00Z".into(),
    }
}

#[test]
fn ref_ctx_reads_the_worktree_main_ness_linked_count_and_dirtiness() {
    let status = GitStatus {
        branch: "main".into(),
        dirty: 3,
        ahead: 0,
        behind: 0,
    };
    let ws = [
        wt("/m", |w| {
            w.is_main = true;
            w.is_current = true;
        }),
        wt("/a", |_| {}),
        wt("/b", |w| w.detached = true),
    ];
    let c = ref_ctx_of(&ws, "/m", &status, Some("merge"), true);
    assert_eq!(
        c,
        RefCtx {
            worktree: Some("/m".into()),
            branch: "main".into(),
            detached: false,
            is_main: true,
            linked: 2,
            operation: Some("merge".into()),
            dirty: Some(true),
            stale: false,
        }
    );
    assert!(ref_ctx_of(&ws, "/b", &status, None, true).detached);
    assert!(!ref_ctx_of(&ws, "/b", &status, None, true).is_main);
    // A loading view is stale with unknown dirt and no operation.
    let s = ref_ctx_of(&ws, "/m", &status, Some("rebase"), false);
    assert!(s.stale);
    assert_eq!(s.dirty, None);
    assert_eq!(s.operation, None);
}

#[test]
fn unborn_is_no_head_branch_row_on_a_non_detached_worktree() {
    let mut head = branch("main");
    head.is_head = true;
    assert!(is_unborn(Some(&[]), &ctx()));
    assert!(!is_unborn(Some(&[head]), &ctx()));
    let mut d = ctx();
    d.detached = true;
    assert!(!is_unborn(Some(&[branch("x")]), &d));
    assert!(!is_unborn(None, &ctx()));
}

#[test]
fn disabled_reasons_read_like_the_webs() {
    // Held by another worktree: switch, rename, delete off with its path.
    let mut held = branch("feat");
    held.worktree = Some("/agents/wt1".into());
    for r in [
        switch_reason(&ctx(), &held),
        rename_reason(&held),
        delete_reason(&held),
    ] {
        assert_eq!(r.as_deref(), Some("Checked out in /agents/wt1"));
    }
    // The current branch: no switch, no delete, rename allowed.
    let mut cur = branch("main");
    cur.is_head = true;
    cur.worktree = Some(WT.into());
    assert_eq!(
        switch_reason(&ctx(), &cur).as_deref(),
        Some("Already the current branch")
    );
    assert_eq!(
        delete_reason(&cur).as_deref(),
        Some("Can't delete the checked-out branch")
    );
    assert_eq!(rename_reason(&cur), None);
    // An operation blocks switch, stash, apply and pop, not rename.
    let mut op = ctx();
    op.operation = Some("merge".into());
    let why = operation_reason("merge");
    assert_eq!(
        why,
        "Merge in progress in this worktree. Finish or abort it in the terminal."
    );
    assert_eq!(switch_reason(&op, &branch("x")), Some(why.clone()));
    assert_eq!(stash_push_reason(&op, false), Some(why.clone()));
    assert_eq!(stash_apply_reason(&op), Some(why.clone()));
    assert_eq!(switch_to_it_reason(&op), Some(why));
    assert_eq!(rename_reason(&branch("x")), None);
    assert_eq!(new_branch_reason(false), None);
    assert!(!default_switch(&NewBranchSource::Head, &op));
    // An unborn HEAD blocks new branch and stash.
    assert_eq!(new_branch_reason(true).as_deref(), Some("No commits yet."));
    assert_eq!(
        stash_push_reason(&ctx(), true).as_deref(),
        Some("No commits yet.")
    );
    // A name starting with "-" is never handed to git.
    let dash = branch("-weird");
    let r = Some("Rename it in the terminal.".to_string());
    assert_eq!(switch_reason(&ctx(), &dash), r);
    assert_eq!(rename_reason(&dash), r);
    assert_eq!(delete_reason(&dash), r);
    // Every control is off while busy, without a worktree, or while loading.
    assert_eq!(write_off_reason(&ctx(), false), None);
    assert!(
        write_off_reason(&ctx(), true)
            .unwrap()
            .contains("in progress")
    );
    let mut none = ctx();
    none.worktree = None;
    assert_eq!(
        write_off_reason(&none, false).as_deref(),
        Some("The worktree path is unknown.")
    );
    let mut stale = ctx();
    stale.stale = true;
    assert_eq!(
        write_off_reason(&stale, false).as_deref(),
        Some("Loading this worktree.")
    );
}

#[test]
fn labels_and_target_lines_name_the_worktree() {
    let c = ctx();
    assert_eq!(
        ref_label(RefVerb::Switch, "feature/x", &c),
        format!("Switch to feature/x in {WT} (branch main)")
    );
    assert_eq!(
        ref_label(RefVerb::Apply, "stash@{0}", &c),
        format!("Apply stash@{{0}} to main in {WT}")
    );
    assert_eq!(
        ref_label(RefVerb::Pop, "stash@{0}", &c),
        format!("Pop stash@{{0}} onto main in {WT}")
    );
    assert_eq!(
        ref_label(RefVerb::NewBranch, "", &c),
        format!("New branch from main in {WT}")
    );
    assert_eq!(
        ref_label(RefVerb::Stash, "", &c),
        format!("Stash changes in main in {WT}")
    );
    assert_eq!(
        ref_label(RefVerb::Rename, "feature/x", &c),
        "Rename branch feature/x"
    );
    assert_eq!(
        ref_label(RefVerb::Delete, "feature/x", &c),
        "Delete branch feature/x"
    );
    assert_eq!(ref_label(RefVerb::Drop, "stash@{0}", &c), "Drop stash@{0}");
    assert_eq!(
        ref_label(RefVerb::BranchFromRemote, "origin/x", &c),
        "Create local branch from origin/x"
    );
    let mut none = ctx();
    none.worktree = None;
    assert!(ref_label(RefVerb::Switch, "x", &none).contains("unknown worktree"));
    assert!(branch_target_line(&none).contains("unknown worktree"));
    assert_eq!(
        branch_target_line(&c),
        format!("Switch and New branch act on main · {WT}")
    );
    assert_eq!(
        stash_target_line(&c),
        format!("Stashes are shared by all worktrees. Apply, Pop and Stash act on main · {WT}")
    );
    // Markup in a name stays a string.
    assert_eq!(
        ref_label(RefVerb::Delete, "<b>x</b>", &c),
        "Delete branch <b>x</b>"
    );
}

#[test]
fn new_branch_titles_and_the_switch_default() {
    let c = ctx();
    assert_eq!(
        new_branch_title(&NewBranchSource::Head, &c),
        "New branch from main"
    );
    let mut d = ctx();
    d.detached = true;
    d.branch = "abc1234".into();
    assert_eq!(
        new_branch_title(&NewBranchSource::Head, &d),
        "New branch at abc1234"
    );
    let remote = NewBranchSource::Remote("origin/x".into());
    assert_eq!(
        new_branch_title(&remote, &c),
        "New local branch from origin/x"
    );
    assert!(default_switch(&NewBranchSource::Head, &c));
    assert!(!default_switch(&remote, &c));
}

#[test]
fn branch_name_problem_accepts_what_git_accepts_and_says_why_not() {
    let existing = ["main".to_string(), "feature/x".to_string()];
    for n in [
        "feat/new-thing",
        "fix_123",
        "ünï/çødé",
        "日本語",
        "a.b",
        "v1.0",
        "",
        "   ",
        "  ok  ",
    ] {
        assert_eq!(branch_name_problem(n, &existing, None), None, "{n:?}");
    }
    for n in [
        "a b",
        "a\tb",
        "-x",
        "--force",
        "@",
        "a..b",
        "a~1",
        "a^",
        "a:b",
        "a?",
        "a*",
        "a[b",
        "a\\b",
        "a@{b",
        "/a",
        "a/",
        "a//b",
        "a.",
        "x.lock",
        "a/.hidden",
        ".hidden",
        "a/b.lock",
    ] {
        assert!(branch_name_problem(n, &existing, None).is_some(), "{n:?}");
    }
    assert_eq!(
        branch_name_problem("main", &existing, None).as_deref(),
        Some("A branch named main already exists.")
    );
    assert_eq!(
        branch_name_problem("feature/x", &existing, Some("feature/x")).as_deref(),
        Some("That is already its name.")
    );
    assert_eq!(
        branch_name_problem("feature/y", &existing, Some("feature/x")),
        None
    );
    // Only space, tab, newline, CR and controls are refused: not Unicode spaces.
    assert_eq!(branch_name_problem("a\u{a0}b", &[], None), None);
    assert_eq!(branch_name_problem("a\u{3000}b", &[], None), None);
    for n in ["a b", "a\tb", "a\nb", "a\rb"] {
        assert!(branch_name_problem(n, &[], None).is_some());
    }
}

#[test]
fn stash_message_is_optional_one_line_at_most_200_bytes() {
    assert_eq!(stash_message_problem(""), None);
    assert_eq!(stash_message_problem("wip: parser"), None);
    assert!(stash_message_problem("a\nb").is_some());
    assert_eq!(stash_message_problem(&"x".repeat(200)), None);
    assert!(stash_message_problem(&"x".repeat(201)).is_some());
    assert!(stash_message_problem(&"é".repeat(101)).is_some());
}

#[test]
fn stash_and_switch_is_offered_only_for_would_be_overwritten() {
    let c = |m: &str| RefErr::Conflict(m.into());
    assert!(offers_stash_switch(&c(
        "error: Your local changes to the following files would be overwritten by checkout:\n\ta.txt"
    )));
    assert!(offers_stash_switch(&c(
        "error: The following untracked working tree files would be overwritten by checkout:\n\tb"
    )));
    assert!(!offers_stash_switch(&c("fatal: invalid reference: x")));
    assert!(!offers_stash_switch(&RefErr::NotFound(
        "would be overwritten".into()
    )));
    assert!(!offers_stash_switch(&RefErr::Validation(
        "would be overwritten".into()
    )));
}

#[test]
fn the_confirm_plans_read_like_the_webs() {
    let info = SwitchInfo {
        is_main: true,
        linked: 2,
        detached: false,
    };
    // A plain switch away from a linked worktree never asks.
    let plain = SwitchInfo {
        is_main: false,
        linked: 0,
        detached: false,
    };
    assert_eq!(switch_plan("x", plain, false, WT, "main"), None);
    let p = switch_plan("x", info, false, WT, "main").unwrap();
    assert_eq!(p.title, "Switch to x?");
    assert_eq!(p.confirm_label, "Switch branch");
    assert!(
        p.consequences[0].starts_with("This is the main checkout. 2 linked worktrees are based")
    );
    let s = switch_plan("x", info, true, WT, "main").unwrap();
    assert_eq!(s.title, "Stash and switch to x?");
    assert_eq!(s.confirm_label, "Stash and switch");
    assert_eq!(
        s.consequences.last().unwrap(),
        "Your uncommitted changes, including untracked files, are stashed first."
    );
    let detached = SwitchInfo {
        is_main: false,
        linked: 0,
        detached: true,
    };
    let d = switch_plan("x", detached, false, WT, "abc1234").unwrap();
    assert!(d.consequences[0].starts_with("HEAD is detached at abc1234."));
    let c = create_switch_plan("n", info, WT, "main").unwrap();
    assert_eq!(c.title, "Create n and switch to it?");
    assert_eq!(c.confirm_label, "Create and switch");
    assert_eq!(create_switch_plan("n", plain, WT, "main"), None);

    let del = delete_branch_plan("feat", &"a".repeat(40), WT, "main");
    assert_eq!(del.title, "Delete branch feat?");
    assert_eq!(del.listed, ["feat"]);
    assert_eq!(del.confirm_label, "Delete branch");
    assert!(del.consequences[0].contains("(at aaaaaaa)"));
    let drop = drop_plan(&stash(0, "wip"), WT, "main");
    assert_eq!(drop.title, "Drop stash@{0}?");
    assert_eq!(drop.listed, ["stash@{0}: wip"]);
    assert_eq!(
        drop.irreversible,
        "A dropped stash cannot be restored from here."
    );
    assert_eq!(drop_plan(&stash(1, " "), WT, "main").listed, ["stash@{1}"]);
}

#[test]
fn status_lines_and_failure_texts_name_what_was_attempted() {
    let sw = |stash| Job::Switch {
        name: "x".into(),
        stash,
    };
    assert_eq!(busy_text(&sw(false)), "Switching to x…");
    assert_eq!(busy_text(&sw(true)), "Stashing and switching to x…");
    assert_eq!(
        busy_text(&Job::Push {
            message: None,
            untracked: false
        }),
        "Stashing changes…"
    );
    assert_eq!(
        failure_prefix(&sw(true), WT),
        format!("Could not stash and switch to x in {WT}:")
    );
    assert_eq!(
        failure_prefix(
            &Job::Rename {
                name: "a".into(),
                to: "b".into()
            },
            WT
        ),
        format!("Could not rename a to b in {WT}:")
    );
}
