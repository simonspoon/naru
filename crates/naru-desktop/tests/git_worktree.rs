//! Task 2966: the Git tab's worktree selector and the working-tree list's
//! Flat | Tree layout, collapsible sections and folders, files filter, row
//! cap and multi-select. Pure rules ported from `gitWorktree.test.ts` and the
//! worktree cases of `gitPanel.test.ts`; headless GPUI checks that a picked
//! linked worktree is the directory the tab reads and writes in (a real
//! `git worktree add`), that an unlisted path is refused, and that the list's
//! controls drive git. Elements are found by the ids the live check reads.

use gpui::{
    AppContext as _, Bounds, Entity, Modifiers, Pixels, TestAppContext, VisualTestContext,
    WindowHandle,
};
use gpui_component::Root;
use naru::core::{GitFile, GitWorktree, Store};
use naru_desktop::Main;
use naru_desktop::data::Data;
use naru_desktop::git_view::status::{
    Section, Target, active_worktree_path, bulk_action, bulk_action_filtered, entries_of,
    order_worktrees, split_sections, worktree_dir, worktree_disabled_reason, worktree_label,
    worktree_selectable,
};
use naru_desktop::git_view::tree::{
    ROW_CAP, Row, Sel, TreeNode, build_tree, click_select, dir_key, filter_entries,
    parse_tree_mode, prune_to_visible, reconcile_selection, section_open, section_rows, select_one,
    split_path,
};
use naru_desktop::layout::Layout;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

// ---- the ported pure rules ----

fn f(status: &str, path: &str, orig: Option<&str>) -> GitFile {
    GitFile {
        status: status.into(),
        path: path.into(),
        orig_path: orig.map(String::from),
        submodule: false,
    }
}

fn only(file: GitFile) -> naru_desktop::git_view::status::Entry {
    entries_of(&file).remove(0)
}

fn wt(path: &str) -> GitWorktree {
    GitWorktree {
        path: path.into(),
        branch: Some("main".into()),
        head: "abcdef0123456789".into(),
        is_current: false,
        is_main: false,
        detached: false,
        bare: false,
        locked: false,
        lock_reason: None,
        prunable: false,
        prunable_reason: None,
    }
}

