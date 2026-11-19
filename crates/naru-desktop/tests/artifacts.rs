//! Headless (GPUI TestPlatform) checks of the project's Artifacts tab (task
//! 2908): the tab row, the list in name order, the markdown preview, create,
//! edit and delete through the form and the buttons landing in the db,
//! another process's artifact showing, and the web view (a recording
//! surface, as `tests/live.rs` uses for the whiteboard) loading the render
//! route only for an html artifact on the tab. Elements are found by the ids
//! the live check reads from the accessibility tree.

use gpui::{
    AppContext as _, Bounds, Entity, Modifiers, Pixels, TestAppContext, VisualTestContext,
    WindowHandle,
};
use gpui_component::Root;
use naru::core::{Priority, Store};
use naru_desktop::Main;
use naru_desktop::data::Data;
use naru_desktop::layout::Layout;
use naru_desktop::whiteboard::{Surface, SurfaceFactory};
use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

const BASE: &str = "http://127.0.0.1:7771";

struct Shell {
    window: WindowHandle<Root>,
    main: Entity<Main>,
}

/// Project 1 holding task 1 and two artifacts: id 1 `Page` (html, bound to
/// the task) and id 2 `Notes` (markdown), so name order is 2, 1.
fn seed(db: &Path) -> Store {
    let mut store = Store::open(db).unwrap();
    let project = store
        .create_project("Alpha", None, None, None, None)
        .unwrap();
    store
        .create_task(
            project.id,
            "write it up",
            Priority::Medium,
            &[],
            None,
            None,
            None,
            None,
        )
        .unwrap();
    store
        .create_artifact(1, Some(1), "Page", Some("text/html"), "<p>hi</p>")
        .unwrap();
    store
        .create_artifact(1, None, "Notes", Some("text/markdown"), "# Heading\n\nbody")
        .unwrap();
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

    /// Opens the tab and waits for the list of `count` artifacts.
    fn on_tab(&self, cx: &mut TestAppContext, count: usize) {
        self.wait(cx, "the tab row", |s, cx| {
            s.find(cx, "project-tab-artifacts").is_some()
        });
        self.click(cx, "project-tab-artifacts");
        self.wait(cx, "the list", |s, cx| {
            s.main.read_with(cx, |m, _| m.artifacts().count()) == Some(count)
                && s.find(cx, "artifacts").is_some()
        });
    }

    fn select(&self, cx: &mut TestAppContext, id: i64) {
        let item = format!("artifact-item-{id}");
        self.wait(cx, "the row", |s, cx| s.find(cx, &item).is_some());
        self.click(cx, &item);
        self.wait(cx, "the selection", |s, cx| {
            s.main.read_with(cx, |m, _| m.artifacts().selected()) == Some(id)
        });
    }

    fn type_into(&self, cx: &mut TestAppContext, id: &str, text: &str) {
        self.click(cx, id);
        cx.simulate_input(self.window.into(), text);
    }
}

#[gpui::test]
fn the_tab_lists_artifacts_by_name_and_previews_markdown_natively(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    seed(&db);
    let shell = open(cx, &db, tmp.path(), "projects/1");
    shell.wait(cx, "the board", |s, cx| s.find(cx, "board").is_some());
    assert!(shell.find(cx, "project-tab-board").is_some());
    assert!(shell.find(cx, "artifacts").is_none());

    shell.on_tab(cx, 2);
    assert_eq!(
        shell.main.read_with(cx, |m, _| m.layout().screen.clone()),
        "projects/1/artifacts"
    );
    // The board is not drawn on another tab; the title is still the project.
    assert!(shell.find(cx, "board").is_none());
    assert_eq!(shell.main.read_with(cx, |m, _| m.screen_title()), "Alpha");
    shell.wait(cx, "both rows", |s, cx| {
        s.find(cx, "artifact-item-1").is_some() && s.find(cx, "artifact-item-2").is_some()
    });
    let (notes, page) = (
        shell.find(cx, "artifact-item-2").unwrap(),
        shell.find(cx, "artifact-item-1").unwrap(),
    );
    assert!(notes.origin.y < page.origin.y, "Notes sorts before Page");
    assert!(shell.find(cx, "artifacts-new").is_some());
    assert!(shell.find(cx, "artifact-detail-name").is_none());

    shell.select(cx, 2);
    shell.wait(cx, "the preview", |s, cx| {
        s.find(cx, "artifact-markdown").is_some()
    });
    assert!(shell.find(cx, "artifact-detail-name").is_some());
    assert!(shell.find(cx, "artifact-edit").is_some());
    assert!(shell.find(cx, "artifact-delete").is_some());
    assert!(shell.find(cx, "artifact-web").is_none());

    // Back to the board tab.
    shell.click(cx, "project-tab-board");
    shell.wait(cx, "the board", |s, cx| s.find(cx, "board").is_some());
    assert!(shell.find(cx, "artifacts").is_none());
}

