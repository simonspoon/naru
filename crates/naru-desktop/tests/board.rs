//! Headless (GPUI TestPlatform) checks of the project board and its task
//! panel (task 2894): the columns, opening the panel, writes landing in the
//! db through the chokepoint, another process's edit moving a card, a refused
//! close showing its error, and tags saving. Elements are found by the ids
//! the live check (`scripts/desktop-board-live.sh`) reads from the
//! accessibility tree.

mod common;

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
    open_sized(cx, db, dir, screen, 800.)
}

/// Opens the window on `screen`, `h` tall: the panel's later sections sit
/// below the first 800px, and a test clicks without scrolling.
fn open_sized(cx: &mut TestAppContext, db: &Path, dir: &Path, screen: &str, h: f32) -> Shell {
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
            h,
        }),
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

/// Points attachment storage at a throwaway directory for this test binary
/// (`Store::create_attachment` writes bytes under `NARU_ATTACHMENTS_DIR`, else
/// beside the default db: never the real one).
fn attachments_sandbox() {
    static DIR: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();
    DIR.get_or_init(|| {
        let dir = tempfile::tempdir().unwrap();
        // SAFETY: set once, before any attachment is written, and read only
        // by `attachments_dir()`.
        unsafe { std::env::set_var("NARU_ATTACHMENTS_DIR", dir.path()) };
        dir
    });
}

fn staged_names(shell: &Shell, cx: &mut TestAppContext) -> usize {
    (0..10)
        .filter(|i| shell.find(cx, &format!("create-task-staged-{i}")).is_some())
        .count()
}

/// Files staged through the (simulated) open panel show as chips, a chip's
/// remove drops it, a pasted image stages as `pasted-<ms>.png` (text paste
/// does not), and Create uploads what is left to the new task.
#[gpui::test]
fn staged_files_and_a_pasted_image_upload_after_create(cx: &mut TestAppContext) {
    attachments_sandbox();
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    let store = seed(&db, &[("existing", Status::Todo)]);
    let shell = open_at(cx, &db, tmp.path(), "projects/1/create-task");
    shell.wait(cx, "the form", |s, cx| s.find(cx, "create-task").is_some());
    assert!(shell.find(cx, "create-task-attach").is_some());
    assert_eq!(staged_names(&shell, cx), 0);

    let (a, b) = (tmp.path().join("a.txt"), tmp.path().join("b.txt"));
    std::fs::write(&a, "alpha").unwrap();
    std::fs::write(&b, "bravo").unwrap();
    shell.click(cx, "create-task-attach");
    shell.wait(cx, "the open panel", |_, cx| cx.did_prompt_for_paths());
    let picks = vec![a.clone(), b.clone()];
    cx.simulate_path_prompt_response(move |_| Some(picks));
    shell.wait(cx, "two chips", |s, cx| staged_names(s, cx) == 2);
    shell.click(cx, "create-task-unstage-0");
    shell.wait(cx, "one chip", |s, cx| staged_names(s, cx) == 1);

    // A text paste stages nothing; an image paste does.
    cx.write_to_clipboard(gpui::ClipboardItem::new_string("just text".into()));
    cx.simulate_keystrokes(shell.window.into(), "cmd-v");
    cx.run_until_parked();
    assert_eq!(staged_names(&shell, cx), 1);
    let image = gpui::Image::from_bytes(gpui::ImageFormat::Png, vec![137, 80, 78, 71]);
    cx.write_to_clipboard(gpui::ClipboardItem::new_image(&image));
    cx.simulate_keystrokes(shell.window.into(), "cmd-v");
    shell.wait(cx, "the pasted chip", |s, cx| staged_names(s, cx) == 2);

    shell.click(cx, "create-task-description");
    cx.simulate_input(shell.window.into(), "With files");
    shell.click(cx, "create-task-submit");
    shell.wait(cx, "the form to close", |s, cx| {
        s.find(cx, "create-task").is_none()
    });
    let files = store.list_attachments(2).unwrap();
    let mut names: Vec<_> = files.iter().map(|f| f.filename.as_str()).collect();
    names.sort();
    assert_eq!(names.len(), 2, "{names:?}");
    assert_eq!(names[0], "b.txt");
    assert!(
        names[1].starts_with("pasted-") && names[1].ends_with(".png"),
        "{names:?}"
    );
    let pasted = files.iter().find(|f| f.filename != "b.txt").unwrap();
    assert_eq!(pasted.content_type.as_deref(), Some("image/png"));
    assert_eq!(
        store.attachment_bytes(pasted.id).unwrap().1,
        [137, 80, 78, 71]
    );
}

