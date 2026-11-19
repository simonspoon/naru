//! Headless (GPUI TestPlatform) checks of the Agent watcher (task 2906): the
//! job and queue nodes for a seeded project, a click on a job or a queued task
//! opening its board with the task panel on it, another process's commit
//! moving a job out, the 5 s poll, and the queue's collapse. Elements are found
//! by the ids `scripts/desktop-agent-watcher-live.sh` reads from the
//! accessibility tree. `claude` is pointed at a path that does not exist, so the
//! session list fails and the feed is the `agentsAvailable: false` one (jobs
//! with no sub-agents), and the test never reaches a real session.

use gpui::{
    AppContext as _, Bounds, Entity, Modifiers, Pixels, TestAppContext, VisualTestContext,
    WindowHandle,
};
use gpui_component::Root;
use naru::core::{Priority, Status, Store, TaskPatch};
use naru_desktop::Main;
use naru_desktop::data::Data;
use naru_desktop::layout::Layout;
use naru_desktop::watcher::TICK;
use std::path::Path;
use std::sync::Once;
use std::time::{Duration, Instant};

struct Shell {
    window: WindowHandle<Root>,
    main: Entity<Main>,
}

/// Project 1 "Alpha": task 1 in progress, 2 and 3 todo, 4 backlog blocking 3.
fn seed(db: &Path) -> Store {
    let mut store = Store::open(db).unwrap();
    let project = store
        .create_project("Alpha", None, None, None, None)
        .unwrap();
    for (description, status) in [
        ("running job", Status::InProgress),
        ("queued one", Status::Todo),
        ("queued blocked", Status::Todo),
        ("the blocker", Status::Backlog),
    ] {
        store
            .create_task(
                project.id,
                description,
                Priority::Medium,
                &[],
                None,
                None,
                None,
                Some(status),
            )
            .unwrap();
    }
    store.add_dependency(3, 4).unwrap();
    store
}

fn no_claude() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        // SAFETY: set once, before any thread of this process reads it.
        unsafe { std::env::set_var("NARU_CLAUDE_BIN", "/nonexistent/naru-desktop-test-claude") };
    });
}

fn open(cx: &mut TestAppContext, db: &Path, dir: &Path) -> Shell {
    no_claude();
    cx.executor().allow_parking();
    let layout = dir.join("layout.json");
    Layout {
        screen: "agent-watcher".into(),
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

    /// The feed has landed and the map and queue are drawn.
    fn ready(&self, cx: &mut TestAppContext) {
        self.wait(cx, "the watcher", |s, cx| {
            s.find(cx, "watcher-job-task-1").is_some() && s.find(cx, "watcher-queue").is_some()
        });
    }

    fn screen(&self, cx: &mut TestAppContext) -> String {
        self.main.read_with(cx, |m, _| m.screen())
    }
}

#[gpui::test]
fn the_job_the_queue_and_the_stats_are_drawn_with_the_claude_list_unavailable(
    cx: &mut TestAppContext,
) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    let _store = seed(&db);
    let shell = open(cx, &db, tmp.path());
    shell.ready(cx);
    for id in [
        "watcher-naru",
        "watcher-queue-task-2",
        "watcher-queue-task-3",
        "watcher-queue-toggle",
        "watcher-generated",
    ] {
        assert!(shell.find(cx, id).is_some(), "no {id}");
    }
    // The in-progress task is a job, never queued; the backlog one is neither.
    assert!(shell.find(cx, "watcher-queue-task-1").is_none());
    assert!(shell.find(cx, "watcher-queue-task-4").is_none());
    assert!(shell.find(cx, "watcher-job-task-2").is_none());
    shell.main.read_with(cx, |m, _| {
        let feed = m.watcher().feed().expect("loaded");
        assert!(!feed.agents_available);
        assert_eq!(feed.queue.len(), 2);
        assert!(feed.queue.iter().any(|q| q.id == 3 && q.blocked));
        assert!(m.watcher().error().is_none());
    });
    // The host strip follows (its first sample primes for ~200 ms).
    shell.wait(cx, "the stats", |s, cx| {
        s.find(cx, "watcher-stat-cpu").is_some()
            && s.find(cx, "watcher-stat-mem").is_some()
            && s.find(cx, "watcher-stat-gpu").is_some()
            && s.find(cx, "watcher-stat-disk").is_some()
    });
}

#[gpui::test]
fn clicking_the_job_opens_its_board_with_the_task_panel(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    let _store = seed(&db);
    let shell = open(cx, &db, tmp.path());
    shell.ready(cx);
    shell.click(cx, "watcher-job-task-1");
    shell.wait(cx, "the task panel", |s, cx| {
        s.find(cx, "task-panel").is_some()
    });
    assert_eq!(shell.screen(cx), "projects/1");
    assert_eq!(
        shell.main.read_with(cx, |m, _| m.board().selected()),
        Some(1)
    );
}

#[gpui::test]
fn clicking_a_queued_task_opens_its_board_with_the_task_panel(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    let _store = seed(&db);
    let shell = open(cx, &db, tmp.path());
    shell.ready(cx);
    shell.click(cx, "watcher-queue-task-2");
    shell.wait(cx, "the task panel", |s, cx| {
        s.find(cx, "task-panel").is_some()
    });
    assert_eq!(shell.screen(cx), "projects/1");
    assert_eq!(
        shell.main.read_with(cx, |m, _| m.board().selected()),
        Some(2)
    );
}

#[gpui::test]
fn another_process_closing_the_task_removes_the_job_and_the_poll_reloads(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    let mut store = seed(&db);
    let shell = open(cx, &db, tmp.path());
    shell.ready(cx);

    // The 5 s poll: a later read lands with a later clock.
    let before = shell
        .main
        .read_with(cx, |m, _| m.watcher().generated())
        .unwrap();
    std::thread::sleep(Duration::from_millis(1100));
    cx.executor()
        .advance_clock(TICK + Duration::from_millis(100));
    shell.wait(cx, "the poll's read", |s, cx| {
        s.main.read_with(cx, |m, _| m.watcher().generated()) > Some(before)
    });

    // Another connection finishes the job: the Changes path drops its node.
    store
        .update_task(
            1,
            &TaskPatch {
                status: Some(Status::Done),
                ..Default::default()
            },
        )
        .unwrap();
    shell.wait(cx, "the job to go", |s, cx| {
        s.find(cx, "watcher-job-task-1").is_none()
    });
    assert!(shell.find(cx, "watcher-queue-task-2").is_some());
}

#[gpui::test]
fn the_queue_collapses_from_its_heading(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    let _store = seed(&db);
    let shell = open(cx, &db, tmp.path());
    shell.ready(cx);
    shell.wait(cx, "the queued task", |s, cx| {
        s.find(cx, "watcher-queue-task-2").is_some()
    });
    shell.click(cx, "watcher-queue-toggle");
    shell.wait(cx, "the queue to collapse", |s, cx| {
        s.find(cx, "watcher-queue-task-2").is_none()
    });
    assert!(
        shell
            .main
            .read_with(cx, |m, _| m.watcher().queue_collapsed())
    );
    shell.click(cx, "watcher-queue-toggle");
    shell.wait(cx, "the queue to open", |s, cx| {
        s.find(cx, "watcher-queue-task-2").is_some()
    });
}
