//! Headless (GPUI TestPlatform) checks of the Git tab's commit box (task
//! 2931): type a subject and Cmd-Enter commits the index (`git log -1`
//! agrees), Amend loads HEAD's message and replaces HEAD without adding a
//! commit, a published HEAD's amend asks first, a failing hook shows in
//! `git-commit-error`, and the ported pure rules of `gitCommit.ts`. Every
//! temp repo runs with an empty hooks directory unless a test adds a hook.

mod common;

use gpui::{
    AppContext as _, Bounds, Entity, Modifiers, Pixels, TestAppContext, VisualTestContext,
    WindowHandle,
};
use gpui_component::Root;
use naru::core::{GitCommitInfo, GitHeadCommit, Store};
use naru_desktop::Main;
use naru_desktop::data::Data;
use naru_desktop::git_view::commit::{
    Draft, Fields, GuideLevel, StateIn, active_fields, after_success, amend_confirm_plan,
    amend_state, amending_now, apply_prepared, button_label, commit_state, compose_message,
    failure_prefix, short_folder, split_message, stale_amend, start_amend, stop_amend,
    subject_guide, success_text,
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

/// A repo with identity, no signing and an empty hooks dir (`hooks`), one
/// commit "init" holding `a.txt`, and `a.txt` changed and staged.
fn repo(dir: &Path, hooks: &Path) {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::create_dir_all(hooks).unwrap();
    git(dir, &["init", "-q", "-b", "main"]);
    for (k, v) in [
        ("user.name", "Tess"),
        ("user.email", "t@t"),
        ("commit.gpgsign", "false"),
        ("core.hooksPath", hooks.to_str().unwrap()),
    ] {
        git(dir, &["config", k, v]);
    }
    std::fs::write(dir.join("a.txt"), "a\n").unwrap();
    git(dir, &["add", "."]);
    git(dir, &["commit", "-q", "-m", "init"]);
    std::fs::write(dir.join("a.txt"), "a changed\n").unwrap();
    git(dir, &["add", "a.txt"]);
}

fn subject(dir: &Path) -> String {
    git(dir, &["log", "-1", "--format=%s"]).trim().to_string()
}

fn count(dir: &Path) -> String {
    git(dir, &["rev-list", "--count", "HEAD"])
        .trim()
        .to_string()
}

fn open(cx: &mut TestAppContext, tmp: &Path, folder: &Path) -> Shell {
    cx.executor().allow_parking();
    let db = tmp.join("naru.db");
    Store::open(&db)
        .unwrap()
        .create_project("Alpha", None, None, Some(folder.to_str().unwrap()), None)
        .unwrap();
    let layout = tmp.join("layout.json");
    Layout {
        screen: "projects/1/git".into(),
        // Tall enough for the confirm under the shell header (task 2942), as
        // tests/git.rs.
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
        common::open_main(cx, Data::open(db), layout).expect("open the main window")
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

    fn draft(&self, cx: &mut TestAppContext) -> Draft {
        self.main
            .read_with(cx, |m, _| m.git().commit_draft(1).cloned())
            .expect("a commit box")
    }

    fn success(&self, cx: &mut TestAppContext) -> Option<(String, bool)> {
        self.main
            .read_with(cx, |m, _| m.git().commit_success(1).cloned())
    }

    /// Clicks the subject, selects all and types `text`.
    fn type_subject(&self, cx: &mut TestAppContext, text: &str) {
        self.click(cx, "git-commit-subject");
        cx.simulate_keystrokes(self.window.into(), "cmd-a");
        cx.simulate_input(self.window.into(), text);
    }
}

#[gpui::test]
fn cmd_enter_commits_and_amend_replaces_head(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let folder = tmp.path().join("repo");
    repo(&folder, &tmp.path().join("hooks"));
    let shell = open(cx, tmp.path(), &folder);

    shell.wait_for(cx, "git-commit");
    shell.wait(cx, "the commit info", |s, cx| {
        s.main
            .read_with(cx, |m, _| m.git().commit_info(1).is_some())
    });
    for id in [
        "git-commit-target",
        "git-commit-identity",
        "git-commit-subject",
        "git-commit-count",
        "git-commit-body",
        "git-commit-staged",
        "git-commit-amend",
        "git-commit-button",
        "git-commit-reason",
    ] {
        assert!(shell.has(cx, id), "{id}");
    }

    // Typed, Cmd-Enter commits the staged file with that subject.
    shell.type_subject(cx, "desktop commit 1");
    shell.wait(cx, "the draft", |s, cx| {
        s.draft(cx).subject == "desktop commit 1"
    });
    assert!(!shell.has(cx, "git-commit-reason"));
    cx.simulate_keystrokes(shell.window.into(), "cmd-enter");
    shell.wait(cx, "the commit", |s, cx| s.success(cx).is_some());
    assert_eq!(subject(&folder), "desktop commit 1");
    assert_eq!(count(&folder), "2");
    let short = git(&folder, &["rev-parse", "--short", "HEAD"]);
    assert_eq!(shell.success(cx), Some((short.trim().to_string(), false)));
    assert_eq!(shell.draft(cx), Draft::default());
    shell.wait_for(cx, "git-commit-success");
    // Nothing staged now: the button says why it is off.
    shell.wait_for(cx, "git-commit-reason");

    // Amend: the fields load HEAD's message; a new subject replaces HEAD.
    shell.click(cx, "git-commit-amend");
    shell.wait(cx, "the amend draft", |s, cx| {
        s.draft(cx)
            .amend
            .is_some_and(|a| a.on && a.subject == "desktop commit 1")
    });
    shell.type_subject(cx, "desktop commit amended");
    shell.wait(cx, "the amend text", |s, cx| {
        s.draft(cx)
            .amend
            .is_some_and(|a| a.subject == "desktop commit amended")
    });
    shell.click(cx, "git-commit-button");
    shell.wait(cx, "the amend", |s, cx| {
        s.success(cx).is_some_and(|(_, amended)| amended)
    });
    assert_eq!(subject(&folder), "desktop commit amended");
    assert_eq!(count(&folder), "2");
    assert!(shell.draft(cx).amend.is_none());
}

#[gpui::test]
fn a_published_heads_amend_asks_first(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let folder = tmp.path().join("repo");
    repo(&folder, &tmp.path().join("hooks"));
    // HEAD is already on origin/main.
    git(&folder, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
    let shell = open(cx, tmp.path(), &folder);
    shell.wait(cx, "the commit info", |s, cx| {
        s.main.read_with(cx, |m, _| {
            m.git().commit_info(1).is_some_and(|i| i.head_published)
        })
    });
    shell.wait_for(cx, "git-commit-amend");
    shell.click(cx, "git-commit-amend");
    shell.wait(cx, "amending", |s, cx| {
        s.draft(cx).amend.is_some_and(|a| a.on)
    });
    shell.wait_for(cx, "git-commit-warning-0");
    shell.click(cx, "git-commit-button");
    shell.wait_for(cx, "git-confirm");
    shell.main.read_with(cx, |m, _| {
        let plan = m.git().pending(1).unwrap();
        assert_eq!(plan.title, "Amend a published commit?");
        assert_eq!(plan.confirm_label, "Amend commit");
    });
    let before = git(&folder, &["rev-parse", "HEAD"]);
    shell.click(cx, "git-confirm-cancel");
    shell.wait_gone(cx, "git-confirm");
    assert_eq!(git(&folder, &["rev-parse", "HEAD"]), before);

    shell.click(cx, "git-commit-button");
    shell.wait_for(cx, "git-confirm-confirm");
    shell.click(cx, "git-confirm-confirm");
    shell.wait(cx, "the amend", |s, cx| s.success(cx).is_some());
    assert_ne!(git(&folder, &["rev-parse", "HEAD"]), before);
    assert_eq!(count(&folder), "1");
    assert_eq!(subject(&folder), "init");
}

#[gpui::test]
fn a_failing_hook_shows_in_the_error_and_changes_nothing(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let folder = tmp.path().join("repo");
    let hooks = tmp.path().join("hooks");
    repo(&folder, &hooks);
    let hook = hooks.join("pre-commit");
    std::fs::write(&hook, "#!/bin/sh\necho 'hook says no' >&2\nexit 1\n").unwrap();
    Command::new("chmod").arg("+x").arg(&hook).status().unwrap();
    let shell = open(cx, tmp.path(), &folder);
    shell.wait_for(cx, "git-commit-subject");
    shell.wait(cx, "the commit info", |s, cx| {
        s.main
            .read_with(cx, |m, _| m.git().commit_info(1).is_some())
    });
    shell.type_subject(cx, "never lands");
    shell.wait(cx, "the draft", |s, cx| {
        s.draft(cx).subject == "never lands"
    });
    shell.click(cx, "git-commit-button");
    shell.wait_for(cx, "git-commit-error");
    let (prefix, message) = shell
        .main
        .read_with(cx, |m, _| m.git().commit_error(1).cloned())
        .unwrap();
    assert_eq!(
        prefix,
        format!("Could not commit to main in {}:", folder.display())
    );
    assert!(message.contains("hook says no"), "{message}");
    assert_eq!(count(&folder), "1");
    // The typed text stays for another try; Dismiss clears the error.
    assert_eq!(shell.draft(cx).subject, "never lands");
    shell.click(cx, "git-commit-error-close");
    shell.wait_gone(cx, "git-commit-error");
}

fn head(hash: &str, message: &str, is_merge: bool) -> GitHeadCommit {
    GitHeadCommit {
        hash: hash.into(),
        short_hash: hash[..7].into(),
        message: message.into(),
        is_merge,
    }
}

fn info(head: Option<GitHeadCommit>) -> GitCommitInfo {
    GitCommitInfo {
        branch: Some("main".into()),
        detached: false,
        unborn: head.is_none(),
        head,
        upstream: None,
        head_published: false,
        published_on: None,
        author_name: Some("T".into()),
        author_email: Some("t@t".into()),
        operation: None,
        prepared_message: None,
    }
}

#[test]
fn message_compose_and_split() {
    assert_eq!(compose_message("s", "  "), "s");
    assert_eq!(compose_message("s", "b"), "s\n\nb");
    let f = |s: &str, b: &str| Fields {
        subject: s.into(),
        body: b.into(),
    };
    assert_eq!(split_message("one\n"), f("one", ""));
    assert_eq!(
        split_message("s\r\n\r\nbody\n\nmore\n"),
        f("s", "body\n\nmore")
    );
    assert_eq!(split_message("s\nbody"), f("s", "body"));
    assert_eq!(split_message("s\n\n\nb"), f("s", "\nb"));
}

#[test]
fn subject_guide_levels() {
    assert_eq!(subject_guide("").1, GuideLevel::Ok);
    assert_eq!(subject_guide(&"é".repeat(50)).2, "50/50");
    assert_eq!(subject_guide(&"x".repeat(51)).1, GuideLevel::Long);
    assert_eq!(subject_guide(&"x".repeat(72)).1, GuideLevel::Long);
    assert_eq!(subject_guide(&"x".repeat(73)).1, GuideLevel::Over);
}

#[test]
fn the_amend_draft_belongs_to_its_head() {
    let h = head("aaaaaaaaaa", "Old subject\n\nold body\n", false);
    let i = info(Some(h.clone()));
    let d = Draft {
        subject: "mine".into(),
        body: String::new(),
        amend: None,
    };
    let on = start_amend(&d, &h);
    assert!(amending_now(&on, Some(&i)));
    assert_eq!(active_fields(&on, true).subject, "Old subject");
    assert_eq!(active_fields(&on, true).body, "old body");
    assert_eq!(active_fields(&on, false).subject, "mine");
    // Off unedited: the amend text goes; edited: it is kept, switched off.
    assert_eq!(stop_amend(&on, Some(&h)).amend, None);
    let mut edited = on.clone();
    edited.amend.as_mut().unwrap().subject = "New".into();
    let off = stop_amend(&edited, Some(&h));
    assert_eq!(off.amend.as_ref().map(|a| a.on), Some(false));
    assert_eq!(start_amend(&off, &h).amend.unwrap().subject, "New");
    // HEAD moved: the draft is stale and amend is not on.
    let moved = info(Some(head("bbbbbbbbbb", "other", false)));
    assert!(!amending_now(&on, Some(&moved)));
    assert!(stale_amend(&on, Some(&moved)).is_some());
    assert!(stale_amend(&on, Some(&i)).is_none());
    // After success: a plain commit clears all, an amend keeps the ordinary draft.
    assert_eq!(after_success(&on, false), Draft::default());
    assert_eq!(after_success(&on, true).subject, "mine");
    assert_eq!(after_success(&on, true).amend, None);
}

#[test]
fn prepared_message_only_into_an_empty_draft() {
    let mut i = info(Some(head("aaaaaaaaaa", "x", false)));
    i.prepared_message = Some("Merge branch 'x'\n\nbody\n".into());
    let d = apply_prepared(&Draft::default(), &i);
    assert_eq!(
        (d.subject.as_str(), d.body.as_str()),
        ("Merge branch 'x'", "body")
    );
    let typed = Draft {
        subject: "typed".into(),
        ..Draft::default()
    };
    assert_eq!(apply_prepared(&typed, &i), typed);
}

#[test]
fn why_the_button_is_off() {
    let i = info(Some(head("aaaaaaaaaa", "x", false)));
    let st = |busy, info, has_conflicts, staged, subject, amending| {
        commit_state(&StateIn {
            busy,
            info,
            has_conflicts,
            staged,
            subject,
            amending,
        })
    };
    assert_eq!(
        st(true, Some(&i), false, 1, "s", false).reason.as_deref(),
        Some("Another change is in progress.")
    );
    assert_eq!(
        st(false, None, false, 1, "s", false).reason.as_deref(),
        Some("Loading commit details…")
    );
    assert_eq!(
        st(false, Some(&i), true, 1, "s", false).reason.as_deref(),
        Some("Resolve the conflicts first.")
    );
    let mut anon = i.clone();
    anon.author_email = None;
    assert!(
        st(false, Some(&anon), false, 1, "s", false)
            .reason
            .unwrap()
            .starts_with("No git author identity is set.")
    );
    assert_eq!(
        st(false, Some(&i), false, 1, " ", false).reason.as_deref(),
        Some("Enter a commit message.")
    );
    assert_eq!(
        st(false, Some(&i), false, 0, "s", false).reason.as_deref(),
        Some("Nothing is staged.")
    );
    assert!(st(false, Some(&i), false, 0, "s", true).can_commit);
    let mut merging = i.clone();
    merging.operation = Some("merge".into());
    let s = st(false, Some(&merging), false, 0, "s", false);
    assert!(s.can_commit);
    assert_eq!(
        s.warnings,
        ["A merge is in progress: this commit concludes it."]
    );
}

#[test]
fn amend_offered_and_its_confirm() {
    assert!(!amend_state(Some(&info(None))).offered);
    let mut i = info(Some(head("aaaaaaaaaa", "Subj\n\nbody", false)));
    assert!(!amend_state(Some(&i)).disabled);
    assert!(amend_confirm_plan(&i, "/w", "main").is_none());
    i.head_published = true;
    i.published_on = Some("origin/main".into());
    let plan = amend_confirm_plan(&i, "/w", "main").unwrap();
    assert_eq!(plan.title, "Amend a published commit?");
    assert_eq!(plan.listed, ["aaaaaaa Subj"]);
    assert_eq!(
        plan.consequences[0],
        "This commit is already on origin/main."
    );
    i.head.as_mut().unwrap().is_merge = true;
    assert_eq!(
        amend_confirm_plan(&i, "/w", "main").unwrap().title,
        "Amend a published merge commit?"
    );
    i.head_published = false;
    assert_eq!(
        amend_confirm_plan(&i, "/w", "main").unwrap().title,
        "Amend a merge commit?"
    );
    i.operation = Some("rebase".into());
    let a = amend_state(Some(&i));
    assert!(a.offered && a.disabled);
    assert_eq!(
        a.reason.as_deref(),
        Some("A rebase is in progress: finish or abort it before amending.")
    );
}

#[test]
fn labels() {
    let i = info(Some(head("aaaaaaaaaa", "x", false)));
    assert_eq!(short_folder("/a/b"), "/a/b");
    assert_eq!(short_folder("/a/b/c/d"), "…/c/d");
    assert_eq!(
        button_label("/a/b/c", false, 2, Some(&i)),
        "Commit 2 files to main in …/b/c"
    );
    assert_eq!(
        button_label("/a/b/c", true, 0, Some(&i)),
        "Amend last commit aaaaaaa on main in …/b/c"
    );
    assert_eq!(
        button_label("/w", false, 0, None),
        "Commit to detached HEAD in /w"
    );
    assert_eq!(success_text(true, "abc1234"), "Amended abc1234");
    assert_eq!(
        failure_prefix(false, "main", "/w"),
        "Could not commit to main in /w:"
    );
}
