//! Headless (GPUI TestPlatform) checks of the inbox screen (task 2895): the
//! three views, opening an item, the dwell that marks it read, and archive,
//! put back, assign and delete landing in the db. Elements are found by the
//! ids the live check (`scripts/desktop-inbox-live.sh`) reads from the
//! accessibility tree.

use gpui::{
    AppContext as _, Bounds, Entity, Modifiers, Pixels, TestAppContext, VisualTestContext,
    WindowHandle,
};
use gpui_component::Root;
use naru::core::{ArchiveOutcome, InboxKind, Priority, Status, Store};
use naru_desktop::Main;
use naru_desktop::data::Data;
use naru_desktop::inbox::{READ_DWELL, View};
use naru_desktop::layout::Layout;
use std::path::Path;
use std::time::{Duration, Instant};

struct Shell {
    window: WindowHandle<Root>,
    main: Entity<Main>,
}

/// Project 1 with task 1, and one inbox item per body (ids 1, 2, …) from it.
fn seed(db: &Path, bodies: &[&str]) -> Store {
    let mut store = Store::open(db).unwrap();
    let project = store
        .create_project("Alpha", None, None, None, None)
        .unwrap();
    let task = store
        .create_task(
            project.id,
            "origin",
            Priority::Medium,
            &[],
            None,
            None,
            None,
            Some(Status::Todo),
        )
        .unwrap();
    for body in bodies {
        store
            .create_inbox_item(Some("agent"), body, InboxKind::ChangeRequest, task.id)
            .unwrap();
    }
    store
}