#[gpui::test]
fn creating_editing_and_deleting_land_in_the_db(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    let store = seed(&db);
    let shell = open(cx, &db, tmp.path(), "projects/1/artifacts");
    shell.wait(cx, "the list", |s, cx| {
        s.main.read_with(cx, |m, _| m.artifacts().count()) == Some(2)
    });

    // An empty form cannot save and says why, live.
    shell.click(cx, "artifacts-new");
    shell.wait(cx, "the form", |s, cx| {
        s.find(cx, "artifact-form").is_some()
    });
    for id in [
        "artifact-name",
        "artifact-type-html",
        "artifact-type-svg",
        "artifact-type-markdown",
        "artifact-task",
        "artifact-body",
        "artifact-save",
        "artifact-cancel",
        "artifact-draft-error",
    ] {
        assert!(shell.find(cx, id).is_some(), "{id}");
    }
    shell.click(cx, "artifact-save");
    shell.wait(cx, "a beat", |_, _| true);
    assert_eq!(store.list_artifacts(Some(1)).unwrap().len(), 2);

    shell.type_into(cx, "artifact-name", "  Gamma ");
    shell.type_into(cx, "artifact-body", "# Gamma");
    shell.click(cx, "artifact-type-markdown");
    shell.click(cx, "artifact-task-1");
    shell.wait(cx, "no draft error", |s, cx| {
        s.find(cx, "artifact-draft-error").is_none()
    });
    shell.click(cx, "artifact-save");
    shell.wait(cx, "the artifact in the db", |_, _| {
        store.list_artifacts(Some(1)).unwrap().len() == 3
    });
    let made = store
        .list_artifacts(Some(1))
        .unwrap()
        .into_iter()
        .find(|a| a.name == "Gamma")
        .expect("the name is trimmed");
    assert_eq!(made.content_type, "text/markdown");
    assert_eq!(made.task_id, Some(1));
    assert_eq!(made.body, "# Gamma");
    // The form closes and the saved artifact is selected.
    shell.wait(cx, "the form to close", |s, cx| {
        s.find(cx, "artifact-form").is_none()
            && s.main.read_with(cx, |m, _| m.artifacts().selected()) == Some(made.id)
    });
    shell.wait(cx, "its row", |s, cx| {
        s.find(cx, &format!("artifact-item-{}", made.id)).is_some()
    });

    // A duplicate name is the store's conflict, shown and kept in the form.
    shell.click(cx, "artifacts-new");
    shell.wait(cx, "the form", |s, cx| {
        s.find(cx, "artifact-form").is_some()
    });
    shell.type_into(cx, "artifact-name", "notes");
    shell.type_into(cx, "artifact-body", "x");
    shell.click(cx, "artifact-save");
    shell.wait(cx, "the error", |s, cx| {
        s.find(cx, "artifacts-error").is_some()
    });
    let error = shell
        .main
        .read_with(cx, |m, _| m.artifacts().error().map(String::from))
        .unwrap();
    assert!(error.starts_with("conflict:"), "{error}");
    assert!(shell.find(cx, "artifact-form").is_some());
    shell.click(cx, "artifact-cancel");
    shell.wait(cx, "cancel", |s, cx| s.find(cx, "artifact-form").is_none());
    assert_eq!(store.list_artifacts(Some(1)).unwrap().len(), 3);

    // Edit: the form is seeded from the artifact; replace the name.
    shell.select(cx, 2);
    shell.click(cx, "artifact-edit");
    shell.wait(cx, "the form", |s, cx| {
        s.find(cx, "artifact-form").is_some()
    });
    shell.click(cx, "artifact-name");
    cx.simulate_keystrokes(shell.window.into(), "cmd-a");
    cx.simulate_input(shell.window.into(), "Renamed");
    shell.click(cx, "artifact-save");
    shell.wait(cx, "the new name", |_, _| {
        store.get_artifact(2).unwrap().name == "Renamed"
    });
    assert_eq!(store.get_artifact(2).unwrap().body, "# Heading\n\nbody");
    shell.wait(cx, "the form to close", |s, cx| {
        s.find(cx, "artifact-form").is_none()
    });

    // Delete: no confirmation.
    shell.select(cx, 2);
    shell.click(cx, "artifact-delete");
    shell.wait(cx, "the artifact gone", |_, _| {
        store.get_artifact(2).is_err()
    });
    shell.wait(cx, "the row gone", |s, cx| {
        s.find(cx, "artifact-item-2").is_none()
            && s.main
                .read_with(cx, |m, _| m.artifacts().selected())
                .is_none()
    });
}