fn strs(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

#[test]
fn worktree_rules_match_gitpanel_ts() {
    // orderWorktrees: main first, the rest in git's order.
    let mut m = wt("/m");
    m.is_main = true;
    let ws = [wt("/a"), m, wt("/b")];
    let paths: Vec<&str> = order_worktrees(&ws)
        .iter()
        .map(|w| w.path.as_str())
        .collect();
    assert_eq!(paths, ["/m", "/a", "/b"]);

    // worktreeSelectable / disabledReason.
    assert!(worktree_selectable(&wt("/r")));
    let mut bare = wt("/r");
    bare.bare = true;
    let mut gone = wt("/r");
    gone.prunable = true;
    gone.prunable_reason = Some("gitdir file points to non-existent location".into());
    assert!(!worktree_selectable(&bare));
    assert!(!worktree_selectable(&gone));
    assert_eq!(worktree_disabled_reason(&wt("/r")), None);
    assert!(
        worktree_disabled_reason(&gone)
            .unwrap()
            .contains("non-existent")
    );
    assert!(worktree_disabled_reason(&bare).unwrap().contains("Bare"));

    // worktreeLabel: branch, else 8 chars of HEAD.
    let mut w = wt("/r");
    w.branch = Some("-weird/ünï".into());
    assert_eq!(worktree_label(&w), "-weird/ünï");
    w.branch = None;
    w.detached = true;
    assert_eq!(worktree_label(&w), "abcdef01");

    // activeWorktreePath: the pick, else is_current.
    let mut cur = wt("/b");
    cur.is_current = true;
    let ws = [wt("/a"), cur];
    assert_eq!(active_worktree_path(&ws, None).as_deref(), Some("/b"));
    assert_eq!(active_worktree_path(&ws, Some("/a")).as_deref(), Some("/a"));
    assert_eq!(active_worktree_path(&[wt("/r")], None), None);
}

#[test]
fn a_worktree_pick_is_read_only_through_the_listed_paths() {
    let mut cur = wt("/m");
    cur.is_main = true;
    let mut bare = wt("/bare");
    bare.bare = true;
    let ws = [cur, wt("/lnk"), bare];
    assert_eq!(worktree_dir(&ws, Some("/lnk")).as_deref(), Some("/lnk"));
    // Byte-equal only: a prefix, a trailing slash, `..` and an unlisted path
    // are not members; a bare entry has nothing to read.
    for bad in ["/lnk/", "/ln", "/lnk/..", "/etc", "", "/bare", "/LNK"] {
        assert_eq!(worktree_dir(&ws, Some(bad)), None, "{bad:?}");
    }
    assert_eq!(worktree_dir(&ws, None), None);
}

#[test]
fn splits_filters_and_parses_remembered_state() {
    assert_eq!(split_path("a/b/c.ts"), ("a/b/".into(), "c.ts".into()));
    assert_eq!(split_path("c.ts"), ("".into(), "c.ts".into()));
    assert_eq!(split_path("a/b/"), ("a/".into(), "b/".into()));

    let es = [
        only(f("R.", "new.ts", Some("old.ts"))),
        only(f("M.", "z.ts", None)),
    ];
    let shown: Vec<String> = filter_entries(&es, "OLD")
        .iter()
        .map(|e| e.file.path.clone())
        .collect();
    assert_eq!(shown, ["new.ts"]);
    assert_eq!(filter_entries(&es, "  ").len(), 2);

    assert!(parse_tree_mode(Some("tree")));
    assert!(!parse_tree_mode(Some("x")));
    assert!(!parse_tree_mode(None));
    let v = serde_json::json!({"staged": false, "changes": 1});
    assert!(!section_open(Some(&v), Section::Staged));
    assert!(section_open(Some(&v), Section::Changes));
    assert!(section_open(None, Section::Untracked));
}

#[test]
fn the_tree_compacts_chains_and_keeps_untracked_folders_as_leaves() {
    let es: Vec<_> = [
        "a/b/c/x.ts",
        "a/b/c/y.ts",
        "src/m.ts",
        "src/n/o.ts",
        "top.ts",
    ]
    .iter()
    .map(|p| only(f(".M", p, None)))
    .collect();
    let nodes = build_tree(&es);
    let names: Vec<String> = nodes
        .iter()
        .map(|n| match n {
            TreeNode::Dir { label, .. } => label.clone(),
            TreeNode::File(e) => e.file.path.clone(),
        })
        .collect();
    assert_eq!(names, ["a/b/c", "src", "top.ts"]);
    let TreeNode::Dir { entries, id, .. } = &nodes[0] else {
        panic!("dir")
    };
    assert_eq!((entries.len(), id.as_str()), (2, "a/b/c/"));
    let TreeNode::Dir { children, .. } = &nodes[1] else {
        panic!("dir")
    };
    // `src` holds a file, so `n` is not folded into it.
    assert!(matches!(children[0], TreeNode::Dir { .. }));
    assert!(matches!(children[1], TreeNode::File(_)));

    let nodes = build_tree(&[only(f("??", "pkg/vendor/", None))]);
    let TreeNode::Dir {
        label, children, ..
    } = &nodes[0]
    else {
        panic!("dir")
    };
    assert_eq!(label, "pkg");
    assert!(matches!(children[0], TreeNode::File(_)));
}

#[test]
fn a_collapsed_folder_hides_rows_without_counting_them_capped() {
    let es: Vec<_> = ["a/x.ts", "a/y.ts", "b/z.ts"]
        .iter()
        .map(|p| only(f(".M", p, None)))
        .collect();
    let collapsed: HashSet<String> = [dir_key(Section::Changes, "a/")].into();
    let r = section_rows(Section::Changes, &es, true, &collapsed, false, ROW_CAP);
    let kinds: Vec<&str> = r
        .rows
        .iter()
        .map(|x| match x {
            Row::Dir { .. } => "dir",
            Row::File { .. } => "file",
        })
        .collect();
    assert_eq!(kinds, ["dir", "dir", "file"]);
    assert_eq!(r.visible, ["b/z.ts"]);
    assert_eq!(r.hidden, 0);
}

#[test]
fn the_row_cap_shows_500_then_reports_the_rest_in_both_layouts() {
    let es: Vec<_> = (0..5000)
        .map(|i| only(f("??", &format!("d{}/f{i}.txt", i % 7), None)))
        .collect();
    let none = HashSet::new();
    assert_eq!(ROW_CAP, 500);
    let flat = section_rows(Section::Untracked, &es, false, &none, false, ROW_CAP);
    assert_eq!((flat.rows.len(), flat.hidden), (500, 4500));
    let all = section_rows(Section::Untracked, &es, false, &none, true, ROW_CAP);
    assert_eq!((all.rows.len(), all.hidden), (5000, 0));
    let tree = section_rows(Section::Untracked, &es, true, &none, false, ROW_CAP);
    assert_eq!((tree.visible.len(), tree.hidden), (500, 4500));
}

#[test]
fn selection_clicks_toggle_range_and_never_span_sections() {
    let vis = strs(&["a", "b", "c", "d", "e"]);
    let plain = |s: Option<&Sel>, sec, p: &str| click_select(s, sec, p, &vis, false, false);
    let s = plain(None, Section::Changes, "b").unwrap();
    assert_eq!(
        s,
        Sel {
            section: Section::Changes,
            paths: strs(&["b"]),
            anchor: "b".into(),
            primary: "b".into()
        }
    );

    // cmd-click toggles within the section.
    let a = plain(None, Section::Changes, "a");
    let s = click_select(a.as_ref(), Section::Changes, "c", &vis, true, false);
    assert_eq!(s.as_ref().unwrap().paths, strs(&["a", "c"]));
    assert_eq!(s.as_ref().unwrap().primary, "c");
    let s = click_select(s.as_ref(), Section::Changes, "c", &vis, true, false);
    assert_eq!(s.as_ref().unwrap().paths, strs(&["a"]));
    assert_eq!(s.as_ref().unwrap().primary, "a");
    assert_eq!(
        click_select(s.as_ref(), Section::Changes, "a", &vis, true, false),
        None
    );

    // shift-click extends from the anchor over the visible order, both ways.
    let s = plain(None, Section::Changes, "b");
    let down = click_select(s.as_ref(), Section::Changes, "d", &vis, false, true);
    assert_eq!(down.as_ref().unwrap().paths, strs(&["b", "c", "d"]));
    assert_eq!(down.as_ref().unwrap().anchor, "b");
    let up = click_select(down.as_ref(), Section::Changes, "a", &vis, false, true);
    assert_eq!(up.as_ref().unwrap().paths, strs(&["a", "b"]));

    // Never spans sections.
    let staged = select_one(Section::Staged, "a");
    for (toggle, range) in [(true, false), (false, true)] {
        assert_eq!(
            click_select(Some(&staged), Section::Changes, "c", &vis, toggle, range),
            Some(select_one(Section::Changes, "c"))
        );
    }
}

#[test]
fn prune_keeps_only_visible_rows_of_a_multi_selection() {
    let sel = Sel {
        section: Section::Changes,
        paths: strs(&["a", "b", "c"]),
        anchor: "a".into(),
        primary: "b".into(),
    };
    let vis = |v: &'static [&'static str]| move |_: Section| strs(v);
    assert_eq!(
        prune_to_visible(Some(&sel), &vis(&["a", "c"])),
        Some(Sel {
            section: Section::Changes,
            paths: strs(&["a", "c"]),
            anchor: "a".into(),
            primary: "c".into()
        })
    );
    assert_eq!(
        prune_to_visible(Some(&sel), &vis(&["a", "b", "c"])),
        Some(sel.clone())
    );
    assert_eq!(prune_to_visible(Some(&sel), &vis(&[])), None);
    let lone = select_one(Section::Changes, "zzz");
    assert_eq!(
        prune_to_visible(Some(&lone), &vis(&["a"])),
        Some(lone.clone())
    );
    assert_eq!(prune_to_visible(None, &vis(&["a"])), None);
}