/// A failed upload keeps the task and the form with only the failed file
/// staged; the next submit retries it without creating a second task.
#[gpui::test]
fn a_failed_upload_keeps_the_form_and_retries_only_the_failed(cx: &mut TestAppContext) {
    attachments_sandbox();
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    let store = seed(&db, &[("existing", Status::Todo)]);
    let shell = open_at(cx, &db, tmp.path(), "projects/1/create-task");
    shell.wait(cx, "the form", |s, cx| s.find(cx, "create-task").is_some());

    let (good, gone) = (tmp.path().join("good.txt"), tmp.path().join("gone.txt"));
    std::fs::write(&good, "ok").unwrap();
    std::fs::write(&gone, "soon").unwrap();
    shell.click(cx, "create-task-attach");
    shell.wait(cx, "the open panel", |_, cx| cx.did_prompt_for_paths());
    let picks = vec![good.clone(), gone.clone()];
    cx.simulate_path_prompt_response(move |_| Some(picks));
    shell.wait(cx, "two chips", |s, cx| staged_names(s, cx) == 2);
    std::fs::remove_file(&gone).unwrap();

    shell.click(cx, "create-task-description");
    cx.simulate_input(shell.window.into(), "Half uploaded");
    shell.click(cx, "create-task-submit");
    shell.wait(cx, "the retry state", |s, cx| {
        s.find(cx, "create-task-error").is_some() && staged_names(s, cx) == 1
    });
    assert_eq!(screen(&shell, cx), "projects/1/create-task");
    assert_eq!(store.list_tasks(Some(1)).unwrap().len(), 2);
    let names: Vec<_> = store
        .list_attachments(2)
        .unwrap()
        .into_iter()
        .map(|f| f.filename)
        .collect();
    assert_eq!(names, ["good.txt"]);
    // Once created, the queued shortcut is gone and the fields are locked.
    assert!(shell.find(cx, "create-task-submit-todo").is_none());

    std::fs::write(&gone, "back").unwrap();
    shell.click(cx, "create-task-submit");
    shell.wait(cx, "the form to close", |s, cx| {
        s.find(cx, "create-task").is_none()
    });
    assert_eq!(store.list_tasks(Some(1)).unwrap().len(), 2);
    assert_eq!(store.list_attachments(2).unwrap().len(), 2);
}

#[gpui::test]
fn the_header_shows_version_and_description_and_the_toggles_filter(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    let folder = tmp.path().join("app");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(
        folder.join("Cargo.toml"),
        "[package]\nname = \"app\"\nversion = \"1.2.3\"\n",
    )
    .unwrap();
    let mut store = Store::open(&db).unwrap();
    let project = store
        .create_project(
            "Alpha",
            Some("what alpha is"),
            None,
            Some(folder.to_str().unwrap()),
            None,
        )
        .unwrap();
    let child = store
        .create_project("Beta", None, None, None, Some(project.id))
        .unwrap();
    let mut task = |project_id, description: &str, parent| {
        store
            .create_task(
                project_id,
                description,
                Priority::Medium,
                &[],
                parent,
                None,
                None,
                Some(Status::Todo),
            )
            .unwrap()
            .id
    };
    let parent = task(project.id, "a parent task", None);
    let sub = task(project.id, "its subtask", Some(parent));
    let other = task(child.id, "a child project's task", None);
    let shell = open(cx, &db, tmp.path());
    // The parent's board takes the child project's task too (task 1916).
    shell.ready(cx, 3, other);
    shell.wait(cx, "the version badge", |s, cx| {
        s.find(cx, "project-version").is_some()
    });
    assert!(shell.find(cx, "project-description").is_some());
    assert!(shell.find(cx, &format!("task-card-{sub}")).is_some());
    shell.click(cx, "board-toggle-board-hide-subtasks");
    shell.wait(cx, "the subtask hidden", |s, cx| {
        s.find(cx, &format!("task-card-{sub}")).is_none()
    });
    assert!(shell.find(cx, &format!("task-card-{other}")).is_some());
    shell.click(cx, "board-toggle-board-hide-child-projects");
    shell.wait(cx, "the child project's task hidden", |s, cx| {
        s.find(cx, &format!("task-card-{other}")).is_none()
    });
    assert!(shell.find(cx, &format!("task-card-{parent}")).is_some());
    // Both toggles are kept with the layout.
    let saved = Layout::load(&tmp.path().join("layout.json"));
    assert_eq!(
        saved.panels.get("board-hide-subtasks"),
        Some(&serde_json::Value::Bool(true))
    );
    assert_eq!(
        saved.panels.get("board-hide-child-projects"),
        Some(&serde_json::Value::Bool(true))
    );
}

