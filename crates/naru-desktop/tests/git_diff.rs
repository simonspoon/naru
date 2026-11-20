//! Headless (GPUI TestPlatform) checks of the Git tab's diff pane (task
//! 2929): a row's click shows its diff (split by default, inline after the
//! toggle, which is kept in the layout), the staged and unstaged sides, a
//! binary file's note, the selection following a file to another section;
//! and the pure rules (side, empty reasons, truncation, mode, reconcile).

use gpui::{
    AppContext as _, Bounds, Entity, Modifiers, Pixels, TestAppContext, VisualTestContext,
    WindowHandle,
};
use gpui_component::Root;
use naru::core::{GitFile, Store};
use naru_desktop::Main;
use naru_desktop::data::Data;
use naru_desktop::git_view::diff::{
    MODE_KEY, Mode, Selection, TRUNCATED_NOTICE, analyze, empty_reason, is_truncated, reconcile,
    side_of,
};
use naru_desktop::git_view::status::{Section, split_sections};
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

fn open(cx: &mut TestAppContext, db: &Path, dir: &Path, screen: &str) -> Shell {
    cx.executor().allow_parking();
    let layout = dir.join("layout.json");
    // Tall enough for the file rows under the shell header and the commit
    // box (task 2942); the tab scrolls, but a test clicks without scrolling.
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

/// One project over `folder`.
fn seed_one(db: &Path, folder: &Path) {
    let mut store = Store::open(db).unwrap();
    store
        .create_project("Alpha", None, None, Some(folder.to_str().unwrap()), None)
        .unwrap();
}

fn text(shell: &Shell, cx: &mut TestAppContext) -> String {
    shell.main.read_with(cx, |m, _| {
        m.git_diff_text(1).unwrap_or_default().to_string()
    })
}

/// Whether the diff read has `-old` and `+new` lines.
fn changes(shell: &Shell, cx: &mut TestAppContext, old: &str, new: &str) -> bool {
    let t = text(shell, cx);
    t.lines().any(|l| l == format!("-{old}")) && t.lines().any(|l| l == format!("+{new}"))
}

#[gpui::test]
fn a_row_click_shows_its_diff_split_then_inline(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let folder = tmp.path().join("repo");
    repo(&folder);
    std::fs::write(folder.join("a.txt"), "a changed\n").unwrap();
    let db = tmp.path().join("naru.db");
    seed_one(&db, &folder);
    let shell = open(cx, &db, tmp.path(), "projects/1/git");

    // Nothing picked: the placeholder, no pane.
    shell.wait_for(cx, "git-file-changes-a.txt");
    shell.wait_for(cx, "git-diff-empty");
    assert!(!shell.has(cx, "git-diff"));

    shell.click(cx, "git-file-changes-a.txt");
    shell.wait_for(cx, "git-diff-split");
    assert!(shell.has(cx, "git-diff"));
    assert!(shell.has(cx, "git-diff-mode-split"));
    assert!(shell.has(cx, "git-diff-mode-inline"));
    assert!(!shell.has(cx, "git-diff-unified"));
    assert!(
        changes(&shell, cx, "a", "a changed"),
        "{}",
        text(&shell, cx)
    );

    // The row's click did not write anything.
    assert!(porcelain(&folder).contains(" M a.txt"));

    shell.click(cx, "git-diff-mode-inline");
    shell.wait_for(cx, "git-diff-unified");
    assert!(!shell.has(cx, "git-diff-split"));
    let kept = shell.main.read_with(cx, |m, _| m.diff_mode());
    assert_eq!(kept, Mode::Inline);

    shell.click(cx, "git-diff-mode-split");
    shell.wait_for(cx, "git-diff-split");
    assert!(!shell.has(cx, "git-diff-unified"));

    // A row button still works and is not a row click: staging moves the
    // pick with the file and reads the staged side.
    shell.click(cx, "git-stage-changes-a.txt");
    shell.wait_for(cx, "git-file-staged-a.txt");
    shell.wait(cx, "the pick to follow a.txt to Staged", |s, cx| {
        s.main.read_with(cx, |m, _| {
            m.git_selection(1)
                == Some(&Selection {
                    section: Section::Staged,
                    path: "a.txt".into(),
                })
        })
    });
    shell.wait_for(cx, "git-diff-split");
}

#[gpui::test]
fn the_staged_and_unstaged_sides_show_their_own_diff(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let folder = tmp.path().join("repo");
    repo(&folder);
    // a.txt: "a" -> "staged" in the index, then "worktree" in the tree.
    std::fs::write(folder.join("a.txt"), "staged\n").unwrap();
    git(&folder, &["add", "a.txt"]);
    std::fs::write(folder.join("a.txt"), "worktree\n").unwrap();
    let db = tmp.path().join("naru.db");
    seed_one(&db, &folder);
    let shell = open(cx, &db, tmp.path(), "projects/1/git");

    shell.wait_for(cx, "git-file-staged-a.txt");
    shell.wait_for(cx, "git-file-changes-a.txt");
    shell.click(cx, "git-file-staged-a.txt");
    shell.wait(cx, "the staged diff", |s, cx| changes(s, cx, "a", "staged"));
    shell.click(cx, "git-file-changes-a.txt");
    shell.wait(cx, "the unstaged diff", |s, cx| {
        changes(s, cx, "staged", "worktree")
    });
}

#[gpui::test]
fn a_binary_file_shows_its_note(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let folder = tmp.path().join("repo");
    repo(&folder);
    std::fs::write(folder.join("bin.dat"), [0u8, 1, 2, 255, 0, 9]).unwrap();
    git(&folder, &["add", "bin.dat"]);
    git(&folder, &["commit", "-q", "-m", "bin"]);
    std::fs::write(folder.join("bin.dat"), [0u8, 7, 7, 255, 0, 1, 2]).unwrap();
    let db = tmp.path().join("naru.db");
    seed_one(&db, &folder);
    let shell = open(cx, &db, tmp.path(), "projects/1/git");

    shell.wait_for(cx, "git-file-changes-bin.dat");
    shell.click(cx, "git-file-changes-bin.dat");
    shell.wait_for(cx, "git-diff-note");
    assert!(shell.has(cx, "git-diff"));
    assert!(!shell.has(cx, "git-diff-split"));
    assert!(!shell.has(cx, "git-diff-truncated"));
}

#[gpui::test]
fn the_stored_mode_is_read_and_a_gone_file_clears_the_pick(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let folder = tmp.path().join("repo");
    repo(&folder);
    std::fs::write(folder.join("a.txt"), "a changed\n").unwrap();
    std::fs::write(folder.join("b.txt"), "b changed\n").unwrap();
    let db = tmp.path().join("naru.db");
    seed_one(&db, &folder);
    // The layout already holds inline.
    let mut layout = Layout {
        screen: "projects/1/git".into(),
        // As `open`'s: room under the shell header and the commit box.
        window: Some(naru_desktop::layout::Rect {
            x: 0.,
            y: 0.,
            w: 1000.,
            h: 800.,
        }),
        ..Layout::default()
    };
    layout
        .panels
        .insert(MODE_KEY.into(), serde_json::Value::String("inline".into()));
    layout.save(&tmp.path().join("layout.json")).unwrap();
    cx.executor().allow_parking();
    let (window, main) = cx.update(|cx| {
        gpui_component::init(cx);
        naru_desktop::open_main(
            cx,
            Data::open(db.to_path_buf()),
            tmp.path().join("layout.json"),
        )
        .expect("open the main window")
    });
    let shell = Shell { window, main };
    shell.wait_for(cx, "git-file-changes-a.txt");
    shell.click(cx, "git-file-changes-a.txt");
    shell.wait_for(cx, "git-diff-unified");

    // Reverted elsewhere: the next read (after a write) drops the pick.
    git(&folder, &["checkout", "--", "a.txt"]);
    shell.click(cx, "git-stage-changes-b.txt");
    shell.wait_gone(cx, "git-file-changes-a.txt");
    shell.wait_gone(cx, "git-diff");
    shell.wait_for(cx, "git-diff-empty");
    assert!(
        shell
            .main
            .read_with(cx, |m, _| m.git_selection(1).is_none())
    );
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
fn each_section_reads_its_own_side() {
    assert_eq!(side_of(Section::Staged), Some(true));
    assert_eq!(side_of(Section::Conflicts), None);
    assert_eq!(side_of(Section::Changes), Some(false));
    assert_eq!(side_of(Section::Untracked), Some(false));
}

#[test]
fn the_mode_is_split_unless_inline_is_stored() {
    assert_eq!(Mode::parse(None), Mode::Split);
    assert_eq!(Mode::parse(Some("split")), Mode::Split);
    assert_eq!(Mode::parse(Some("inline")), Mode::Inline);
    assert_eq!(Mode::parse(Some("sideways")), Mode::Split);
    assert_eq!(Mode::Inline.key(), "inline");
}

#[test]
fn a_diff_without_hunks_says_why() {
    let head = "diff --git a/f b/f\n";
    assert_eq!(
        empty_reason(&format!("{head}Binary files a/f and b/f differ\n")).as_deref(),
        Some("Binary file, no text diff.")
    );
    // Binary wins over a new file.
    assert_eq!(
        empty_reason(&format!(
            "{head}new file mode 100644\nBinary files /dev/null and b/f differ\n"
        ))
        .as_deref(),
        Some("Binary file, no text diff.")
    );
    assert_eq!(
        empty_reason(&format!(
            "{head}similarity index 100%\nrename from f\nrename to g\n"
        ))
        .as_deref(),
        Some("Renamed without content changes.")
    );
    assert_eq!(
        empty_reason(&format!("{head}old mode 100644\nnew mode 100755\n")).as_deref(),
        Some("File mode changed from 100644 to 100755, no content change.")
    );
    assert_eq!(
        empty_reason(&format!(
            "{head}new file mode 100644\nindex 0000000..e69de29\n"
        ))
        .as_deref(),
        Some("Empty file added.")
    );
    assert_eq!(
        empty_reason(&format!("{head}deleted file mode 100644\n")).as_deref(),
        Some("Empty file deleted.")
    );
    assert_eq!(empty_reason(&format!("{head}index 1..2\n")), None);
    // A diff with a hunk has no reason.
    assert_eq!(empty_reason("@@ -1 +1 @@\n-a\n+b\n"), None);
}

#[test]
fn analyze_notes_the_empty_and_flags_the_truncated() {
    assert_eq!(analyze("").note.as_deref(), Some("No diff."));
    assert!(!analyze("").truncated);
    let bin = analyze("diff --git a/f b/f\nBinary files a/f and b/f differ\n");
    assert_eq!(bin.note.as_deref(), Some("Binary file, no text diff."));
    assert!(bin.files.is_empty());

    let patch =
        "diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1,2 +1,2 @@\n keep\n-old line\n+new line\n";
    let ok = analyze(patch);
    assert!(ok.note.is_none() && !ok.truncated);
    assert_eq!(ok.files.len(), 1);

    let cut = format!("{patch}\n{TRUNCATED_NOTICE}");
    assert!(is_truncated(&cut));
    assert!(!is_truncated(patch));
    let cut = analyze(&cut);
    assert!(cut.truncated && cut.note.is_none());
    assert_eq!(cut.files.len(), 1);

    // Cut mid-hunk: the shown part still parses.
    let mid = "--- a/f\n+++ b/f\n@@ -1,5 +1,5 @@\n a\n-b\n+c\n\n[diff truncated]";
    let mid = analyze(mid);
    assert!(mid.truncated);
    assert_eq!(mid.files.len(), 1, "{:?}", mid.note);
}

#[test]
fn the_pick_follows_its_file_to_another_section_or_goes() {
    let sel = |section, path: &str| Selection {
        section,
        path: path.into(),
    };
    let staged = sel(Section::Staged, "a");
    // Still staged: the same pick.
    let both = split_sections(&[file("MM", "a")]);
    assert_eq!(reconcile(&staged, &both), Some(staged.clone()));
    // Now only changed: followed there.
    let only = split_sections(&[file(".M", "a")]);
    assert_eq!(reconcile(&staged, &only), Some(sel(Section::Changes, "a")));
    // Gone, or another file only: cleared.
    assert_eq!(
        reconcile(&staged, &split_sections(&[file(".M", "b")])),
        None
    );
    assert_eq!(reconcile(&staged, &split_sections(&[])), None);
}