#[test]
fn reconcile_drops_gone_paths_and_follows_a_lone_file() {
    let sel = Sel {
        section: Section::Staged,
        paths: strs(&["a", "b"]),
        anchor: "a".into(),
        primary: "b".into(),
    };
    let tree = |files: &[GitFile]| split_sections(files);
    let same = tree(&[f("M.", "a", None), f("M.", "b", None)]);
    assert_eq!(reconcile_selection(Some(&sel), &same), Some(sel.clone()));
    let less = tree(&[f("M.", "a", None)]);
    assert_eq!(
        reconcile_selection(Some(&sel), &less),
        Some(Sel {
            section: Section::Staged,
            paths: strs(&["a"]),
            anchor: "a".into(),
            primary: "a".into()
        })
    );
    let lone = select_one(Section::Staged, "a");
    assert_eq!(
        reconcile_selection(Some(&lone), &tree(&[f(".M", "a", None)])),
        Some(select_one(Section::Changes, "a"))
    );
    assert_eq!(
        reconcile_selection(Some(&lone), &tree(&[f(".M", "other", None)])),
        None
    );
    assert_eq!(reconcile_selection(None, &same), None);
}

#[test]
fn the_bulk_button_says_shown_with_a_filter() {
    let p = strs(&["a", "b"]);
    assert_eq!(
        bulk_action_filtered(Section::Staged, &p, false, false),
        Some(("Unstage all".into(), Target::All))
    );
    assert_eq!(
        bulk_action_filtered(Section::Changes, &p[..1], true, false),
        Some(("Stage shown".into(), Target::Paths(strs(&["a"]))))
    );
    assert_eq!(
        bulk_action_filtered(Section::Changes, &p[..1], false, true)
            .unwrap()
            .1,
        Target::Paths(strs(&["a"]))
    );
    assert_eq!(
        bulk_action_filtered(Section::Untracked, &p, false, false),
        Some(("Stage all".into(), Target::Paths(p.clone())))
    );
    assert_eq!(
        bulk_action(Section::Staged, &p, false),
        bulk_action_filtered(Section::Staged, &p, false, false)
    );
}

