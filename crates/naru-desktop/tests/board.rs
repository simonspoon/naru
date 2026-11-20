//! Headless (GPUI TestPlatform) checks of the project board and its task
//! panel (task 2894): the columns, opening the panel, writes landing in the
//! db through the chokepoint, another process's edit moving a card, a refused
//! close showing its error, and tags saving. Elements are found by the ids
//! the live check (`scripts/desktop-board-live.sh`) reads from the
//! accessibility tree.

use gpui::{
    AppContext as _, Bounds, Entity, Modifiers, Pixels, TestAppContext, VisualTestContext,
    WindowHandle,
};
use gpui_component::Root;
use naru::core::{Priority, Status, Store, TaskPatch};
use naru_desktop::Main;
use naru_desktop::data::Data;
use naru_desktop::layout::Layout;
use std::path::Path;
use std::time::{Duration, Instant};

struct Shell {
    window: WindowHandle<Root>,
    main: Entity<Main>,
}

/// A project (id 1) holding one task per `(description, status)`, ids 1, 2, …;
/// returns the store so a test can edit it as another process would.
fn seed(db: &Path, tasks: &[(&str, Status)]) -> Store {
    let mut store = Store::open(db).unwrap();
    let project = store
        .create_project("Alpha", None, None, None, None)
        .unwrap();
    for (description, status) in tasks {
        store
            .create_task(
                project.id,
                description,
                Priority::Medium,
                &[],
                None,
                None,
                None,
                Some(*status),
            )
            .unwrap();
    }
    store
}

/// Opens the window on project 1's screen.
fn open(cx: &mut TestAppContext, db: &Path, dir: &Path) -> Shell {
    open_at(cx, db, dir, "projects/1")
}

/// Opens the window on `screen`.
fn open_at(cx: &mut TestAppContext, db: &Path, dir: &Path, screen: &str) -> Shell {
    cx.executor().allow_parking();
    let layout = dir.join("layout.json");
    // Tall enough for the task panel's last field under the shell header
    // (task 2942); the panel scrolls, but a test clicks without scrolling.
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

    /// Lets answers land and draws the window, until `done` holds.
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
        // Selectors are `&'static str`; a test leaks a few bytes.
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

    /// Waits for the board to load and draw `cards` cards.
    fn ready(&self, cx: &mut TestAppContext, tasks: usize, card: i64) {
        self.wait(cx, "the board", |s, cx| {
            s.main.read_with(cx, |m, _| m.board().task_count()) == Some(tasks)
                && s.find(cx, &format!("task-card-{card}")).is_some()
        });
    }

    /// Whether card `id` is drawn inside column `status`.
    fn in_column(&self, cx: &mut TestAppContext, id: i64, status: &str) -> bool {
        match (
            self.find(cx, &format!("task-card-{id}")),
            self.find(cx, &format!("board-column-{status}")),
        ) {
            (Some(card), Some(column)) => column.contains(&card.center()),
            _ => false,
        }
    }

    fn selected(&self, cx: &mut TestAppContext) -> Option<i64> {
        self.main.read_with(cx, |m, _| m.board().selected())
    }

    fn error(&self, cx: &mut TestAppContext) -> Option<String> {
        self.main
            .read_with(cx, |m, _| m.board().error().map(String::from))
    }
}

#[gpui::test]
fn cards_land_in_their_columns_and_cancelled_is_not_shown(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    seed(
        &db,
        &[
            ("backlog task", Status::Backlog),
            ("todo task", Status::Todo),
            ("running task", Status::InProgress),
            ("done task", Status::Done),
            ("cancelled task", Status::Cancelled),
        ],
    );
    let shell = open(cx, &db, tmp.path());
    shell.ready(cx, 5, 1);
    shell.wait(cx, "every card", |s, cx| {
        s.find(cx, "task-card-4").is_some()
    });
    assert!(shell.find(cx, "board").is_some());
    for (id, status) in [(1, "backlog"), (2, "todo"), (3, "in_progress"), (4, "done")] {
        assert!(shell.in_column(cx, id, status), "task {id} in {status}");
    }
    assert!(shell.find(cx, "task-card-5").is_none());
    assert!(shell.find(cx, "task-panel").is_none());
}

