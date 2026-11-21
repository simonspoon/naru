//! The Git tab's History mode (task 2932): the ported `gitGraph.ts` lane
//! tests and `gitHistory.ts` / `gitSearch.ts` rules, then headless (GPUI
//! TestPlatform) checks: the log in `git log` order on the current branch and
//! on all branches, a commit's files equal `git show --name-only`, a file's
//! diff as the commit made it, the message search, one file's log, Load more.

use gpui::{
    AppContext as _, Bounds, Entity, Modifiers, Pixels, TestAppContext, VisualTestContext,
    WindowHandle,
};
use gpui_component::Root;
use naru::core::{GitCommit, GitCommitFile, GitRef, GitRefKind, Store};
use naru_desktop::Main;
use naru_desktop::data::Data;
use naru_desktop::git_view::history::{
    EdgeKind, Filters, GraphEdge, GraphRow, LANE_COLORS, collapse_refs, commit_file_label,
    commit_status_word, layout, merge_page, order_refs, ref_text, result_label, row_label,
    stat_totals, subject_or_placeholder, totals_label,
};
use naru_desktop::layout::Layout;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

// ------------------------------------------------------------ gitGraph.ts

fn c(hash: &str, parents: &[&str]) -> GitCommit {
    GitCommit {
        hash: hash.into(),
        short_hash: hash.into(),
        author: "a".into(),
        date: "2026-01-01T00:00:00Z".into(),
        subject: hash.into(),
        parents: parents.iter().map(|p| p.to_string()).collect(),
        refs: Vec::new(),
    }
}

fn e(kind: EdgeKind, from: usize, to: usize, color: usize) -> GraphEdge {
    GraphEdge {
        kind,
        from,
        to,
        color,
    }
}

fn by_kind(edges: &[GraphEdge], kind: EdgeKind) -> Vec<GraphEdge> {
    edges.iter().filter(|x| x.kind == kind).copied().collect()
}

const W: usize = 8;

/// M merges F (second parent) into main; B1 is the fork point.
fn fork_merge() -> Vec<GitCommit> {
    vec![
        c("M", &["A", "F"]),
        c("F", &["B1"]),
        c("A", &["B1"]),
        c("B1", &["R"]),
        c("R", &[]),
    ]
}

#[test]
fn linear_history_is_one_lane_in_column_0() {
    let rows = layout(&[c("a", &["b"]), c("b", &["c"]), c("c", &[])], W);
    let shape: Vec<_> = rows.iter().map(|r| (r.col, r.lanes, r.overflow)).collect();
    assert_eq!(shape, vec![(0, 1, false); 3]);
    let k = rows[0].color;
    assert_eq!(rows[0].edges, vec![e(EdgeKind::Out, 0, 0, k)]);
    assert_eq!(
        rows[1].edges,
        vec![e(EdgeKind::In, 0, 0, k), e(EdgeKind::Out, 0, 0, k)]
    );
    assert_eq!(rows[2].edges, vec![e(EdgeKind::In, 0, 0, k)]);
}

#[test]
fn fork_two_children_converge_into_the_parent() {
    let rows = layout(&[c("x", &["p"]), c("y", &["p"]), c("p", &[])], W);
    assert_eq!(rows[0].col, 0);
    assert_eq!(rows[1].col, 1);
    assert_eq!(rows[1].lanes, 2);
    assert_eq!(
        by_kind(&rows[1].edges, EdgeKind::Out),
        vec![e(EdgeKind::Out, 1, 0, rows[0].color)]
    );
    assert_eq!(rows[2].lanes, 1);
    assert_eq!(rows[2].col, 0);
}

#[test]
fn merge_first_parent_continues_second_opens_a_lane() {
    let rows = layout(&fork_merge(), W);
    let m = &rows[0];
    assert_eq!(m.col, 0);
    let outs = by_kind(&m.edges, EdgeKind::Out);
    assert_eq!(outs.len(), 2);
    assert_eq!((outs[0].from, outs[0].to, outs[0].color), (0, 0, m.color));
    assert_eq!((outs[1].from, outs[1].to), (0, 1));
    assert_ne!(outs[1].color, m.color);
    assert_eq!(m.lanes, 2);
    assert_eq!(rows[1].col, 1);
    assert_eq!(rows[2].col, 0);
    assert_eq!(
        by_kind(&rows[2].edges, EdgeKind::Out),
        vec![e(EdgeKind::Out, 0, 1, rows[1].color)]
    );
    assert_eq!(rows[3].col, 1);
    assert_eq!(
        by_kind(&rows[3].edges, EdgeKind::In),
        vec![e(EdgeKind::In, 1, 1, rows[1].color)]
    );
}

