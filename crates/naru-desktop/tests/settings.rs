//! Headless (GPUI TestPlatform) checks of the project's Settings tab (task
//! 2909): the tab row reaching it, the folder browser (start at the project's
//! folder, up, into, new folder, use) and Clear, the shared notebook toggle,
//! the parent picker (no self or descendant offered, top level, a move), and
//! archiving, each landing in the db through `Store`; another connection's
//! edit showing. Elements are found by the ids the live check reads from the
//! accessibility tree.

use gpui::{
    AppContext as _, Bounds, Entity, Modifiers, Pixels, TestAppContext, VisualTestContext,
    WindowHandle,
};
use gpui_component::Root;
use naru::core::{ProjectPatch, Store};
use naru_desktop::Main;
use naru_desktop::data::Data;
use naru_desktop::layout::Layout;
use std::path::Path;
use std::time::{Duration, Instant};

struct Shell {
    window: WindowHandle<Root>,
    main: Entity<Main>,
}

/// Projects 1 `Alpha` (folder `<dir>/work/a`), 2 `Beta` under 1, 3 `Gamma`
/// top level.
fn seed(db: &Path, dir: &Path) -> Store {
    let a = dir.join("work").join("a");
    std::fs::create_dir_all(&a).unwrap();
    std::fs::create_dir_all(dir.join("work").join("b")).unwrap();
    let mut store = Store::open(db).unwrap();
    store
        .create_project("Alpha", None, None, Some(a.to_str().unwrap()), None)
        .unwrap();
    store
        .create_project("Beta", None, None, None, Some(1))
        .unwrap();
    store
        .create_project("Gamma", None, None, None, None)
        .unwrap();
    store
}

fn open(cx: &mut TestAppContext, db: &Path, dir: &Path, screen: &str) -> Shell {
    cx.executor().allow_parking();
    let layout = dir.join("layout.json");
    // Tall enough for the Archive row under the shell header (task 2942);
    // the screen scrolls, but a test clicks without scrolling.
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
        self.wait(cx, id, |s, cx| s.find(cx, id).is_some());
        let at = self.find(cx, id).unwrap().center();
        self.visual(cx).simulate_click(at, Modifiers::none());
    }

    /// Waits for the open tab to have loaded project `id`.
    fn loaded(&self, cx: &mut TestAppContext, id: i64) {
        self.wait(cx, "the settings", |s, cx| {
            s.find(cx, "settings").is_some()
                && s.main
                    .read_with(cx, |m, _| m.settings().project().map(|p| p.id))
                    == Some(id)
        });
    }

    fn browsing(&self, cx: &mut TestAppContext) -> Option<String> {
        self.main
            .read_with(cx, |m, _| m.settings().browsing().map(String::from))
    }

    fn idle(&self, cx: &mut TestAppContext) {
        self.wait(cx, "the write", |s, cx| {
            !s.main.read_with(cx, |m, _| m.settings().busy())
        });
    }
}

fn canon(p: &Path) -> String {
    std::fs::canonicalize(p)
        .unwrap()
        .to_string_lossy()
        .into_owned()
}

