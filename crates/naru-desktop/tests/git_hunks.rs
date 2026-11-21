//! Headless (GPUI TestPlatform) checks of hunk and line staging in the Git
//! tab's diff pane (task 2930): Stage hunk stages exactly that hunk, Unstage
//! hunk takes it back, Discard hunk asks first and drops only its hunk,
//! picked lines stage alone, a diff changed outside the app refuses with
//! nothing applied, and a file that takes no hunk operations gets the note;
//! and the pure rules ported from `gitHunks.ts` / `gitActions.ts`.

mod common;

use gpui::{
    AppContext as _, Bounds, Entity, Modifiers, Pixels, TestAppContext, VisualTestContext,
    WindowHandle,
};
use gpui_component::Root;
use gpui_component::diff::{DiffLineRange, DiffSide};
use naru::core::Store;
use naru::core::git::{HunkPick, WriteOp, diff_bytes_of_file, hunk_digest, view_of};
use naru_desktop::Main;
use naru_desktop::data::Data;
use naru_desktop::git_view::hunks::{
    DIFF_CHANGED, HUNK_LIST_MAX, Request, discard_hunk_plan, failure_prefix, hunk_lost_lines,
    lines_in_range, parse_hunks, picks_for, picks_subject, whole_hunk, write,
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

/// Twenty numbered lines.
fn lines(edit: impl Fn(usize) -> Option<String>) -> String {
    (1..=20)
        .map(|i| edit(i).unwrap_or_else(|| format!("line {i}")) + "\n")
        .collect()
}

/// A repo whose `f.txt` (twenty lines) is committed, then changed at lines 2
/// and 18: two hunks far apart.
fn repo(dir: &Path) {
    std::fs::create_dir_all(dir).unwrap();
    git(dir, &["init", "-q", "-b", "main"]);
    std::fs::write(dir.join("f.txt"), lines(|_| None)).unwrap();
    git(dir, &["add", "."]);
    git(dir, &["commit", "-q", "-m", "init"]);
    std::fs::write(
        dir.join("f.txt"),
        lines(|i| match i {
            2 => Some("TWO".into()),
            18 => Some("EIGHTEEN".into()),
            _ => None,
        }),
    )
    .unwrap();
}

/// The `@@` lines of a diff.
fn hunks_of(diff: &str) -> Vec<&str> {
    diff.lines().filter(|l| l.starts_with("@@")).collect()
}

fn open(cx: &mut TestAppContext, tmp: &Path, folder: &Path) -> Shell {
    cx.executor().allow_parking();
    let db = tmp.join("naru.db");
    Store::open(&db)
        .unwrap()
        .create_project("Alpha", None, None, Some(folder.to_str().unwrap()), None)
        .unwrap();
    let layout = tmp.join("layout.json");
    // Tall enough for the Changes rows under the toolbar and the commit box
    // (tasks 2942, 2966): a click outside the window misses.
    Layout {
        screen: "projects/1/git".into(),
        window: Some(naru_desktop::layout::Rect {
            x: 0.,
            y: 0.,
            w: 1000.,
            h: 900.,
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

    fn idle(&self, cx: &mut TestAppContext) {
        self.wait(cx, "the write to finish", |s, cx| {
            s.main.read_with(cx, |m, _| !m.git().busy(1))
        });
    }

    fn alert(&self, cx: &mut TestAppContext) -> Option<(String, String)> {
        self.main.read_with(cx, |m, _| m.git().alert(1).cloned())
    }

    /// Picks the row and waits for its hunk controls.
    fn pick(&self, cx: &mut TestAppContext, row: &str, control: &str) {
        self.wait_for(cx, row);
        self.click(cx, row);
        self.wait_for(cx, control);
        self.wait(cx, "the diff's digest", |s, cx| {
            s.main.read_with(cx, |m, _| m.git_diff_digest(1).is_some())
        });
    }
}

#[gpui::test]
fn stage_hunk_stages_exactly_that_hunk_and_unstage_takes_it_back(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let folder = tmp.path().join("repo");
    repo(&folder);
    let shell = open(cx, tmp.path(), &folder);

    shell.pick(cx, "git-file-changes-f.txt", "git-hunk-stage-1");
    assert!(shell.has(cx, "git-hunk-0"));
    assert!(shell.has(cx, "git-hunk-discard-0"));
    assert!(shell.has(cx, "git-lines-bar"));
    assert!(!shell.has(cx, "git-hunk-unstage-0"));

    shell.click(cx, "git-hunk-stage-0");
    shell.idle(cx);
    shell.wait_for(cx, "git-file-staged-f.txt");
    let cached = git(&folder, &["diff", "--cached"]);
    let unstaged = git(&folder, &["diff"]);
    assert_eq!(hunks_of(&cached).len(), 1, "{cached}");
    assert!(cached.contains("+TWO") && !cached.contains("EIGHTEEN"));
    assert_eq!(hunks_of(&unstaged).len(), 1, "{unstaged}");
    assert!(unstaged.contains("+EIGHTEEN") && !unstaged.contains("TWO"));
    assert_eq!(shell.alert(cx), None);

    // The staged side offers Unstage hunk only.
    shell.pick(cx, "git-file-staged-f.txt", "git-hunk-unstage-0");
    assert!(!shell.has(cx, "git-hunk-stage-0"));
    assert!(!shell.has(cx, "git-hunk-discard-0"));
    shell.click(cx, "git-hunk-unstage-0");
    shell.idle(cx);
    shell.wait(cx, "nothing staged", |_, _| {
        git(&folder, &["diff", "--cached"]).is_empty()
    });
    assert_eq!(hunks_of(&git(&folder, &["diff"])).len(), 2);
}

#[gpui::test]
fn discard_hunk_asks_first_and_drops_only_its_hunk(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let folder = tmp.path().join("repo");
    repo(&folder);
    let shell = open(cx, tmp.path(), &folder);
    shell.pick(cx, "git-file-changes-f.txt", "git-hunk-discard-1");

    shell.click(cx, "git-hunk-discard-1");
    shell.wait_for(cx, "git-confirm");
    let plan = shell
        .main
        .read_with(cx, |m, _| m.git().pending(1).cloned())
        .expect("the dialog's plan");
    assert_eq!(plan.title, "Discard this hunk?");
    assert_eq!(plan.listed, vec!["-line 18", "+EIGHTEEN"]);
    assert_eq!(plan.confirm_label, "Discard hunk");

    // No keeps the file as it was.
    shell.click(cx, "git-confirm-cancel");
    shell.wait(cx, "the dialog to close", |s, cx| !s.has(cx, "git-confirm"));
    assert_eq!(hunks_of(&git(&folder, &["diff"])).len(), 2);

    shell.click(cx, "git-hunk-discard-1");
    shell.wait_for(cx, "git-confirm");
    shell.click(cx, "git-confirm-confirm");
    shell.idle(cx);
    shell.wait(cx, "hunk 2 discarded", |_, _| {
        hunks_of(&git(&folder, &["diff"])).len() == 1
    });
    let left = std::fs::read_to_string(folder.join("f.txt")).unwrap();
    assert!(
        left.contains("TWO\n") && left.contains("line 18\n"),
        "{left}"
    );
    assert!(git(&folder, &["diff", "--cached"]).is_empty());
}

#[gpui::test]
fn picked_lines_stage_alone(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let folder = tmp.path().join("repo");
    repo(&folder);
    let shell = open(cx, tmp.path(), &folder);
    shell.pick(cx, "git-file-changes-f.txt", "git-lines-bar");
    assert!(shell.has(cx, "git-lines-stage"));

    // The added line 18 on the new side, as a drag down its number would.
    shell.main.update(cx, |m, cx| {
        let range = DiffLineRange::new("f.txt", DiffSide::Modified, 18, 18);
        m.git_pick_lines(1, Some(range), cx)
    });
    shell.wait(cx, "one picked line", |s, cx| {
        s.main.read_with(cx, |m, cx| m.git_picked_lines(1, cx)) == vec![(1, 4)]
    });
    shell.click(cx, "git-lines-stage");
    shell.idle(cx);
    shell.wait_for(cx, "git-file-staged-f.txt");
    let cached = git(&folder, &["diff", "--cached"]);
    // Only the addition: the removed "line 18" stays in the index.
    assert!(
        cached.contains("+EIGHTEEN") && cached.contains(" line 18"),
        "{cached}"
    );
    assert!(
        !cached.contains("-line 18") && !cached.contains("TWO"),
        "{cached}"
    );
}

#[gpui::test]
fn a_diff_changed_outside_refuses_and_applies_nothing(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let folder = tmp.path().join("repo");
    repo(&folder);
    let shell = open(cx, tmp.path(), &folder);
    shell.pick(cx, "git-file-changes-f.txt", "git-hunk-stage-0");

    // Another edit after the diff was drawn (there is no file watcher).
    let mut now = std::fs::read_to_string(folder.join("f.txt")).unwrap();
    now = now.replace("line 10\n", "TEN\n");
    std::fs::write(folder.join("f.txt"), &now).unwrap();

    shell.click(cx, "git-hunk-stage-0");
    shell.idle(cx);
    let (prefix, message) = shell.alert(cx).expect("the refusal");
    assert!(
        prefix.starts_with("Could not stage hunk 1 of f.txt in "),
        "{prefix}"
    );
    assert_eq!(message, DIFF_CHANGED);
    assert!(git(&folder, &["diff", "--cached"]).is_empty());
    assert!(shell.has(cx, "git-alert"));
}

#[gpui::test]
fn a_new_file_gets_the_note_not_the_controls(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let folder = tmp.path().join("repo");
    repo(&folder);
    std::fs::write(folder.join("new.txt"), "one\ntwo\n").unwrap();
    git(&folder, &["add", "new.txt"]);
    let shell = open(cx, tmp.path(), &folder);
    shell.wait_for(cx, "git-file-staged-new.txt");
    shell.click(cx, "git-file-staged-new.txt");
    shell.wait_for(cx, "git-hunk-note");
    assert!(!shell.has(cx, "git-hunk-unstage-0"));
    assert!(!shell.has(cx, "git-lines-bar"));
}

#[test]
fn write_refuses_a_stale_digest_and_applies_the_picks() {
    let tmp = tempfile::tempdir().unwrap();
    let folder = tmp.path().join("repo");
    repo(&folder);
    let dir = folder.to_str().unwrap();
    let file = view_of(dir).unwrap().files.remove(0);
    let digest = hunk_digest(&diff_bytes_of_file(dir, &file, false).unwrap()).unwrap();
    let stale = Request {
        op: WriteOp::Stage,
        path: "f.txt".into(),
        digest: "0-0000000000000000".into(),
        hunks: whole_hunk(0),
    };
    assert_eq!(write(dir, &stale), Err(DIFF_CHANGED.to_string()));
    assert!(git(&folder, &["diff", "--cached"]).is_empty());
    let empty = Request {
        hunks: Vec::new(),
        ..stale.clone()
    };
    assert!(write(dir, &empty).is_err());
    let ok = Request { digest, ..stale };
    write(dir, &ok).unwrap();
    assert_eq!(hunks_of(&git(&folder, &["diff", "--cached"])).len(), 1);
}

const TWO_HUNKS: &str = "diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1,3 +1,3 @@ fn x\n a\n-b\n+B\n c\n@@ -10,2 +10,3 @@\n j\n+new\n k\n\\ No newline at end of file\n";

#[test]
fn parse_numbers_lines_like_the_server() {
    let m = parse_hunks(TWO_HUNKS);
    assert_eq!(m.hunks.len(), 2);
    assert_eq!(m.hunks[0].header, "@@ -1,3 +1,3 @@ fn x");
    let h0 = &m.hunks[0].lines;
    assert_eq!(h0.len(), 4);
    assert_eq!(
        (h0[1].kind, h0[1].old_no, h0[1].new_no),
        ('-', Some(2), None)
    );
    assert_eq!(
        (h0[2].kind, h0[2].old_no, h0[2].new_no),
        ('+', None, Some(2))
    );
    // The marker is no body line.
    assert_eq!(m.hunks[1].lines.len(), 3);
    let picks: Vec<_> = m
        .selectable
        .iter()
        .map(|l| (l.hunk, l.idx, l.kind, l.no))
        .collect();
    assert_eq!(picks, vec![(0, 1, '-', 2), (0, 2, '+', 2), (1, 1, '+', 11)]);
}

#[test]
fn ranges_map_to_changed_lines() {
    let m = parse_hunks(TWO_HUNKS);
    let one = |side, a, b| lines_in_range(&m, &DiffLineRange::new("f", side, a, b));
    // One side: only that side's changed lines.
    assert_eq!(one(DiffSide::Modified, 1, 12), vec![(0, 2), (1, 1)]);
    assert_eq!(one(DiffSide::Original, 1, 12), vec![(0, 1)]);
    assert_eq!(one(DiffSide::Modified, 3, 10), Vec::<(usize, usize)>::new());
    // Across sides (inline): every changed line between, in diff order.
    let across =
        DiffLineRange::new("f", DiffSide::Original, 2, 11).with_end_side(DiffSide::Modified);
    assert_eq!(lines_in_range(&m, &across), vec![(0, 1), (0, 2), (1, 1)]);
}

#[test]
fn picks_group_by_hunk_sorted() {
    let m = parse_hunks(TWO_HUNKS);
    let picks = picks_for(&m, &[(1, 1), (0, 2), (0, 1), (0, 0)]);
    assert_eq!(
        picks,
        vec![
            HunkPick {
                index: 0,
                lines: Some(vec![1, 2])
            },
            HunkPick {
                index: 1,
                lines: Some(vec![1])
            },
        ]
    );
    assert!(picks_for(&m, &[]).is_empty());
}

#[test]
fn words_and_the_discard_plan() {
    let m = parse_hunks(TWO_HUNKS);
    assert_eq!(hunk_lost_lines(&m, 0), vec!["-b", "+B"]);
    assert_eq!(picks_subject("a.ts", &whole_hunk(1)), "hunk 2 of a.ts");
    let two = vec![
        HunkPick {
            index: 0,
            lines: None,
        },
        HunkPick {
            index: 1,
            lines: None,
        },
    ];
    assert_eq!(picks_subject("a.ts", &two), "2 hunks of a.ts");
    let lines = picks_for(&m, &[(0, 1), (0, 2), (1, 1)]);
    assert_eq!(picks_subject("a.ts", &lines), "3 selected lines of a.ts");
    assert_eq!(
        failure_prefix(WriteOp::Discard, "a.ts", &whole_hunk(0), "/w"),
        "Could not discard hunk 1 of a.ts in /w:"
    );
    let lost: Vec<String> = (0..HUNK_LIST_MAX + 3).map(|i| format!("+{i}")).collect();
    let plan = discard_hunk_plan("a.ts", &lost, "/w", "main");
    assert_eq!(plan.listed.len(), HUNK_LIST_MAX);
    assert_eq!(plan.more, 3);
    assert_eq!(plan.paths, vec!["a.ts"]);
    assert_eq!(plan.irreversible, "This cannot be undone.");
}
