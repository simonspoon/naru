//! Headless (GPUI TestPlatform) checks of the shell header's own controls
//! (task 2981): Naru's version under the wordmark, the project switcher and
//! its RECENT menu, the Inbox link's unread badge, and the plan-limit chips.
//! The live controls are in `tests/live.rs`. Elements are found by the ids
//! `docs/desktop.md` lists.

mod common;

use gpui::{
    AppContext as _, Bounds, Entity, Modifiers, Pixels, TestAppContext, VisualTestContext,
    WindowHandle,
};
use gpui_component::Root;
use naru::core::{CcUsage, InboxKind, Priority, ProjectGitStatus, Status, Store};
use naru_desktop::Main;
use naru_desktop::data::Data;
use naru_desktop::layout::Layout;
use naru_desktop::serve::Serve;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::time::{Duration, Instant};

struct Shell {
    window: WindowHandle<Root>,
    main: Entity<Main>,
}

/// Projects 1 and 2 (Alpha, Beta), a todo and an in-progress task on Alpha,
/// and two unread inbox items from Alpha's first task.
fn seed(db: &Path) -> Store {
    let mut store = Store::open(db).unwrap();
    let alpha = store
        .create_project("Alpha", None, None, None, None)
        .unwrap();
    store
        .create_project("Beta", None, None, None, None)
        .unwrap();
    let make = |store: &mut Store, status| {
        store
            .create_task(
                alpha.id,
                "work",
                Priority::Medium,
                &[],
                None,
                None,
                None,
                Some(status),
            )
            .unwrap()
    };
    let todo = make(&mut store, Status::Todo);
    make(&mut store, Status::InProgress);
    for body in ["one", "two"] {
        store
            .create_inbox_item(Some("agent"), body, InboxKind::ChangeRequest, todo.id)
            .unwrap();
    }
    store
}

