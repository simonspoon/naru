//! Headless (GPUI TestPlatform) checks of the Agent watcher (task 2906): the
//! job and queue nodes for a seeded project, a click on a job or a queued task
//! opening its board with the task panel on it, another process's commit
//! moving a job out, the 5 s poll, and the queue's collapse. Elements are found
//! by the ids `scripts/desktop-agent-watcher-live.sh` reads from the
//! accessibility tree. `claude` is pointed at a path that does not exist, so the
//! session list fails and the feed is the `agentsAvailable: false` one (jobs
//! with no sub-agents), and the test never reaches a real session.

mod common;

use gpui::{
    AppContext as _, Bounds, Entity, Modifiers, MouseButton, Pixels, ScrollDelta, ScrollEvent,
    TestAppContext, VisualTestContext, WindowHandle, point, px,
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

fn view(shell: &Shell, cx: &mut TestAppContext) -> naru_desktop::orbit_layout::ViewBox {
    shell.main.read_with(cx, |m, _| m.watcher().view().unwrap())
}

fn wheel(shell: &Shell, cx: &mut TestAppContext, at: gpui::Point<Pixels>, dy: f32) {
    shell.visual(cx).simulate_event(ScrollEvent {
        position: at,
        // GPUI's delta is the content's; `dy` is the web's (up = negative).
        delta: ScrollDelta::Pixels(point(px(0.), px(-dy))),
        ..Default::default()
    });
    cx.run_until_parked();
}

/// A point on the map's empty corner (no node, no queue, no zoom button).
fn background(shell: &Shell, cx: &mut TestAppContext) -> gpui::Point<Pixels> {
    let b = shell.find(cx, "watcher-map").unwrap();
    point(b.left() + px(20.), b.bottom() - px(20.))
}

#[gpui::test]
fn the_wheel_zooms_about_the_pointer_within_the_limits_and_fit_returns(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    let _store = seed(&db);
    let shell = open(cx, &db, tmp.path());
    shell.ready(cx);
    assert!(shell.main.read_with(cx, |m, _| m.watcher().fitted()));
    let fit = view(&shell, cx);

    // Wheel up (negative) zooms in; the map point under the cursor stays put.
    let at = background(&shell, cx);
    let b = shell.find(cx, "watcher-map").unwrap();
    let (size, k) = {
        let (w, h) = shell.main.read_with(cx, |m, _| m.watcher().map_size());
        ((w, h), (w as f64 / fit.w).min(h as f64 / fit.h))
    };
    let local = (f32::from(at.x - b.left()), f32::from(at.y - b.top()));
    let before = (
        fit.x + (f64::from(local.0) - (f64::from(size.0) - fit.w * k) / 2.0) / k,
        fit.y + (f64::from(local.1) - (f64::from(size.1) - fit.h * k) / 2.0) / k,
    );
    wheel(&shell, cx, at, -200.);
    let zoomed = view(&shell, cx);
    assert!(zoomed.w < fit.w && zoomed.h < fit.h);
    assert!(!shell.main.read_with(cx, |m, _| m.watcher().fitted()));
    let k2 = (size.0 as f64 / zoomed.w).min(size.1 as f64 / zoomed.h);
    let after = (
        zoomed.x + (f64::from(local.0) - (f64::from(size.0) - zoomed.w * k2) / 2.0) / k2,
        zoomed.y + (f64::from(local.1) - (f64::from(size.1) - zoomed.h * k2) / 2.0) / k2,
    );
    assert!((before.0 - after.0).abs() < 0.01 && (before.1 - after.1).abs() < 0.01);

    // The limits: a huge zoom stops at VIEW_MIN across, a huge out at VIEW_MAX.
    for _ in 0..20 {
        wheel(&shell, cx, at, -2000.);
    }
    let min = view(&shell, cx);
    assert!((min.w.min(min.h) - naru_desktop::orbit_layout::VIEW_MIN).abs() < 0.01);
    for _ in 0..40 {
        wheel(&shell, cx, at, 2000.);
    }
    let max = view(&shell, cx);
    assert!((max.w.max(max.h) - naru_desktop::orbit_layout::VIEW_MAX).abs() < 0.01);

    shell.click(cx, "watcher-fit");
    assert!(shell.main.read_with(cx, |m, _| m.watcher().fitted()));
    assert_eq!(view(&shell, cx), fit);
}

#[gpui::test]
fn the_zoom_buttons_zoom_about_the_centre(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    let _store = seed(&db);
    let shell = open(cx, &db, tmp.path());
    shell.ready(cx);
    let fit = view(&shell, cx);
    shell.click(cx, "watcher-zoom-in");
    let z = view(&shell, cx);
    assert!((z.w - fit.w / 1.25).abs() < 0.01);
    assert!((z.x + z.w / 2.0 - (fit.x + fit.w / 2.0)).abs() < 0.01);
    shell.click(cx, "watcher-zoom-out");
    let back = view(&shell, cx);
    assert!((back.w - fit.w).abs() < 0.01 && (back.x - fit.x).abs() < 0.01);
}

#[gpui::test]
fn dragging_the_background_pans_and_a_drag_ending_on_a_job_is_not_a_click(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    let _store = seed(&db);
    let shell = open(cx, &db, tmp.path());
    shell.ready(cx);
    let fit = view(&shell, cx);
    let from = background(&shell, cx);
    let to = from + point(px(60.), px(-40.));
    let mut v = shell.visual(cx);
    v.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    v.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    v.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    let panned = view(&shell, cx);
    assert_eq!((panned.w, panned.h), (fit.w, fit.h));
    // The content follows the pointer: the view moves the other way.
    assert!(
        panned.x < fit.x && panned.y > fit.y,
        "{fit:?} -> {panned:?}"
    );
    assert!(!shell.main.read_with(cx, |m, _| m.watcher().fitted()));

    // A press on the job dragged away and released on it again is a pan.
    let job = shell.find(cx, "watcher-job-task-1").unwrap().center();
    let mut v = shell.visual(cx);
    v.simulate_mouse_down(job, MouseButton::Left, Modifiers::none());
    v.simulate_mouse_move(
        job + point(px(30.), px(0.)),
        MouseButton::Left,
        Modifiers::none(),
    );
    let job2 = shell.find(cx, "watcher-job-task-1").unwrap().center();
    v.simulate_mouse_up(job2, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(shell.screen(cx), "agent-watcher");

    // The wheel over the queue does not zoom the map.
    let held = view(&shell, cx);
    let q = shell.find(cx, "watcher-queue").unwrap().center();
    wheel(&shell, cx, q, -300.);
    assert_eq!(view(&shell, cx), held);
}

#[gpui::test]
fn a_trackpad_pinch_zooms_about_the_pointer(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    let _store = seed(&db);
    let shell = open(cx, &db, tmp.path());
    shell.ready(cx);
    let fit = view(&shell, cx);
    let at = background(&shell, cx);
    shell.visual(cx).simulate_event(gpui::PinchEvent {
        position: at,
        delta: 0.25,
        ..Default::default()
    });
    cx.run_until_parked();
    let z = view(&shell, cx);
    assert!((z.w - fit.w / 1.25).abs() < 0.01, "{fit:?} -> {z:?}");
}

/// Hover over a node (task 2974): the block opens beside it, with the
/// web's empty-state line when there is nothing to read (no session matched,
/// as `claude` is unavailable here; Naru not live), and closes off it.
#[gpui::test]
fn hovering_a_node_shows_its_block_with_the_empty_state(cx: &mut TestAppContext) {
    use naru_desktop::watcher::HoverSrc;
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    let _store = seed(&db);
    let shell = open(cx, &db, tmp.path());
    shell.ready(cx);
    let hover_key = |shell: &Shell, cx: &mut TestAppContext| {
        shell.main.read_with(cx, |m, _| {
            m.watcher().hover().map(|h| (h.key.clone(), h.src.clone()))
        })
    };

    let job = shell.find(cx, "watcher-job-task-1").unwrap().center();
    shell
        .visual(cx)
        .simulate_mouse_move(job, None, Modifiers::none());
    shell.wait(cx, "the job's hover block", |s, cx| {
        s.find(cx, "watcher-hover").is_some() && s.find(cx, "watcher-hover-empty").is_some()
    });
    assert_eq!(
        hover_key(&shell, cx),
        Some(("task-1".to_string(), HoverSrc::None))
    );
    // Kept inside the map (beside the job when there is room; over it, as
    // the web's `placeHover`, in a window too narrow for either side).
    let block = shell.find(cx, "watcher-hover").unwrap();
    let map = shell.find(cx, "watcher-map").unwrap();
    assert!(
        block.left() >= map.left() && block.right() <= map.right() && block.top() >= map.top(),
        "{block:?} outside {map:?}"
    );

    let naru = shell.find(cx, "watcher-naru").unwrap().center();
    shell
        .visual(cx)
        .simulate_mouse_move(naru, None, Modifiers::none());
    shell.wait(cx, "Naru's hover block", |s, cx| {
        s.main
            .read_with(cx, |m, _| m.watcher().hover().map(|h| h.key.clone()))
            == Some("naru".to_string())
            && s.find(cx, "watcher-hover-empty").is_some()
    });
    assert_eq!(hover_key(&shell, cx).unwrap().1, HoverSrc::Naru);

    let off = background(&shell, cx);
    shell
        .visual(cx)
        .simulate_mouse_move(off, None, Modifiers::none());
    shell.wait(cx, "the block to close", |s, cx| {
        s.find(cx, "watcher-hover").is_none()
    });
}

/// Tool-call bursts (task 2974): a call new since the previous feed leaves
/// its node as a chip, drawn on the map, and is gone once faded; the feed it
/// was recorded from does not burst it again.
#[gpui::test]
fn a_new_tool_call_bursts_from_its_job_once_and_fades(cx: &mut TestAppContext) {
    use naru_desktop::orbit_layout::Tool;
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    let _store = seed(&db);
    let shell = open(cx, &db, tmp.path());
    shell.ready(cx);
    let feed = shell
        .main
        .read_with(cx, |m, _| m.watcher().feed().cloned().unwrap());
    let mut busy = feed.clone();
    busy.jobs[0].tools = vec![Tool {
        at: busy.now,
        name: "Bash".into(),
        summary: "cargo test -p naru-desktop".into(),
        error: false,
    }];
    shell.main.update(cx, |m, cx| {
        // The first feed after opening has landed, so this one is new.
        assert!(m.watcher_mut().note_bursts(&busy));
        assert!(!m.watcher_mut().note_bursts(&busy));
        cx.notify();
    });
    assert_eq!(
        shell.main.read_with(cx, |m, _| m.watcher().bursts()),
        vec![("task-1".to_string(), vec!["$ Bash cargo".to_string()])]
    );
    std::thread::sleep(Duration::from_millis(50));
    shell.wait(cx, "the chip", |s, cx| {
        s.find(cx, "watcher-chip-task-1-1-0").is_some()
    });
    // It leaves sideways from the job's edge.
    let chip = shell.find(cx, "watcher-chip-task-1-1-0").unwrap();
    let disc = shell.find(cx, "watcher-job-task-1").unwrap();
    assert!(chip.left() >= disc.right() || chip.right() <= disc.left());

    shell.main.update(cx, |m, cx| {
        m.watcher_mut()
            .expire_bursts(Instant::now() + Duration::from_secs(4));
        cx.notify();
    });
    shell.wait(cx, "the chip to fade", |s, cx| {
        s.find(cx, "watcher-chip-task-1-1-0").is_none()
    });
}

#[gpui::test]
fn collapsing_the_stats_leaves_one_short_line_of_percents(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    let _store = seed(&db);
    let shell = open(cx, &db, tmp.path());
    shell.ready(cx);
    shell.wait(cx, "the stats", |s, cx| {
        s.find(cx, "watcher-stat-disk").is_some()
    });
    let open_card = shell.find(cx, "watcher-stats").unwrap();

    shell.click(cx, "watcher-stats-toggle");
    shell.wait(cx, "the collapsed stats", |s, cx| {
        s.main.read_with(cx, |m, _| m.watcher().stats_collapsed())
    });
    let watcher = shell.find(cx, "watcher").unwrap();
    let card = shell.find(cx, "watcher-stats").unwrap();
    // `.orbit-stats { align-self: flex-start }`: the strip hugs its line, it
    // never stretches across the watcher.
    assert!(
        card.size.width < watcher.size.width / 2.,
        "collapsed card {card:?} stretches across the watcher {watcher:?}"
    );
    assert!(card.size.height < open_card.size.height / 2.);
    // The four percents sit on one line, left to right.
    let mut last_x = None;
    for id in ["cpu", "mem", "gpu", "disk"] {
        let b = shell.find(cx, &format!("watcher-stat-{id}")).unwrap();
        assert!(card.contains(&b.center()), "{id} {b:?} outside {card:?}");
        assert!(
            (b.center().y - card.center().y).abs() < px(4.),
            "{id} not on the card's line"
        );
        assert!(last_x.is_none_or(|x| b.origin.x > x), "{id} out of order");
        last_x = Some(b.origin.x);
    }

    shell.click(cx, "watcher-stats-toggle");
    shell.wait(cx, "the expanded stats", |s, cx| {
        !s.main.read_with(cx, |m, _| m.watcher().stats_collapsed())
    });
    assert_eq!(
        shell.find(cx, "watcher-stats").unwrap().size,
        open_card.size
    );
}