// ---- headless GPUI ----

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

/// A repo with one commit holding `a.txt`, `b.txt` and `src/x.rs`, `src/y.rs`.
fn repo(dir: &Path) {
    std::fs::create_dir_all(dir.join("src")).unwrap();
    git(dir, &["init", "-q", "-b", "main"]);
    for p in ["a.txt", "b.txt", "src/x.rs", "src/y.rs"] {
        std::fs::write(dir.join(p), "1\n").unwrap();
    }
    git(dir, &["add", "."]);
    git(dir, &["commit", "-q", "-m", "init"]);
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
            // Tall: the Worktrees rows sit under the branches and stashes,
            // and a click outside the window misses.
            h: 1400.,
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

    fn click_with(&self, cx: &mut TestAppContext, id: &str, mods: Modifiers) {
        let at = self
            .find(cx, id)
            .unwrap_or_else(|| panic!("no element {id}"))
            .center();
        self.visual(cx).simulate_click(at, mods);
    }

    fn click(&self, cx: &mut TestAppContext, id: &str) {
        self.click_with(cx, id, Modifiers::none());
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

    /// The directory the tab reads, once read.
    fn dir(&self, cx: &mut TestAppContext) -> Option<String> {
        self.main
            .read_with(cx, |m, _| m.git().dir(1).map(String::from))
    }

    fn pick_worktree(&self, cx: &mut TestAppContext, path: &str) {
        let main = self.main.clone();
        let path = path.to_string();
        cx.update_window(self.window.into(), |_, window, cx| {
            main.update(cx, |m, cx| m.pick_worktree(1, path, window, cx));
        })
        .unwrap();
    }
}

fn canon(p: &Path) -> String {
    std::fs::canonicalize(p)
        .unwrap()
        .to_string_lossy()
        .into_owned()
}

#[gpui::test]
fn a_picked_linked_worktree_is_where_the_tab_reads_and_writes(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let folder = tmp.path().join("repo");
    repo(&folder);
    let linked: PathBuf = tmp.path().join("linked");
    git(
        &folder,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "feat",
            linked.to_str().unwrap(),
        ],
    );
    // The main checkout and the linked one each have their own change.
    std::fs::write(folder.join("b.txt"), "main change\n").unwrap();
    std::fs::write(linked.join("a.txt"), "linked change\n").unwrap();
    let db = tmp.path().join("naru.db");
    seed(&db, &folder);
    let shell = open(cx, &db, tmp.path());
    let (folder_c, linked_c) = (canon(&folder), canon(&linked));

    // At first the tab reads the project's folder.
    shell.wait_for(cx, "git-file-changes-b.txt");
    assert!(!shell.has(cx, "git-file-changes-a.txt"));
    shell.wait_for(cx, "git-refs-toggle");
    shell.click(cx, "git-refs-toggle");
    let row = format!("git-worktree-row-{linked_c}");
    shell.wait_for(cx, &row);
    shell
        .main
        .read_with(cx, |m, _| assert_eq!(m.git().worktree(1), None));

    // Picking the linked worktree re-points the header, list and commit box.
    shell.click(cx, &row);
    shell.wait_for(cx, "git-file-changes-a.txt");
    assert!(!shell.has(cx, "git-file-changes-b.txt"));
    assert_eq!(shell.dir(cx).as_deref(), Some(linked_c.as_str()));
    shell.main.read_with(cx, |m, _| {
        assert_eq!(m.git().worktree(1), Some(linked_c.as_str()));
        assert_eq!(m.git().view(1).unwrap().status.branch, "feat");
    });
    // "current" stays the worktree at the project's folder, whatever the pick.
    shell.main.read_with(cx, |m, _| {
        let ws = &m.refs_of(1).unwrap().data.worktrees;
        let cur: Vec<&str> = ws
            .iter()
            .filter(|w| w.is_current)
            .map(|w| w.path.as_str())
            .collect();
        assert_eq!(cur, [folder_c.as_str()]);
    });

    // A write acts in the linked worktree only.
    shell.click(cx, "git-stage-changes-a.txt");
    shell.wait_for(cx, "git-file-staged-a.txt");
    assert_eq!(
        git(&linked, &["diff", "--cached", "--name-only"]),
        "a.txt\n"
    );
    assert_eq!(git(&folder, &["diff", "--cached", "--name-only"]), "");
    assert_eq!(git(&folder, &["status", "--porcelain"]), " M b.txt\n");

    // The commit box is the linked worktree's.
    shell.main.read_with(cx, |m, _| {
        assert_eq!(
            m.git().commit_info(1).unwrap().branch.as_deref(),
            Some("feat")
        );
    });

    // Back to the main checkout: its own change, nothing of the linked one.
    shell.pick_worktree(cx, &folder_c);
    shell.wait_for(cx, "git-file-changes-b.txt");
    assert!(!shell.has(cx, "git-file-staged-a.txt"));
    assert_eq!(shell.dir(cx).as_deref(), Some(folder_c.as_str()));
}