#[gpui::test]
fn the_tab_row_opens_settings_and_the_folder_browser_saves_a_folder(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    let store = seed(&db, tmp.path());
    let shell = open(cx, &db, tmp.path(), "projects/1");
    shell.click(cx, "project-tab-settings");
    shell.loaded(cx, 1);
    assert_eq!(
        shell.main.read_with(cx, |m, _| m.layout().screen.clone()),
        "projects/1/settings"
    );
    assert!(shell.find(cx, "board").is_none());
    for id in [
        "settings-folder",
        "settings-folder-choose",
        "settings-folder-clear",
        "settings-shared",
        "settings-parent-top",
        "settings-archive",
    ] {
        assert!(shell.find(cx, id).is_some(), "{id}");
    }

    // The browser opens at the project's folder; up, into `b`, a new folder.
    let work = tmp.path().join("work");
    shell.click(cx, "settings-folder-choose");
    shell.wait(cx, "the listing", |s, cx| {
        s.browsing(cx) == Some(canon(&work.join("a")))
    });
    shell.click(cx, "settings-browser-up");
    shell.wait(cx, "the parent", |s, cx| {
        s.browsing(cx) == Some(canon(&work))
    });
    // `a` and `b`, by name.
    shell.click(cx, "settings-dir-1");
    shell.wait(cx, "b", |s, cx| {
        s.browsing(cx) == Some(canon(&work.join("b")))
    });
    shell.click(cx, "settings-browser-new");
    shell.click(cx, "settings-browser-name");
    cx.simulate_input(shell.window.into(), "c");
    shell.click(cx, "settings-browser-create");
    let c = work.join("b").join("c");
    shell.wait(cx, "into the new folder", |s, cx| {
        c.is_dir() && s.browsing(cx) == Some(canon(&c))
    });
    // A second create of the same name is the api's conflict.
    shell.click(cx, "settings-browser-up");
    shell.wait(cx, "b again", |s, cx| {
        s.browsing(cx) == Some(canon(&work.join("b")))
    });
    shell.click(cx, "settings-browser-new");
    shell.click(cx, "settings-browser-name");
    cx.simulate_input(shell.window.into(), "c");
    shell.click(cx, "settings-browser-create");
    shell.wait(cx, "the conflict", |s, cx| {
        s.find(cx, "settings-browser-error").is_some()
    });
    shell.click(cx, "settings-dir-0");
    shell.wait(cx, "c", |s, cx| s.browsing(cx) == Some(canon(&c)));
    shell.click(cx, "settings-browser-use");
    shell.wait(cx, "the folder in the db", |_, _| {
        store.get_project(1).unwrap().local_path == Some(canon(&c))
    });
    shell.wait(cx, "the browser to close", |s, cx| {
        s.find(cx, "settings-browser").is_none()
    });
    // Remembered for the next browse.
    assert_eq!(
        shell.main.read_with(cx, |m, _| m
            .layout()
            .panels
            .get("settings-last-folder")
            .cloned()),
        Some(serde_json::json!(canon(&c)))
    );

    // Clear.
    shell.idle(cx);
    shell.click(cx, "settings-folder-clear");
    shell.wait(cx, "the folder cleared", |_, _| {
        store.get_project(1).unwrap().local_path.is_none()
    });
    shell.wait(cx, "Clear to go", |s, cx| {
        s.find(cx, "settings-folder-clear").is_none()
    });
    // With no folder of its own, the browser opens at the last one.
    shell.click(cx, "settings-folder-choose");
    shell.wait(cx, "the last folder", |s, cx| {
        s.browsing(cx) == Some(canon(&c))
    });
    shell.click(cx, "settings-browser-cancel");
    shell.wait(cx, "the browser to close", |s, cx| {
        s.find(cx, "settings-browser").is_none()
    });
    assert!(store.get_project(1).unwrap().local_path.is_none());
}

#[gpui::test]
fn shared_parent_and_archive_land_in_the_db(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    let mut store = seed(&db, tmp.path());
    let shell = open(cx, &db, tmp.path(), "projects/1/settings");
    shell.loaded(cx, 1);

    // The shared notebook.
    shell.click(cx, "settings-shared");
    shell.wait(cx, "shared on", |_, _| {
        store.get_project(1).unwrap().shared_notebook
    });
    shell.idle(cx);
    shell.click(cx, "settings-shared");
    shell.wait(cx, "shared off", |_, _| {
        !store.get_project(1).unwrap().shared_notebook
    });
    shell.idle(cx);

    // Alpha's picker offers neither itself nor Beta (under it).
    assert!(shell.find(cx, "settings-parent-1").is_none());
    assert!(shell.find(cx, "settings-parent-2").is_none());
    assert!(shell.find(cx, "settings-parent-3").is_some());
    shell.click(cx, "settings-parent-3");
    shell.wait(cx, "under Gamma", |_, _| {
        store.get_project(1).unwrap().parent_id == Some(3)
    });
    shell.idle(cx);
    shell.click(cx, "settings-parent-top");
    shell.wait(cx, "top level", |_, _| {
        store.get_project(1).unwrap().parent_id.is_none()
    });
    shell.idle(cx);

    // Another connection's edit shows.
    store
        .update_project(
            1,
            &ProjectPatch {
                shared_notebook: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
    shell.wait(cx, "the outside edit", |s, cx| {
        s.main.read_with(cx, |m, _| {
            m.settings().project().is_some_and(|p| p.shared_notebook)
        })
    });

    // Archiving hides it and lands on the dashboard.
    shell.click(cx, "settings-archive");
    shell.wait(cx, "archived", |_, _| {
        store.get_project(1).unwrap().archived
    });
    shell.wait(cx, "the dashboard", |s, cx| {
        s.main.read_with(cx, |m, _| m.screen()) == "dashboard"
    });
}