#[gpui::test]
fn a_board_without_child_projects_has_no_child_toggle(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    seed(&db, &[("only task", Status::Todo)]);
    let shell = open(cx, &db, tmp.path());
    shell.ready(cx, 1, 1);
    assert!(shell.find(cx, "board-toggle-board-hide-subtasks").is_some());
    assert!(
        shell
            .find(cx, "board-toggle-board-hide-child-projects")
            .is_none()
    );
    assert!(shell.find(cx, "project-version").is_none());
}

/// Opens project 1's board in a tall window with task `id`'s panel open.
fn open_panel(cx: &mut TestAppContext, db: &Path, dir: &Path, tasks: usize, id: i64) -> Shell {
    let shell = open_sized(cx, db, dir, "projects/1", 2400.);
    shell.ready(cx, tasks, id);
    shell.click(cx, &format!("task-card-{id}"));
    shell.wait(cx, "the panel", |s, cx| s.find(cx, "task-panel").is_some());
    shell
}

/// Acceptance, Artifact and Result each open in place from their "click to
/// add" line, save through the chokepoint and close; an emptied one clears.
#[gpui::test]
fn acceptance_artifact_and_result_edit_in_place(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    let store = seed(&db, &[("only", Status::Todo)]);
    let shell = open_panel(cx, &db, tmp.path(), 1, 1);
    for (slug, text) in [
        ("acceptance", "it works"),
        ("artifact", "abc123"),
        ("result", "done it"),
    ] {
        shell.click(cx, &format!("task-{slug}"));
        shell.wait(cx, "the editor", |s, cx| {
            s.find(cx, &format!("task-{slug}-input")).is_some()
        });
        cx.simulate_input(shell.window.into(), text);
        if slug == "artifact" {
            // One line: Enter saves.
            cx.simulate_keystrokes(shell.window.into(), "enter");
        } else {
            shell.click(cx, &format!("task-{slug}-save"));
        }
        shell.wait(cx, "the editor to close", |s, cx| {
            s.find(cx, &format!("task-{slug}-input")).is_none()
        });
    }
    let task = store.get_task(1).unwrap();
    assert_eq!(task.acceptance.as_deref(), Some("it works"));
    assert_eq!(task.artifact.as_deref(), Some("abc123"));
    assert_eq!(task.result.as_deref(), Some("done it"));

    // Cancel leaves it; escape closes the editor, not the panel.
    shell.click(cx, "task-result");
    shell.wait(cx, "the editor", |s, cx| {
        s.find(cx, "task-result-input").is_some()
    });
    cx.simulate_input(shell.window.into(), " more");
    cx.simulate_keystrokes(shell.window.into(), "escape");
    shell.wait(cx, "escape to cancel", |s, cx| {
        s.find(cx, "task-result-input").is_none()
    });
    assert!(shell.find(cx, "task-panel").is_some());
    assert_eq!(
        store.get_task(1).unwrap().result.as_deref(),
        Some("done it")
    );
}