#[gpui::test]
fn an_unlisted_worktree_path_is_refused_and_a_stale_pick_falls_back(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let folder = tmp.path().join("repo");
    repo(&folder);
    // A real repo that is not one of this repo's worktrees.
    let other = tmp.path().join("other");
    repo(&other);
    std::fs::write(other.join("a.txt"), "other change\n").unwrap();
    std::fs::write(folder.join("b.txt"), "main change\n").unwrap();
    let db = tmp.path().join("naru.db");
    seed(&db, &folder);
    let shell = open(cx, &db, tmp.path());
    shell.wait_for(cx, "git-file-changes-b.txt");
    let before = shell.dir(cx);

    for bad in [
        canon(&other),
        format!("{}/", canon(&folder)),
        format!("{}/src", canon(&folder)),
        "/".to_string(),
    ] {
        shell.pick_worktree(cx, &bad);
        shell.wait(cx, "a read", |s, cx| s.dir(cx).is_some());
        cx.run_until_parked();
        shell.wait_for(cx, "git-file-changes-b.txt");
        assert!(!shell.has(cx, "git-file-changes-a.txt"), "{bad}");
        assert_eq!(shell.dir(cx), before, "{bad}");
        shell
            .main
            .read_with(cx, |m, _| assert_eq!(m.git().worktree(1), None));
    }
}