#[test]
fn octopus_merge_opens_one_lane_per_extra_parent() {
    let rows = layout(
        &[
            c("m", &["a", "b", "d"]),
            c("a", &[]),
            c("b", &[]),
            c("d", &[]),
        ],
        W,
    );
    let outs = by_kind(&rows[0].edges, EdgeKind::Out);
    assert_eq!(outs.iter().map(|x| x.to).collect::<Vec<_>>(), vec![0, 1, 2]);
    let colors: std::collections::HashSet<_> = outs.iter().map(|x| x.color).collect();
    assert_eq!(colors.len(), 3);
    assert_eq!(rows[0].lanes, 3);
    assert_eq!((rows[1].col, rows[2].col, rows[3].col), (0, 1, 2));
}

#[test]
fn a_root_ends_its_lane_at_the_node() {
    let rows = layout(&[c("a", &["r"]), c("r", &[])], W);
    assert!(by_kind(&rows[1].edges, EdgeKind::Out).is_empty());
    assert_eq!(by_kind(&rows[1].edges, EdgeKind::In).len(), 1);
}

#[test]
fn two_roots_each_start_and_end_their_own_lane() {
    let rows = layout(
        &[c("a", &["r1"]), c("b", &["r2"]), c("r1", &[]), c("r2", &[])],
        W,
    );
    assert_eq!(rows[1].col, 1);
    assert_eq!(rows[2].col, 0);
    assert_eq!(rows[3].col, 1);
    assert!(by_kind(&rows[3].edges, EdgeKind::Out).is_empty());
    assert!(
        rows[3]
            .edges
            .contains(&e(EdgeKind::In, 1, 1, rows[1].color))
    );
}

#[test]
fn missing_parents_run_through_to_the_last_row() {
    let rows = layout(&[c("a", &["x"]), c("b", &["y"])], W);
    assert!(
        rows[1]
            .edges
            .contains(&e(EdgeKind::Through, 0, 0, rows[0].color))
    );
    assert!(
        rows[1]
            .edges
            .contains(&e(EdgeKind::Out, 1, 1, rows[1].color))
    );
    assert_eq!(rows[1].lanes, 2);
}

#[test]
fn every_prefix_lays_out_the_same() {
    let full = layout(&fork_merge(), W);
    for n in 0..=fork_merge().len() {
        assert_eq!(full[..n].to_vec(), layout(&fork_merge()[..n], W));
    }
    let wide = vec![
        c("m1", &["a", "b"]),
        c("a", &["c"]),
        c("b", &["c", "d"]),
        c("c", &["e"]),
        c("d", &["e"]),
        c("e", &[]),
    ];
    let all = layout(&wide, W);
    for n in 1..wide.len() {
        assert_eq!(all[..n].to_vec(), layout(&wide[..n], W));
    }
}

#[test]
fn a_parent_above_its_child_drops_the_edge_cleanly() {
    let rows = layout(&[c("P", &["Q"]), c("C", &["P"]), c("Q", &[])], W);
    assert_eq!(rows.len(), 3);
    assert!(by_kind(&rows[1].edges, EdgeKind::Out).is_empty());
    assert!(
        rows[2]
            .edges
            .iter()
            .any(|x| x.kind == EdgeKind::In && x.from == 0)
    );
    assert!(by_kind(&rows[2].edges, EdgeKind::Through).is_empty());
}

#[test]
fn self_parent_and_repeated_parents_are_ignored() {
    let rows = layout(&[c("a", &["a", "b", "b"]), c("b", &[])], W);
    assert_eq!(by_kind(&rows[0].edges, EdgeKind::Out).len(), 1);
}

#[test]
fn duplicate_hashes_are_skipped() {
    let rows = layout(
        &[c("a", &["b"]), c("b", &[]), c("a", &["b"]), c("b", &[])],
        W,
    );
    let hashes: Vec<_> = rows.iter().map(|r| r.hash.as_str()).collect();
    assert_eq!(hashes, vec!["a", "b"]);
}