fn open(cx: &mut TestAppContext, db: &Path, dir: &Path) -> Shell {
    cx.executor().allow_parking();
    let layout = dir.join("layout.json");
    Layout {
        screen: "inbox".into(),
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

    fn ready(&self, cx: &mut TestAppContext, items: usize) {
        self.wait(cx, "the inbox", |s, cx| {
            s.main.read_with(cx, |m, _| m.inbox().item_count()) == Some(items)
                && s.find(cx, "inbox-tab-new").is_some()
        });
    }

    fn open_item(&self, cx: &mut TestAppContext) -> Option<i64> {
        self.main.read_with(cx, |m, _| m.inbox().open_item())
    }
}

#[gpui::test]
fn the_views_split_the_list_and_another_process_moves_an_item(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    let mut store = seed(&db, &["fresh", "seen", "set aside"]);
    store.mark_inbox_item_read(2).unwrap();
    store.set_inbox_item_archived(3, true, None, None).unwrap();
    let shell = open(cx, &db, tmp.path());
    shell.ready(cx, 3);
    shell.wait(cx, "item 1 in New", |s, cx| {
        s.find(cx, "inbox-item-1").is_some()
    });
    assert!(shell.find(cx, "inbox-item-2").is_none());
    assert!(shell.find(cx, "inbox-item-3").is_none());

    shell.click(cx, "inbox-tab-read");
    shell.wait(cx, "item 2 in Read", |s, cx| {
        s.find(cx, "inbox-item-2").is_some() && s.find(cx, "inbox-item-1").is_none()
    });
    shell.click(cx, "inbox-tab-archived");
    shell.wait(cx, "item 3 in Archived", |s, cx| {
        s.find(cx, "inbox-item-3").is_some()
    });
    assert_eq!(
        shell.main.read_with(cx, |m, _| m.inbox().view()),
        View::Archived
    );

    // The CLI (another connection) archives item 1: it shows here.
    store.set_inbox_item_archived(1, true, None, None).unwrap();
    shell.wait(cx, "item 1 in Archived", |s, cx| {
        s.find(cx, "inbox-item-1").is_some()
    });
}

#[gpui::test]
fn an_item_held_open_past_the_dwell_is_read_and_stays_until_closed(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    let store = seed(&db, &["# Heading\n\nread me"]);
    let shell = open(cx, &db, tmp.path());
    shell.ready(cx, 1);
    shell.click(cx, "inbox-item-1");
    shell.wait(cx, "the body", |s, cx| s.find(cx, "inbox-body").is_some());
    assert_eq!(shell.open_item(cx), Some(1));
    assert!(
        store.get_inbox_item(1).unwrap().read_at.is_none(),
        "a click is not a read"
    );

    cx.executor()
        .advance_clock(READ_DWELL + Duration::from_millis(100));
    shell.wait(cx, "the read mark", |_, _| {
        store.get_inbox_item(1).unwrap().read_at.is_some()
    });
    // Read now, but still on New while it is open.
    shell.wait(cx, "the reload", |s, cx| {
        s.main.read_with(cx, |m, _| m.inbox().item_count()) == Some(1)
    });
    assert!(shell.find(cx, "inbox-item-1").is_some());
    shell.click(cx, "inbox-item-1");
    shell.wait(cx, "it to leave New", |s, cx| {
        s.find(cx, "inbox-item-1").is_none()
    });
}

#[gpui::test]
fn closing_before_the_dwell_leaves_it_unread(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    let store = seed(&db, &["glance"]);
    let shell = open(cx, &db, tmp.path());
    shell.ready(cx, 1);
    shell.click(cx, "inbox-item-1");
    shell.wait(cx, "the body", |s, cx| s.find(cx, "inbox-body").is_some());
    shell.click(cx, "inbox-item-1");
    shell.wait(cx, "closed", |s, cx| s.find(cx, "inbox-body").is_none());
    cx.executor().advance_clock(READ_DWELL * 2);
    cx.run_until_parked();
    std::thread::sleep(Duration::from_millis(200));
    cx.run_until_parked();
    assert!(store.get_inbox_item(1).unwrap().read_at.is_none());
}

#[gpui::test]
fn archive_put_back_assign_and_delete_write_through_the_store(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    let store = seed(&db, &["archive me", "assign me", "delete me"]);
    let shell = open(cx, &db, tmp.path());
    shell.ready(cx, 3);

    shell.click(cx, "inbox-item-1");
    shell.wait(cx, "actions", |s, cx| s.find(cx, "inbox-archive").is_some());
    shell.click(cx, "inbox-archive");
    shell.wait(cx, "archived", |_, _| {
        store.get_inbox_item(1).unwrap().archived_at.is_some()
    });
    shell.wait(cx, "it to leave New", |s, cx| {
        s.find(cx, "inbox-item-1").is_none()
    });
    assert_eq!(shell.open_item(cx), None);

    shell.click(cx, "inbox-tab-archived");
    shell.wait(cx, "it in Archived", |s, cx| {
        s.find(cx, "inbox-item-1").is_some()
    });
    shell.click(cx, "inbox-item-1");
    shell.wait(cx, "actions", |s, cx| s.find(cx, "inbox-archive").is_some());
    shell.click(cx, "inbox-archive");
    shell.wait(cx, "put back", |_, _| {
        store.get_inbox_item(1).unwrap().archived_at.is_none()
    });

    shell.click(cx, "inbox-tab-new");
    shell.wait(cx, "item 2", |s, cx| s.find(cx, "inbox-item-2").is_some());
    shell.click(cx, "inbox-item-2");
    shell.wait(cx, "actions", |s, cx| s.find(cx, "inbox-assign").is_some());
    shell.click(cx, "inbox-assign");
    shell.wait(cx, "the picker", |s, cx| {
        s.find(cx, "inbox-assign-1").is_some()
    });
    shell.click(cx, "inbox-assign-1");
    shell.wait(cx, "converted", |_, _| {
        store.get_inbox_item(2).unwrap().converted_task_id.is_some()
    });
    let item = store.get_inbox_item(2).unwrap();
    assert_eq!(item.archive_outcome, Some(ArchiveOutcome::ConvertedToTask));
    let task = store.get_task(item.converted_task_id.unwrap()).unwrap();
    assert_eq!((task.project_id, task.status), (1, Status::Backlog));

    shell.wait(cx, "item 3", |s, cx| s.find(cx, "inbox-item-3").is_some());
    shell.click(cx, "inbox-item-3");
    shell.wait(cx, "actions", |s, cx| s.find(cx, "inbox-delete").is_some());
    shell.click(cx, "inbox-delete");
    shell.wait(cx, "deleted", |_, _| store.get_inbox_item(3).is_err());
    shell.wait(cx, "it gone", |s, cx| s.find(cx, "inbox-item-3").is_none());
    assert_eq!(
        shell
            .main
            .read_with(cx, |m, _| m.inbox().error().map(String::from)),
        None
    );
}

#[gpui::test]
fn reopening_restarts_the_dwell(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    let store = seed(&db, &["again"]);
    let shell = open(cx, &db, tmp.path());
    shell.ready(cx, 1);
    let settle = |cx: &mut TestAppContext| {
        for _ in 0..5 {
            cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(40));
        }
    };
    shell.click(cx, "inbox-item-1");
    shell.wait(cx, "the body", |s, cx| s.find(cx, "inbox-body").is_some());
    cx.executor().advance_clock(Duration::from_secs(2));
    shell.click(cx, "inbox-item-1");
    shell.wait(cx, "closed", |s, cx| s.find(cx, "inbox-body").is_none());
    shell.click(cx, "inbox-item-1");
    shell.wait(cx, "reopened", |s, cx| s.find(cx, "inbox-body").is_some());
    // The first opening's timer is due now; it must not count.
    cx.executor().advance_clock(Duration::from_millis(1500));
    settle(cx);
    assert!(
        store.get_inbox_item(1).unwrap().read_at.is_none(),
        "an earlier opening's dwell marked it"
    );
    cx.executor().advance_clock(Duration::from_secs(2));
    shell.wait(cx, "the read mark", |_, _| {
        store.get_inbox_item(1).unwrap().read_at.is_some()
    });
}