#[gpui::test]
fn tree_layout_sections_filter_and_multi_select_drive_git(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let folder = tmp.path().join("repo");
    repo(&folder);
    for p in ["src/x.rs", "src/y.rs", "a.txt"] {
        std::fs::write(folder.join(p), "2\n").unwrap();
    }
    let db = tmp.path().join("naru.db");
    seed(&db, &folder);
    let shell = open(cx, &db, tmp.path());
    shell.wait_for(cx, "git-file-changes-src/x.rs");

    // Flat is the default: no folder rows.
    assert!(!shell.has(cx, "git-dir-changes-src/"));
    shell.main.read_with(cx, |m, _| assert!(!m.git_tree_mode()));

    // Tree: a folder row, collapsible, with the count and its own buttons.
    shell.click(cx, "git-wt-mode-tree");
    shell.wait_for(cx, "git-dir-changes-src/");
    shell.main.read_with(cx, |m, _| assert!(m.git_tree_mode()));
    shell.click(cx, "git-dir-changes-src/");
    shell.wait_gone(cx, "git-file-changes-src/x.rs");
    assert!(shell.has(cx, "git-file-changes-a.txt"));
    shell.click(cx, "git-dir-changes-src/");
    shell.wait_for(cx, "git-file-changes-src/x.rs");

    // Multi-select: a plain click, then cmd-click toggles a second row.
    shell.click(cx, "git-file-changes-src/x.rs");
    shell.click_with(cx, "git-file-changes-src/y.rs", Modifiers::command());
    shell.wait_for(cx, "git-selbar");
    shell.main.read_with(cx, |m, _| {
        let s = m.git_list_selection(1).unwrap();
        assert_eq!(s.paths, strs(&["src/x.rs", "src/y.rs"]));
        assert_eq!(s.primary, "src/y.rs");
        // The diff shows the primary.
        assert_eq!(m.git_selection(1).unwrap().path, "src/y.rs");
    });
    assert!(shell.has(cx, "git-selcount"));

    // The selection bar's Stage acts on both and only those.
    shell.click(cx, "git-sel-stage");
    shell.wait_for(cx, "git-file-staged-src/y.rs");
    assert_eq!(
        git(&folder, &["diff", "--cached", "--name-only"]),
        "src/x.rs\nsrc/y.rs\n"
    );
    assert_eq!(
        git(&folder, &["status", "--porcelain"]),
        " M a.txt\nM  src/x.rs\nM  src/y.rs\n"
    );
    shell.wait_gone(cx, "git-selbar");

    // Shift-click ranges over the section's visible order.
    shell.click(cx, "git-file-staged-src/x.rs");
    shell.click_with(cx, "git-file-staged-src/y.rs", Modifiers::shift());
    shell.wait_for(cx, "git-selbar");
    shell.click(cx, "git-sel-clear");
    shell.wait_gone(cx, "git-selbar");

    // A collapsed section hides its rows, and is remembered.
    shell.click(cx, "git-section-staged");
    shell.wait_gone(cx, "git-file-staged-src/y.rs");
    shell
        .main
        .read_with(cx, |m, _| assert!(!m.git_section_open(Section::Staged)));
    shell.click(cx, "git-section-staged");
    shell.wait_for(cx, "git-file-staged-src/y.rs");

    // The filter shows matching rows only, and "shown" on the bulk button.
    shell.click(cx, "git-files-filter");
    cx.simulate_input(shell.window.into(), "a.t");
    shell.wait_gone(cx, "git-file-staged-src/x.rs");
    assert!(shell.has(cx, "git-file-changes-a.txt"));
    shell
        .main
        .read_with(cx, |m, _| assert_eq!(m.git_filter(1), "a.t"));
    shell.wait_for(cx, "git-bulk-changes");
    cx.simulate_input(shell.window.into(), "zzz");
    shell.wait_for(cx, "git-files-empty");
}

#[gpui::test]
fn a_listed_but_unreadable_pick_falls_back_and_is_forgotten(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let folder = tmp.path().join("repo");
    repo(&folder);
    let linked: PathBuf = tmp.path().join("linked");
    git(
        &folder,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "feat",
            linked.to_str().unwrap(),
        ],
    );
    std::fs::write(folder.join("b.txt"), "main change\n").unwrap();
    // Git still lists the worktree (not prunable) but cannot read it: its
    // HEAD is garbage, so `git status` there fails.
    std::fs::write(folder.join(".git/worktrees/linked/HEAD"), "garbage\n").unwrap();
    let db = tmp.path().join("naru.db");
    seed(&db, &folder);
    let shell = open(cx, &db, tmp.path());
    let (folder_c, linked_c) = (canon(&folder), canon(&linked));
    shell.wait_for(cx, "git-file-changes-b.txt");
    let before = shell.dir(cx);

    shell.pick_worktree(cx, &linked_c);
    // The tab reads the repo's own directory, with its refs, and the dead
    // pick is gone from the layout file.
    shell.wait(cx, "the pick to be forgotten", |_, _| {
        let raw = std::fs::read_to_string(tmp.path().join("layout.json")).unwrap();
        let v: serde_json::Value = serde_json::from_str(&raw).unwrap();
        v["panels"]["git-worktrees"].get("1").is_none()
    });
    shell.wait_for(cx, "git-file-changes-b.txt");
    assert_eq!(shell.dir(cx), before);
    shell.main.read_with(cx, |m, _| {
        assert_eq!(m.git().worktree(1), None);
        assert!(m.git().view(1).is_some());
        let ws = &m.refs_of(1).unwrap().data.worktrees;
        assert!(ws.iter().any(|w| w.path == folder_c), "{ws:?}");
    });
}