#[test]
fn columns_past_the_cap_fold_into_the_last() {
    let rows = layout(
        &[
            c("m", &["a", "b", "d", "e", "f"]),
            c("a", &[]),
            c("b", &[]),
            c("d", &[]),
            c("e", &[]),
            c("f", &[]),
        ],
        3,
    );
    assert!(rows[0].overflow);
    assert_eq!(rows[0].lanes, 3);
    for r in &rows {
        assert!(r.lanes <= 3);
        assert!(r.col <= 2);
        for x in &r.edges {
            assert!(x.from <= 2 && x.to <= 2);
        }
    }
    assert_eq!(rows[5].col, 2);
    assert!(rows[5].overflow);
    assert!(layout(&fork_merge(), 3).iter().all(|r| !r.overflow));
}

#[test]
fn a_lane_keeps_its_colour_for_its_whole_life() {
    let rows = layout(
        &[
            c("m", &["a", "f"]),
            c("f", &["g"]),
            c("a", &["b"]),
            c("g", &["h"]),
            c("b", &[]),
            c("h", &[]),
        ],
        W,
    );
    let f_color = rows[0]
        .edges
        .iter()
        .find(|x| x.kind == EdgeKind::Out && x.to == 1)
        .unwrap()
        .color;
    assert_eq!(rows[1].color, f_color);
    assert!(rows[2].edges.contains(&e(EdgeKind::Through, 1, 1, f_color)));
    assert_eq!(rows[3].color, f_color);
    assert_eq!(rows[3].col, 1);
    assert!(rows[4].edges.contains(&e(EdgeKind::Through, 1, 1, f_color)));
}

#[test]
fn freed_columns_are_reused() {
    let rows = layout(
        &[
            c("m", &["a", "s1"]),
            c("s1", &["s2"]),
            c("a", &["b"]),
            c("s2", &["b"]),
            c("b", &["n"]),
            c("t", &["n"]),
            c("n", &[]),
        ],
        W,
    );
    assert_eq!(rows[0].lanes, 2);
    assert_eq!(rows[4].lanes, 1);
    assert_eq!(rows[5].col, 1);
    assert_eq!(rows.iter().map(|r| r.lanes).max(), Some(2));
}

#[test]
fn five_thousand_commits_on_thirty_branches_lay_out_quickly() {
    let (n, b) = (5000, 30);
    let mut commits = Vec::new();
    let mut last: Vec<Option<String>> = vec![None; b];
    for i in 0..n {
        let hash = format!("h{i}");
        let parents: Vec<&str> = last[i % b].as_deref().into_iter().collect();
        commits.push(c(&hash, &parents));
        last[i % b] = Some(hash);
    }
    commits.reverse();
    let t0 = Instant::now();
    let rows = layout(&commits, 40);
    let dt = t0.elapsed();
    assert_eq!(rows.len(), n);
    assert_eq!(rows.iter().map(|r| r.lanes).max(), Some(b));
    // Generous for a debug build; the web's bound is 500 ms.
    assert!(dt < Duration::from_secs(5), "{dt:?}");
}

#[test]
fn colours_stay_within_the_palette() {
    let parents: Vec<String> = (0..20).map(|i| format!("p{i}")).collect();
    let refs: Vec<&str> = parents.iter().map(String::as_str).collect();
    let rows: Vec<GraphRow> = layout(&[c("m", &refs)], 30);
    assert!(rows[0].edges.iter().all(|x| x.color < LANE_COLORS));
}

#[test]
fn collapse_refs_shows_at_most_max() {
    assert_eq!(collapse_refs(&["a", "b"], 3), (vec!["a", "b"], 0));
    assert_eq!(collapse_refs(&[1, 2, 3, 4, 5], 2), (vec![1, 2], 3));
    assert_eq!(collapse_refs(&[1, 2], 0), (vec![], 2));
    assert_eq!(collapse_refs::<i32>(&[], 3), (vec![], 0));
}

// ---------------------------------------------- gitHistory.ts / gitSearch.ts

fn r(kind: GitRefKind, name: &str, is_head: bool) -> GitRef {
    GitRef {
        kind,
        name: name.into(),
        is_head,
    }
}

#[test]
fn merge_page_drops_repeats() {
    let a = vec![c("a", &[]), c("b", &[])];
    let out = merge_page(&a, vec![c("b", &[]), c("d", &[]), c("d", &[])]);
    let h: Vec<_> = out.iter().map(|x| x.hash.as_str()).collect();
    assert_eq!(h, vec!["a", "b", "d"]);
}