#[gpui::test]
fn clicking_a_card_opens_the_panel_and_escape_or_close_shuts_it(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    seed(&db, &[("first", Status::Todo), ("second", Status::Todo)]);
    let shell = open(cx, &db, tmp.path());
    shell.ready(cx, 2, 2);
    shell.click(cx, "task-card-2");
    shell.wait(cx, "the panel", |s, cx| s.find(cx, "task-panel").is_some());
    assert_eq!(shell.selected(cx), Some(2));
    for id in [
        "task-panel-status",
        "task-status-done",
        "task-priority-high",
        "task-description",
        "task-description-save",
        "task-tags",
        "task-tags-save",
        "task-panel-close",
    ] {
        assert!(shell.find(cx, id).is_some(), "{id}");
    }

    cx.simulate_keystrokes(shell.window.into(), "escape");
    shell.wait(cx, "escape to close", |s, cx| {
        s.find(cx, "task-panel").is_none()
    });
    assert_eq!(shell.selected(cx), None);

    shell.click(cx, "task-card-1");
    shell.wait(cx, "the panel", |s, cx| s.find(cx, "task-panel").is_some());
    shell.click(cx, "task-panel-close");
    shell.wait(cx, "close to close", |s, cx| {
        s.find(cx, "task-panel").is_none()
    });
}

#[gpui::test]
fn the_status_and_priority_buttons_write_and_another_process_moves_a_card(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    seed(&db, &[("only", Status::Todo)]);
    let shell = open(cx, &db, tmp.path());
    shell.ready(cx, 1, 1);
    shell.click(cx, "task-card-1");
    shell.wait(cx, "the panel", |s, cx| s.find(cx, "task-panel").is_some());

    let other = Store::open(&db).unwrap();
    shell.click(cx, "task-status-done");
    shell.wait(cx, "the db to read done", |_, _| {
        other.get_task(1).unwrap().status == Status::Done
    });
    shell.wait(cx, "the card in done", |s, cx| s.in_column(cx, 1, "done"));
    assert_eq!(shell.error(cx), None);

    shell.click(cx, "task-priority-high");
    shell.wait(cx, "the db to read high", |_, _| {
        other.get_task(1).unwrap().priority == Priority::High
    });

    // The CLI (another connection) moves it; the board follows on its own.
    let mut other = Store::open(&db).unwrap();
    let patch = TaskPatch {
        status: Some(Status::InProgress),
        ..Default::default()
    };
    naru::core::receipt::update_task(&mut other, 1, &patch).unwrap();
    shell.wait(cx, "the card to move", |s, cx| {
        s.in_column(cx, 1, "in_progress")
    });
}

#[gpui::test]
fn closing_a_blocked_task_shows_the_conflict(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    let mut store = seed(&db, &[("waits", Status::Todo), ("blocker", Status::Todo)]);
    store.add_dependency(1, 2).unwrap();
    let shell = open(cx, &db, tmp.path());
    shell.ready(cx, 2, 1);
    shell.click(cx, "task-card-1");
    shell.wait(cx, "the panel", |s, cx| s.find(cx, "task-panel").is_some());
    shell.click(cx, "task-status-done");
    shell.wait(cx, "the error", |s, cx| {
        s.find(cx, "task-panel-error").is_some()
    });
    let error = shell.error(cx).unwrap();
    assert!(error.starts_with("conflict:"), "{error}");
    assert!(error.contains("blocked by open"), "{error}");
    assert_eq!(store.get_task(1).unwrap().status, Status::Todo);
}

#[gpui::test]
fn editing_the_tags_and_the_description_saves_them(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    let store = seed(&db, &[("first line", Status::Todo)]);
    let shell = open(cx, &db, tmp.path());
    shell.ready(cx, 1, 1);
    shell.click(cx, "task-card-1");
    shell.wait(cx, "the panel", |s, cx| s.find(cx, "task-panel").is_some());

    shell.click(cx, "task-tags");
    cx.simulate_input(shell.window.into(), "a, b ,, c");
    shell.click(cx, "task-tags-save");
    shell.wait(cx, "the tags", |_, _| {
        store.get_task(1).unwrap().tags == ["a", "b", "c"]
    });

    shell.click(cx, "task-description");
    cx.simulate_input(shell.window.into(), " more");
    shell.click(cx, "task-description-save");
    shell.wait(cx, "the description", |_, _| {
        store.get_task(1).unwrap().description.contains("more")
    });
}

#[gpui::test]
fn a_task_deleted_elsewhere_closes_its_panel(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    let mut store = seed(&db, &[("keep", Status::Todo), ("doomed", Status::Todo)]);
    let shell = open(cx, &db, tmp.path());
    shell.ready(cx, 2, 2);
    shell.click(cx, "task-card-2");
    shell.wait(cx, "the panel", |s, cx| s.find(cx, "task-panel").is_some());
    store.delete_task(2).unwrap();
    shell.wait(cx, "the panel to close", |s, cx| {
        s.find(cx, "task-panel").is_none() && s.find(cx, "task-card-2").is_none()
    });
    assert_eq!(shell.selected(cx), None);
}

fn screen(shell: &Shell, cx: &mut TestAppContext) -> String {
    shell.main.read_with(cx, |m, _| m.screen())
}