fn open(cx: &mut TestAppContext, db: &Path, dir: &Path, screen: &str) -> Shell {
    cx.executor().allow_parking();
    let layout = dir.join("layout.json");
    Layout {
        screen: screen.into(),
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

    fn screen(&self, cx: &mut TestAppContext) -> String {
        self.main.read_with(cx, |m, _| m.screen())
    }
}

#[gpui::test]
fn the_switcher_chips_show_the_branch_and_the_dirty_dot(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    seed(&db);
    let shell = open(cx, &db, tmp.path(), "projects/1");
    shell.wait(cx, "the chip", |s, cx| {
        s.find(cx, "project-switcher").is_some()
    });
    assert!(shell.find(cx, "project-switcher-dirty").is_none());
    let git = |project_id: i64, branch: &str, dirty: i64| {
        serde_json::from_value::<ProjectGitStatus>(serde_json::json!({
            "project_id": project_id,
            "git": {"branch": branch, "dirty": dirty, "ahead": 0, "behind": 0},
        }))
        .unwrap()
    };
    shell.main.update(cx, |m, cx| {
        m.set_header_git(Some(vec![git(1, "main", 2), git(2, "feature", 0)]), cx)
    });
    // Project 1: dirty on the default branch, so a dot and no branch tag.
    shell.wait(cx, "the dot", |s, cx| {
        s.find(cx, "project-switcher-dirty").is_some()
    });
    assert!(shell.find(cx, "project-switcher-branch").is_none());
    // In the menu: project 2 is clean on `feature`, so a tag and no dot.
    shell.click(cx, "project-switcher");
    shell.wait(cx, "the menu", |s, cx| {
        s.find(cx, "project-switcher-row-2-branch").is_some()
    });
    assert!(shell.find(cx, "project-switcher-row-1-dirty").is_some());
    assert!(shell.find(cx, "project-switcher-row-1-branch").is_none());
    assert!(shell.find(cx, "project-switcher-row-2-dirty").is_none());
    // No read: no marks.
    shell.main.update(cx, |m, cx| m.set_header_git(None, cx));
    shell.wait(cx, "the marks to go", |s, cx| {
        s.find(cx, "project-switcher-row-2-branch").is_none()
            && s.find(cx, "project-switcher-dirty").is_none()
    });
}

fn usage(five: Option<f64>, seven: Option<f64>) -> CcUsage {
    let w = |u: Option<f64>| u.map(|u| serde_json::json!({"utilization": u, "resets_at": null}));
    serde_json::from_value(serde_json::json!({
        "five_hour": w(five), "seven_day": w(seven), "seven_day_opus": null,
        "seven_day_sonnet": null, "extra_usage": null, "plan_tier": null, "fetched_at_unix": 0,
    }))
    .unwrap()
}

#[gpui::test]
fn the_switcher_shows_the_open_project_lists_recents_and_opens_one(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    seed(&db);
    let shell = open(cx, &db, tmp.path(), "projects/1");
    shell.wait(cx, "the chip", |s, cx| {
        s.find(cx, "project-switcher").is_some()
    });
    // Closed: no menu; open: the recents, and the search row.
    assert!(shell.find(cx, "project-switcher-search").is_none());
    shell.click(cx, "project-switcher");
    shell.wait(cx, "the menu", |s, cx| {
        s.find(cx, "project-switcher-search").is_some()
            && s.find(cx, "project-switcher-row-2").is_some()
    });
    assert!(shell.main.read_with(cx, |m, _| m.header_menu_open()));
    // Nothing was opened yet, so the first projects stand in for recents.
    assert!(shell.find(cx, "project-switcher-row-1").is_some());
    assert!(shell.find(cx, "project-switcher-row-2").is_some());

    // Choosing a row opens that project, closes the menu and remembers it.
    shell.click(cx, "project-switcher-row-2");
    shell.wait(cx, "the project", |s, cx| {
        s.screen(cx) == "projects/2" && s.find(cx, "project-switcher-search").is_none()
    });
    assert!(!shell.main.read_with(cx, |m, _| m.header_menu_open()));
    assert_eq!(
        Layout::load(&tmp.path().join("layout.json")).panels["projects"]["recent"],
        serde_json::json!([2])
    );

    // The next menu lists the remembered project, and only it.
    shell.click(cx, "project-switcher");
    shell.wait(cx, "the menu", |s, cx| {
        s.find(cx, "project-switcher-search").is_some()
    });
    assert!(shell.find(cx, "project-switcher-row-2").is_some());
    assert!(shell.find(cx, "project-switcher-row-1").is_none());

    // Escape closes it.
    shell.visual(cx).simulate_keystrokes("escape");
    shell.wait(cx, "the menu to close", |s, cx| {
        s.find(cx, "project-switcher-search").is_none()
    });

    // A press outside closes it too.
    shell.click(cx, "project-switcher");
    shell.wait(cx, "the menu", |s, cx| {
        s.find(cx, "project-switcher-search").is_some()
    });
    let at = gpui::point(gpui::px(900.), gpui::px(500.));
    shell.visual(cx).simulate_click(at, Modifiers::none());
    shell.wait(cx, "the menu to close", |s, cx| {
        s.find(cx, "project-switcher-search").is_none()
    });
    assert_eq!(shell.screen(cx), "projects/2");

    // "Search all…" hands over to the cmd-k switcher.
    shell.click(cx, "project-switcher");
    shell.wait(cx, "the menu", |s, cx| {
        s.find(cx, "project-switcher-search").is_some()
    });
    shell.click(cx, "project-switcher-search");
    shell.wait(cx, "the command switcher", |s, cx| {
        s.find(cx, "switcher-panel").is_some() && s.find(cx, "project-switcher-search").is_none()
    });
}

#[gpui::test]
fn the_chip_says_projects_when_no_project_is_open(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    seed(&db);
    let shell = open(cx, &db, tmp.path(), "kb");
    shell.wait(cx, "the chip", |s, cx| {
        s.find(cx, "project-switcher").is_some()
    });
    assert!(
        shell
            .visual(cx)
            .debug_bounds("project-switcher")
            .is_some_and(|b| b.size.width > gpui::px(0.))
    );
}

#[gpui::test]
fn the_inbox_link_counts_what_is_unread_and_opens_the_inbox(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    let store = seed(&db);
    let shell = open(cx, &db, tmp.path(), "kb");
    shell.wait(cx, "the badge", |s, cx| {
        s.main.read_with(cx, |m, _| m.header_unread()) == 2
            && s.find(cx, "header-inbox-badge").is_some()
    });
    // A read item is not counted (another process commits: `Changes`).
    let mut store = store;
    store.mark_inbox_item_read(1).unwrap();
    shell.wait(cx, "the count to fall", |s, cx| {
        s.main.read_with(cx, |m, _| m.header_unread()) == 1
    });
    // Nor is an archived one.
    store.set_inbox_item_archived(2, true, None, None).unwrap();
    shell.wait(cx, "the badge to go", |s, cx| {
        s.find(cx, "header-inbox-badge").is_none()
    });

    shell.click(cx, "header-inbox");
    shell.wait(cx, "the inbox", |s, cx| s.screen(cx) == "inbox");
}

#[gpui::test]
fn the_usage_chips_show_the_metered_windows_and_nothing_while_unread(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    seed(&db);
    let shell = open(cx, &db, tmp.path(), "kb");
    shell.wait(cx, "the header", |s, cx| {
        s.find(cx, "shell-header").is_some() || s.find(cx, "header-inbox").is_some()
    });
    assert!(shell.find(cx, "header-usage-5h").is_none());
    assert!(shell.find(cx, "header-usage-7d").is_none());

    shell.main.update(cx, |m, cx| {
        m.set_header_usage(Some(usage(Some(42.), Some(95.))), cx)
    });
    shell.wait(cx, "both chips", |s, cx| {
        s.find(cx, "header-usage-5h").is_some() && s.find(cx, "header-usage-7d").is_some()
    });
    shell.main.update(cx, |m, cx| {
        m.set_header_usage(Some(usage(None, Some(5.))), cx)
    });
    shell.wait(cx, "only the 7-day chip", |s, cx| {
        s.find(cx, "header-usage-5h").is_none() && s.find(cx, "header-usage-7d").is_some()
    });
    shell.main.update(cx, |m, cx| m.set_header_usage(None, cx));
    shell.wait(cx, "no chips", |s, cx| {
        s.find(cx, "header-usage-7d").is_none()
    });
}

#[gpui::test]
fn the_version_sits_under_the_wordmark_once_serve_answers(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    seed(&db);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut buf = [0u8; 2048];
            let _ = stream.read(&mut buf);
            let body = r#"{"version":"9.8.7","commit":"abc"}"#;
            let _ = stream.write_all(
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .as_bytes(),
            );
        }
    });
    let shell = open(cx, &db, tmp.path(), "kb");
    assert!(shell.find(cx, "shell-version").is_none());
    shell
        .main
        .update(cx, |m, cx| m.load_version(Serve::new(&base), cx));
    shell.wait(cx, "the version", |s, cx| {
        s.find(cx, "shell-version").is_some()
    });
}