/// A note appends through the store and shows under Notes; the box empties.
#[gpui::test]
fn a_note_is_added_and_listed(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    let mut store = seed(&db, &[("only", Status::Todo)]);
    let earlier = store
        .add_task_note(1, "from the cli", Some("abcdef123456"))
        .unwrap();
    let shell = open_panel(cx, &db, tmp.path(), 1, 1);
    shell.wait(cx, "the cli's note", |s, cx| {
        s.find(cx, &format!("task-note-{}", earlier.id)).is_some()
    });
    shell.click(cx, "task-note-input");
    cx.simulate_input(shell.window.into(), "from the panel");
    shell.click(cx, "task-note-add");
    shell.wait(cx, "the note in the db", |_, _| {
        store.list_task_notes(1).unwrap().len() == 2
    });
    let note = store.list_task_notes(1).unwrap().pop().unwrap();
    assert_eq!(note.body, "from the panel");
    shell.wait(cx, "the note listed", |s, cx| {
        s.find(cx, &format!("task-note-{}", note.id)).is_some()
    });
}

/// A subtask is created as `todo` under the task and listed; clicking its row
/// opens it in the panel.
#[gpui::test]
fn a_subtask_is_added_listed_and_opens(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    let store = seed(&db, &[("parent", Status::Backlog)]);
    let shell = open_panel(cx, &db, tmp.path(), 1, 1);
    shell.click(cx, "task-subtask-input");
    cx.simulate_input(shell.window.into(), "the child");
    shell.click(cx, "task-subtask-add");
    shell.wait(cx, "the subtask row", |s, cx| {
        s.find(cx, "task-subtask-2").is_some()
    });
    let child = store.get_task(2).unwrap();
    assert_eq!(child.parent_id, Some(1));
    assert_eq!(child.status, Status::Todo);
    shell.click(cx, "task-subtask-2");
    shell.wait(cx, "the subtask open", |s, cx| s.selected(cx) == Some(2));
}

/// "delete task" arms in place with the cascade count; cancel disarms,
/// confirm deletes the subtree and closes the panel.
#[gpui::test]
fn delete_task_asks_in_place_then_deletes_the_subtree(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    let mut store = seed(&db, &[("parent", Status::Todo), ("keep", Status::Todo)]);
    store
        .create_task(1, "child", Priority::Low, &[], Some(1), None, None, None)
        .unwrap();
    let shell = open_panel(cx, &db, tmp.path(), 3, 1);
    shell.click(cx, "task-delete");
    shell.wait(cx, "the confirm", |s, cx| {
        s.find(cx, "task-delete-confirm").is_some()
    });
    let message = shell.visual(cx).debug_bounds("task-delete-message");
    assert!(message.is_some());
    shell.click(cx, "task-delete-cancel");
    shell.wait(cx, "disarmed", |s, cx| {
        s.find(cx, "task-delete-confirm").is_none()
    });
    assert!(store.get_task(1).is_ok());
    shell.click(cx, "task-delete");
    shell.wait(cx, "the confirm", |s, cx| {
        s.find(cx, "task-delete-confirm").is_some()
    });
    shell.click(cx, "task-delete-confirm");
    shell.wait(cx, "the panel to close", |s, cx| {
        s.find(cx, "task-panel").is_none() && s.find(cx, "task-card-1").is_none()
    });
    assert!(store.get_task(1).is_err());
    assert!(store.get_task(3).is_err());
    assert!(store.get_task(2).is_ok());
}