#[test]
fn refs_order_and_text() {
    let refs = vec![
        r(GitRefKind::Tag, "v1", false),
        r(GitRefKind::Remote, "origin/main", false),
        r(GitRefKind::Branch, "dev", false),
        r(GitRefKind::Branch, "main", true),
    ];
    let names: Vec<_> = order_refs(&refs).into_iter().map(|x| x.name).collect();
    assert_eq!(names, vec!["main", "dev", "origin/main", "v1"]);
    assert_eq!(ref_text(&refs[3]), "HEAD → main");
    assert_eq!(ref_text(&refs[0]), "◇ v1");
    assert_eq!(
        ref_text(&r(GitRefKind::Head, "HEAD", true)),
        "HEAD (detached)"
    );
    assert_eq!(ref_text(&refs[1]), "origin/main");
}

fn f(
    status: &str,
    path: &str,
    orig: Option<&str>,
    a: Option<u32>,
    d: Option<u32>,
) -> GitCommitFile {
    GitCommitFile {
        status: status.into(),
        path: path.into(),
        orig_path: orig.map(String::from),
        added: a,
        deleted: d,
    }
}

#[test]
fn totals_labels_and_words() {
    let files = vec![
        f("M", "a", None, Some(3), Some(1)),
        f("R100", "n", Some("o"), Some(7), Some(1)),
        f("A", "img.png", None, None, None),
    ];
    assert_eq!(
        totals_label(stat_totals(&files)),
        "3 files, +10 −2, 1 binary"
    );
    assert_eq!(totals_label(stat_totals(&files[..1])), "1 file, +3 −1");
    assert_eq!(commit_status_word("R100"), "renamed");
    assert_eq!(commit_status_word("X"), "X");
    assert_eq!(commit_file_label(&files[1]), "o → n");
    assert_eq!(subject_or_placeholder("  "), ("(no message)".into(), true));
    let mut m = c("abc1234", &["p1", "p2"]);
    m.subject = "Merge".into();
    m.refs = vec![r(GitRefKind::Branch, "main", true)];
    assert_eq!(
        row_label(&m, "2026-01-01"),
        "Merge, a, 2026-01-01, abc1234, merge commit, refs: main"
    );
}

#[test]
fn filters_validate_before_they_are_sent() {
    let mut fl = Filters::default();
    assert!(fl.is_empty());
    fl.q = "  fix ".into();
    let lf = fl.to_log_filter().unwrap();
    assert_eq!(lf.text.as_deref(), Some("fix"));
    assert!(lf.author.is_none() && lf.path.is_none());
    fl.path = "../x".into();
    assert!(fl.problem().is_some());
    assert!(fl.to_log_filter().is_none());
    fl.path = "./src/".into();
    assert_eq!(fl.to_log_filter().unwrap().path.as_deref(), Some("src"));
    fl.since = "2026-13-01".into();
    assert!(fl.problem().is_some());
    fl.since = "2026-01-31".into();
    assert!(fl.problem().is_none());
    assert_eq!(result_label(1, false, false), "1 commit");
    assert_eq!(result_label(100, true, false), "100+ commits");
    assert!(result_label(3, false, true).starts_with("Search stopped after 10 s: 3 found"));
}

// ------------------------------------------------------------- headless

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

/// Three commits on two branches: `init` on main, `side` on the side branch,
/// `main two` on main (HEAD), each a second apart.
fn repo(dir: &Path) {
    std::fs::create_dir_all(dir).unwrap();
    git(dir, &["init", "-q", "-b", "main"]);
    let commit = |msg: &str, when: &str| {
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
                "commit",
                "-q",
                "-m",
                msg,
            ])
            .env("GIT_AUTHOR_DATE", when)
            .env("GIT_COMMITTER_DATE", when)
            .output()
            .unwrap();
        assert!(out.status.success());
    };
    std::fs::write(dir.join("a.txt"), "a\n").unwrap();
    std::fs::write(dir.join("b.txt"), "b\n").unwrap();
    git(dir, &["add", "."]);
    commit("init", "2026-01-01T10:00:00Z");
    git(dir, &["checkout", "-q", "-b", "side"]);
    std::fs::write(dir.join("s.txt"), "side\n").unwrap();
    std::fs::write(dir.join("a.txt"), "a side\n").unwrap();
    git(dir, &["add", "."]);
    commit("side", "2026-01-01T10:00:01Z");
    git(dir, &["checkout", "-q", "main"]);
    std::fs::write(dir.join("b.txt"), "b two\n").unwrap();
    git(dir, &["add", "."]);
    commit("main two", "2026-01-01T10:00:02Z");
}

