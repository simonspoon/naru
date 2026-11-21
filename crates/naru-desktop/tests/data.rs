//! The phase 2 acceptance (task 2892), headless: against a temp `NARU_DB`
//! the app shows the project count `naru project list` prints, and follows a
//! change another process makes.
//!
//! Runs the real `naru` CLI from the same target dir, so build it first
//! (`cargo build --bin naru`; `scripts/desktop-check.sh` does).

mod common;

use gpui::{Entity, TestAppContext};
use naru_desktop::Main;
use naru_desktop::data::Data;
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

fn naru_bin() -> PathBuf {
    // target/<profile>/deps/data-<hash> → target/<profile>/naru
    let exe = std::env::current_exe().unwrap();
    let bin = exe.parent().unwrap().parent().unwrap().join("naru");
    assert!(
        bin.exists(),
        "{} is missing: run `cargo build --bin naru` first",
        bin.display()
    );
    bin
}

/// Runs the CLI in `NARU_HOME` (the temp dir), not in this repo, whose root
/// commit `project create` would bind to the first project.
fn cli(args: &[&str]) -> serde_json::Value {
    let out = Command::new(naru_bin())
        .args(args)
        .current_dir(std::env::var("NARU_HOME").unwrap())
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "naru {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

fn wait_for_count(cx: &mut TestAppContext, main: &Entity<Main>, want: usize) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        cx.run_until_parked();
        let got = main.read_with(cx, |m, _| m.project_count());
        if got == Some(want) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "the app shows {got:?} projects, `naru project list` has {want}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[gpui::test]
fn shows_the_project_count_naru_project_list_prints(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    // SAFETY: the only test in this binary, so nothing else reads the
    // environment while it is written. The CLI children inherit it.
    unsafe {
        std::env::set_var("NARU_DB", tmp.path().join("naru.db"));
        std::env::set_var("NARU_HOME", tmp.path());
        std::env::set_var("NARU_SERVE_URL", "http://127.0.0.1:7771");
        // The first screen is the CC Dashboard, whose load ingests transcripts
        // on the data thread: an empty tree, not the real ~/.claude (thousands
        // of sessions would hold the thread past this test's wait).
        std::env::set_var("NARU_CC_PROJECTS_DIR", tmp.path().join("projects"));
        std::env::set_var("NARU_CC_LEDGER", tmp.path().join("headless.jsonl"));
        std::env::set_var("NARU_CC_TOKEN", "test");
        std::env::set_var("NARU_CC_USAGE_URL", "http://127.0.0.1:9/");
    }
    for name in ["one", "two", "three"] {
        cli(&["project", "create", name]);
    }
    let listed = cli(&["project", "list"]).as_array().unwrap().len();
    assert_eq!(listed, 3);

    // The data thread is a real one, outside the test scheduler.
    cx.executor().allow_parking();
    // The app's own path: Store::open_default on the data thread.
    let (_, main) = cx.update(|cx| {
        gpui_component::init(cx);
        common::open_main(cx, Data::open_default(), tmp.path().join("layout.json"))
            .expect("open the main window")
    });
    wait_for_count(cx, &main, listed);

    // Another process commits: the data_version poll picks it up.
    cli(&["project", "create", "four"]);
    let listed = cli(&["project", "list"]).as_array().unwrap().len();
    assert_eq!(listed, 4);
    wait_for_count(cx, &main, listed);
}