/// The tab row's Add task opens the form over the board (its route is
/// `projects/1/create-task`); a blank description creates nothing; Create
/// lands a backlog task with the chosen priority and tags through the
/// chokepoint and returns to the board, which shows it.
#[gpui::test]
fn add_task_opens_the_form_and_create_lands_a_backlog_task(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    let store = seed(&db, &[("existing", Status::Todo)]);
    let shell = open(cx, &db, tmp.path());
    shell.ready(cx, 1, 1);
    shell.click(cx, "task-card-1");
    shell.wait(cx, "the panel", |s, cx| s.find(cx, "task-panel").is_some());

    shell.click(cx, "project-add-task");
    shell.wait(cx, "the form", |s, cx| s.find(cx, "create-task").is_some());
    assert_eq!(screen(&shell, cx), "projects/1/create-task");
    // The form takes the task panel's place; the board stays underneath.
    assert!(shell.find(cx, "task-panel").is_none());
    assert!(shell.find(cx, "task-card-1").is_some());
    assert_eq!(
        shell.main.read_with(cx, |m, _| m.board().creating()),
        Some(1)
    );
    for id in [
        "create-task-description",
        "create-task-priority-low",
        "create-task-priority-medium",
        "create-task-priority-high",
        "create-task-tags",
        "create-task-submit",
        "create-task-submit-todo",
        "create-task-close",
    ] {
        assert!(shell.find(cx, id).is_some(), "{id}");
    }

    // Blank: nothing is created.
    shell.click(cx, "create-task-submit");
    shell.wait(cx, "a moment", |_, _| true);
    assert_eq!(store.list_tasks(Some(1)).unwrap().len(), 1);
    assert!(shell.find(cx, "create-task").is_some());

    shell.click(cx, "create-task-description");
    cx.simulate_input(shell.window.into(), "Made in the form\nwith a body");
    shell.click(cx, "create-task-priority-high");
    shell.click(cx, "create-task-tags");
    cx.simulate_input(shell.window.into(), "a, b ,, c");
    shell.click(cx, "create-task-submit");
    shell.wait(cx, "the task in the db", |_, _| {
        store.list_tasks(Some(1)).unwrap().len() == 2
    });
    let task = store.get_task(2).unwrap();
    assert_eq!(task.description, "Made in the form\nwith a body");
    assert_eq!(task.name, "Made in the form");
    assert_eq!(task.status, Status::Backlog);
    assert_eq!(task.priority, Priority::High);
    assert_eq!(task.tags, ["a", "b", "c"]);
    shell.wait(cx, "back on the board with the card", |s, cx| {
        s.find(cx, "create-task").is_none() && s.in_column(cx, 2, "backlog")
    });
    assert_eq!(screen(&shell, cx), "projects/1");
    assert_eq!(shell.main.read_with(cx, |m, _| m.board().creating()), None);
}

/// Opening straight on the route shows the form; "Create + send to queued"
/// is a todo task; Escape and Close leave without saving.
#[gpui::test]
fn the_route_opens_the_form_send_to_queued_is_todo_and_escape_closes(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    let store = seed(&db, &[("existing", Status::Todo)]);
    let shell = open_at(cx, &db, tmp.path(), "projects/1/create-task");
    shell.wait(cx, "the form", |s, cx| s.find(cx, "create-task").is_some());
    assert!(shell.find(cx, "project-tab-board").is_some());

    // The description has the focus on arrival.
    cx.simulate_input(shell.window.into(), "Queued straight away");
    shell.click(cx, "create-task-submit-todo");
    shell.wait(cx, "the task in the db", |_, _| {
        store.list_tasks(Some(1)).unwrap().len() == 2
    });
    let task = store.get_task(2).unwrap();
    assert_eq!(task.status, Status::Todo);
    assert_eq!(task.priority, Priority::Medium);
    assert!(task.tags.is_empty());
    shell.wait(cx, "the card in todo", |s, cx| {
        s.find(cx, "create-task").is_none() && s.in_column(cx, 2, "todo")
    });

    shell.click(cx, "project-add-task");
    shell.wait(cx, "the form", |s, cx| s.find(cx, "create-task").is_some());
    cx.simulate_input(shell.window.into(), "never saved");
    cx.simulate_keystrokes(shell.window.into(), "escape");
    shell.wait(cx, "escape to close", |s, cx| {
        s.find(cx, "create-task").is_none()
    });
    assert_eq!(screen(&shell, cx), "projects/1");

    shell.click(cx, "project-add-task");
    shell.wait(cx, "the form", |s, cx| s.find(cx, "create-task").is_some());
    shell.click(cx, "create-task-close");
    shell.wait(cx, "close to close", |s, cx| {
        s.find(cx, "create-task").is_none()
    });
    assert_eq!(store.list_tasks(Some(1)).unwrap().len(), 2);
}