fn log(dir: &Path, all: bool) -> Vec<String> {
    let mut args = vec!["log", "--format=%H"];
    if all {
        args.push("--all");
    }
    git(dir, &args).lines().map(String::from).collect()
}

/// The headless window's height (see `open`).
const WINDOW_H: f32 = 900.;

fn open(cx: &mut TestAppContext, db: &Path, dir: &Path, screen: &str) -> Shell {
    cx.executor().allow_parking();
    let layout = dir.join("layout.json");
    // Tall enough that the commit card (it shrinks and scrolls, task 2961)
    // still shows its parent buttons above an open diff: at the default
    // 1000x680 they sit below the card's clip and a click lands on the diff.
    Layout {
        screen: screen.into(),
        window: Some(naru_desktop::layout::Rect {
            x: 0.,
            y: 0.,
            w: 1000.,
            h: WINDOW_H,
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

    fn hashes(&self, cx: &mut TestAppContext) -> Vec<String> {
        self.main.read_with(cx, |m, _| m.git_history_hashes(1))
    }

    fn wait_hashes(&self, cx: &mut TestAppContext, want: &[String]) {
        let want = want.to_vec();
        let ok = {
            let want = want.clone();
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                cx.run_until_parked();
                cx.update_window(self.window.into(), |_, window, cx| {
                    window.refresh();
                    window.draw(cx).clear(cx);
                })
                .unwrap();
                if self.hashes(cx) == want {
                    break true;
                }
                if Instant::now() >= deadline {
                    break false;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        let got = self.hashes(cx);
        assert!(
            ok,
            "the log: got {} {:?}, want {}",
            got.len(),
            got.first(),
            want.len()
        );
    }
}

fn seed_one(db: &Path, folder: &Path) {
    let mut store = Store::open(db).unwrap();
    store
        .create_project("Alpha", None, None, Some(folder.to_str().unwrap()), None)
        .unwrap();
}

#[gpui::test]
fn history_lists_the_log_and_a_commit_its_files_and_diff(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let folder = tmp.path().join("repo");
    repo(&folder);
    let db = tmp.path().join("naru.db");
    seed_one(&db, &folder);
    let shell = open(cx, &db, tmp.path(), "projects/1/git");

    shell.wait_for(cx, "git-mode-history");
    assert!(!shell.has(cx, "git-history"));
    shell.click(cx, "git-mode-history");
    shell.wait_for(cx, "git-history");

    // Current branch: main's two commits, as git log has them.
    let main_log = log(&folder, false);
    assert_eq!(main_log.len(), 2);
    shell.wait_hashes(cx, &main_log);
    for h in &main_log {
        assert!(shell.has(cx, &format!("git-commit-{h}")), "row {h}");
    }

    // All branches: all three, in `git log --all` order, with two lanes.
    shell.click(cx, "git-history-all");
    let all = log(&folder, true);
    assert_eq!(all.len(), 3);
    shell.wait_hashes(cx, &all);
    shell.wait_for(cx, &format!("git-commit-{}", all[1]));
    let rows = shell.main.read_with(cx, |m, _| m.git_history_rows(1));
    assert_eq!(rows.iter().map(|r| r.lanes).max(), Some(2));

    // The side commit: its files equal git show --name-only.
    let side = git(&folder, &["rev-parse", "side"]).trim().to_string();
    shell.click(cx, &format!("git-commit-{side}"));
    shell.wait_for(cx, "git-history-detail");
    let want: Vec<String> = git(&folder, &["show", "--name-only", "--format=", &side])
        .lines()
        .filter(|l| !l.is_empty())
        .map(String::from)
        .collect();
    shell.wait(cx, "the side commit's files", |s, cx| {
        s.main.read_with(cx, |m, _| m.git_history_files(1)) == Some(want.clone())
    });
    shell.wait_for(cx, "git-history-file-a.txt");
    shell.wait_for(cx, "git-history-total");

    // A file's diff as the commit made it.
    shell.click(cx, "git-history-file-a.txt");
    shell.wait_for(cx, "git-diff-split");
    let text = shell.main.read_with(cx, |m, _| {
        m.git_history_diff_text(1).unwrap_or_default().to_string()
    });
    assert!(text.lines().any(|l| l == "-a"), "{text}");
    assert!(text.lines().any(|l| l == "+a side"), "{text}");

    // Its parent opens from the detail.
    let init = git(&folder, &["rev-parse", "main~1"]).trim().to_string();
    shell.click(cx, &format!("git-history-parent-{init}"));
    shell.wait(cx, "the parent picked", |s, cx| {
        s.main
            .read_with(cx, |m, _| m.git_history_selected(1).map(String::from))
            == Some(init.clone())
    });

    // One file's log: b.txt changed in init and main two.
    shell.wait_for(cx, "git-history-log-b.txt");
    shell.click(cx, "git-history-log-b.txt");
    let b_log: Vec<String> = git(&folder, &["log", "--format=%H", "--", "b.txt"])
        .lines()
        .map(String::from)
        .collect();
    assert_eq!(b_log.len(), 2);
    shell.wait_hashes(cx, &b_log);
    shell.wait_for(cx, "git-history-file-scope");
    shell.click(cx, "git-history-file-scope");
    shell.wait_hashes(cx, &all);

    // Back to the working tree.
    shell.click(cx, "git-mode-tree");
    shell.wait(cx, "history to go", |s, cx| !s.has(cx, "git-history"));
}

#[gpui::test]
fn the_message_search_narrows_the_log(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let folder = tmp.path().join("repo");
    repo(&folder);
    let db = tmp.path().join("naru.db");
    seed_one(&db, &folder);
    let shell = open(cx, &db, tmp.path(), "projects/1/git");
    shell.wait_for(cx, "git-mode-history");
    shell.click(cx, "git-mode-history");
    shell.wait_hashes(cx, &log(&folder, false));

    shell.click(cx, "git-history-filter-q");
    let mut v = shell.visual(cx);
    v.simulate_input("TWO");
    // The debounce runs on the test clock.
    cx.executor().advance_clock(Duration::from_millis(400));
    let two = git(&folder, &["rev-parse", "main"]).trim().to_string();
    shell.wait_hashes(cx, std::slice::from_ref(&two));
    shell.wait_for(cx, "git-history-count");
}

#[gpui::test]
fn load_more_appends_the_next_page(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let folder = tmp.path().join("repo");
    std::fs::create_dir_all(&folder).unwrap();
    git(&folder, &["init", "-q", "-b", "main"]);
    // 130 commits in one fast-import: more than one 100-commit page.
    let mut stream = String::new();
    for i in 0..130 {
        let msg = format!("c{i}");
        stream.push_str(&format!(
            "commit refs/heads/main\ncommitter t <t@t> {} +0000\ndata {}\n{}\n",
            1_700_000_000 + i,
            msg.len(),
            msg
        ));
    }
    let mut child = Command::new("git")
        .arg("-C")
        .arg(&folder)
        .args(["fast-import", "--quiet"])
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    use std::io::Write as _;
    child
        .stdin
        .take()
        .unwrap()
        .write_all(stream.as_bytes())
        .unwrap();
    assert!(child.wait().unwrap().success());
    git(&folder, &["reset", "-q", "--hard", "main"]);
    let db = tmp.path().join("naru.db");
    seed_one(&db, &folder);
    let shell = open(cx, &db, tmp.path(), "projects/1/git");
    shell.wait_for(cx, "git-mode-history");
    shell.click(cx, "git-mode-history");
    let full = log(&folder, false);
    assert_eq!(full.len(), 130);
    shell.wait_hashes(cx, &full[..100]);
    assert!(shell.main.read_with(cx, |m, _| m.git_history_has_more(1)));
    shell.wait_for(cx, "git-history-more");
    // The button is under 100 rows: scroll the list down to it first.
    let list = shell
        .find(cx, "git-history-list")
        .expect("the list")
        .center();
    for _ in 0..40 {
        shell.visual(cx).simulate_event(gpui::ScrollEvent {
            position: list,
            delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(-400.))),
            modifiers: Modifiers::none(),
            touch_phase: gpui::TouchPhase::Moved,
            source: gpui::ScrollSource::Pointer,
        });
    }
    shell.wait(cx, "Load more in view", |s, cx| {
        s.find(cx, "git-history-more")
            .is_some_and(|b| b.bottom() <= gpui::px(WINDOW_H))
    });
    shell.click(cx, "git-history-more");
    shell.wait_hashes(cx, &full);
    assert!(!shell.main.read_with(cx, |m, _| m.git_history_has_more(1)));
}