#[gpui::test]
fn another_process_artifact_shows_and_a_deleted_selection_clears(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    let mut store = seed(&db);
    let shell = open(cx, &db, tmp.path(), "projects/1/artifacts");
    shell.wait(cx, "the list", |s, cx| {
        s.main.read_with(cx, |m, _| m.artifacts().count()) == Some(2)
    });
    store
        .create_artifact(1, None, "Late", Some("image/svg+xml"), "<svg/>")
        .unwrap();
    shell.wait(cx, "the new row", |s, cx| {
        s.main.read_with(cx, |m, _| m.artifacts().count()) == Some(3)
            && s.find(cx, "artifact-item-3").is_some()
    });
    shell.select(cx, 3);
    store.delete_artifact(3).unwrap();
    shell.wait(cx, "the selection to clear", |s, cx| {
        s.main
            .read_with(cx, |m, _| m.artifacts().selected())
            .is_none()
            && s.find(cx, "artifact-item-3").is_none()
    });
}

/// A web view that only records what it is told.
#[derive(Default)]
struct Rec {
    made: usize,
    loads: Vec<String>,
    visible: Vec<bool>,
}

struct Recorder(Rc<RefCell<Rec>>);

impl Surface for Recorder {
    fn load(&mut self, url: &str, _: &mut gpui::App) -> Result<(), String> {
        self.0.borrow_mut().loads.push(url.to_string());
        Ok(())
    }
    fn set_visible(&mut self, visible: bool, _: &mut gpui::App) {
        self.0.borrow_mut().visible.push(visible);
    }
    fn element(&self) -> Option<gpui::AnyElement> {
        None
    }
}

#[gpui::test]
fn an_html_artifact_loads_its_render_route_in_the_web_view_only_while_shown(
    cx: &mut TestAppContext,
) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    seed(&db);
    let shell = open(cx, &db, tmp.path(), "projects/1");
    let rec = Rc::new(RefCell::new(Rec::default()));
    let made = rec.clone();
    let factory: SurfaceFactory = Rc::new(move |_, _| {
        made.borrow_mut().made += 1;
        Ok(Box::new(Recorder(made.clone())) as Box<dyn Surface>)
    });
    shell
        .main
        .update(cx, |m, _| m.set_artifact_surface(BASE, factory));
    shell.on_tab(cx, 2);

    // A markdown artifact is native: no view is made.
    shell.select(cx, 2);
    shell.wait(cx, "the markdown", |s, cx| {
        s.find(cx, "artifact-markdown").is_some()
    });
    assert_eq!(rec.borrow().made, 0);

    shell.select(cx, 1);
    shell.wait(cx, "the web view", |s, cx| {
        s.find(cx, "artifact-web").is_some() && rec.borrow().loads.len() == 1
    });
    assert_eq!(
        rec.borrow().loads[0],
        format!("{BASE}/api/projects/1/artifacts/1/render")
    );
    assert_eq!(rec.borrow().visible.last(), Some(&true));
    assert!(shell.main.read_with(cx, |m, _| m.artifacts().web_visible()));
    assert!(shell.find(cx, "artifact-markdown").is_none());

    // The form covers it; so does leaving the tab.
    shell.click(cx, "artifact-edit");
    shell.wait(cx, "hidden by the form", |_, _| {
        rec.borrow().visible.last() == Some(&false)
    });
    shell.click(cx, "artifact-cancel");
    shell.wait(cx, "shown again", |_, _| {
        rec.borrow().visible.last() == Some(&true)
    });
    assert_eq!(rec.borrow().loads.len(), 1, "no reload for a cancel");
    shell.click(cx, "project-tab-board");
    shell.wait(cx, "hidden off the tab", |_, _| {
        rec.borrow().visible.last() == Some(&false)
    });
    assert_eq!(rec.borrow().made, 1, "one web view, reused");
    assert!(!shell.main.read_with(cx, |m, _| m.artifacts().web_visible()));
}