/// The project chooser moves a top-level task to another project and follows
/// it there; a subtask's chooser does not open; an in_progress task's move
/// is refused with the store's error.
#[gpui::test]
fn the_project_chooser_moves_a_task_and_follows_it(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    let mut store = seed(
        &db,
        &[("mover", Status::Todo), ("busy", Status::InProgress)],
    );
    let other = store
        .create_project("Beta", None, None, None, None)
        .unwrap();
    store
        .create_task(
            1,
            "its child",
            Priority::Low,
            &[],
            Some(1),
            None,
            None,
            None,
        )
        .unwrap();
    let shell = open_panel(cx, &db, tmp.path(), 3, 3);
    // A subtask moves with its parent: no list.
    shell.click(cx, "task-project");
    shell.wait(cx, "a draw", |_, _| true);
    assert!(
        !shell
            .main
            .read_with(cx, |m, _| m.board().choosing_project())
    );
    assert!(shell.find(cx, "task-project-list").is_none());

    shell.click(cx, "task-card-2");
    shell.wait(cx, "the busy task", |s, cx| s.selected(cx) == Some(2));
    shell.click(cx, "task-project");
    shell.wait(cx, "the list", |s, cx| {
        s.find(cx, "task-project-list").is_some()
    });
    shell.click(cx, &format!("task-project-{}", other.id));
    shell.wait(cx, "the refusal", |s, cx| s.error(cx).is_some());
    assert_eq!(store.get_task(2).unwrap().project_id, 1);

    shell.click(cx, "task-card-1");
    shell.wait(cx, "the mover", |s, cx| s.selected(cx) == Some(1));
    shell.click(cx, "task-project");
    shell.wait(cx, "the list", |s, cx| {
        s.find(cx, "task-project-list").is_some()
    });
    shell.click(cx, &format!("task-project-{}", other.id));
    shell.wait(cx, "the move", |s, cx| {
        screen(s, cx) == format!("projects/{}", other.id) && s.selected(cx) == Some(1)
    });
    assert_eq!(store.get_task(1).unwrap().project_id, other.id);
    assert_eq!(store.get_task(3).unwrap().project_id, other.id);
}

/// A column's caret folds it into a strip and the strip unfolds it; the fold
/// is kept per project with the layout.
#[gpui::test]
fn a_column_collapses_to_a_strip_and_back(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    seed(&db, &[("queued", Status::Todo), ("later", Status::Backlog)]);
    let shell = open(cx, &db, tmp.path());
    shell.ready(cx, 2, 1);
    shell.click(cx, "board-collapse-todo");
    shell.wait(cx, "the strip", |s, cx| {
        s.find(cx, "task-card-1").is_none() && s.find(cx, "board-collapse-todo").is_none()
    });
    assert!(shell.find(cx, "board-column-todo").is_some());
    assert!(shell.find(cx, "task-card-2").is_some());
    let saved = Layout::load(&tmp.path().join("layout.json"));
    assert_eq!(
        saved.panels.get("naru-board-collapsed-1"),
        Some(&serde_json::json!(["todo"]))
    );
    shell.click(cx, "board-column-todo");
    shell.wait(cx, "the column back", |s, cx| {
        s.find(cx, "task-card-1").is_some()
    });
    let saved = Layout::load(&tmp.path().join("layout.json"));
    assert_eq!(saved.panels.get("naru-board-collapsed-1"), None);
}

/// The header's description reads "click to add" when there is none, edits
/// in place and saves to the project; emptying it clears it.
#[gpui::test]
fn the_header_description_edits_in_place(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    let store = seed(&db, &[("only", Status::Todo)]);
    let shell = open(cx, &db, tmp.path());
    shell.ready(cx, 1, 1);
    shell.click(cx, "project-description");
    shell.wait(cx, "the box", |s, cx| {
        s.find(cx, "project-description-input").is_some()
    });
    cx.simulate_input(shell.window.into(), "what alpha is");
    shell.click(cx, "project-description-save");
    shell.wait(cx, "the box to close", |s, cx| {
        s.find(cx, "project-description-input").is_none()
    });
    assert_eq!(
        store.get_project(1).unwrap().description.as_deref(),
        Some("what alpha is")
    );
    // Escape cancels.
    shell.click(cx, "project-description");
    shell.wait(cx, "the box", |s, cx| {
        s.find(cx, "project-description-input").is_some()
    });
    cx.simulate_keystrokes(shell.window.into(), "escape");
    shell.wait(cx, "escape to cancel", |s, cx| {
        s.find(cx, "project-description-input").is_none()
    });
    // Emptied, it clears.
    shell.click(cx, "project-description");
    shell.wait(cx, "the box", |s, cx| {
        s.find(cx, "project-description-input").is_some()
    });
    cx.simulate_keystrokes(shell.window.into(), "cmd-a backspace");
    shell.click(cx, "project-description-save");
    shell.wait(cx, "the clear", |_, _| {
        store.get_project(1).unwrap().description.is_none()
    });
}
