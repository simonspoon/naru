//! Headless (GPUI TestPlatform) checks of the knowledge base screen (task
//! 2895): the note list and its topic filter, and a note's page drawing its
//! headings as elements of their own. The only test in its binary because it
//! sets `NARU_KB_DIR` for the process.

mod common;

use gpui::{
    AppContext as _, Bounds, Entity, Modifiers, Pixels, TestAppContext, VisualTestContext,
    WindowHandle,
};
use gpui_component::Root;
use naru::core::Store;
use naru_desktop::Main;
use naru_desktop::data::Data;
use naru_desktop::layout::Layout;
use std::fs;
use std::time::{Duration, Instant};

struct Shell {
    window: WindowHandle<Root>,
    main: Entity<Main>,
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
}

fn write_note(
    root: &std::path::Path,
    topic: &str,
    slug: &str,
    title: &str,
    updated: &str,
    body: &str,
) {
    let dir = root.join("topics").join(topic);
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join(format!("{slug}.md")),
        format!("---\ntitle: {title}\ntags: a, b\nupdated: {updated}\n---\n{body}"),
    )
    .unwrap();
}

#[gpui::test]
fn the_list_filters_by_topic_and_a_note_draws_its_headings(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let kb = tmp.path().join("kb");
    write_note(
        &kb,
        "gpui",
        "headings",
        "Headings note",
        "2026-11-19T10:00:00Z",
        "intro\n\n# First heading\n\ntext\n\n```\n# not a heading\n```\n\n## Second heading\n\n- item\n",
    );
    write_note(
        &kb,
        "other",
        "plain",
        "Plain note",
        "2026-11-18T10:00:00Z",
        "just text\n",
    );
    // SAFETY: the only test in this binary; set before the app reads it.
    unsafe { std::env::set_var("NARU_KB_DIR", &kb) };
    let db = tmp.path().join("naru.db");
    Store::open(&db).unwrap();

    cx.executor().allow_parking();
    let layout = tmp.path().join("layout.json");
    Layout {
        screen: "kb".into(),
        ..Layout::default()
    }
    .save(&layout)
    .unwrap();
    let (window, main) = cx.update(|cx| {
        gpui_component::init(cx);
        common::open_main(cx, Data::open(db.clone()), layout).expect("open the main window")
    });
    let shell = Shell { window, main };

    let headings = "kb-note-topics/gpui/headings.md";
    let plain = "kb-note-topics/other/plain.md";
    shell.wait(cx, "the list", |s, cx| {
        s.main.read_with(cx, |m, _| m.kb().note_count()) == Some(2)
            && s.find(cx, headings).is_some()
    });
    assert!(shell.find(cx, plain).is_some());
    // Newest first.
    assert!(shell.find(cx, headings).unwrap().origin.y < shell.find(cx, plain).unwrap().origin.y);

    shell.click(cx, "kb-topic-other");
    shell.wait(cx, "the filter", |s, cx| s.find(cx, headings).is_none());
    assert!(shell.find(cx, plain).is_some());
    shell.click(cx, "kb-topic-all");
    shell.wait(cx, "all again", |s, cx| s.find(cx, headings).is_some());

    shell.click(cx, headings);
    shell.wait(cx, "the note", |s, cx| {
        s.main.read_with(cx, |m, _| m.kb().note_loaded()) && s.find(cx, "kb-heading-1").is_some()
    });
    assert_eq!(
        shell
            .main
            .read_with(cx, |m, _| m.kb().open_note().map(String::from)),
        Some("topics/gpui/headings.md".into())
    );
    assert!(shell.find(cx, "kb-note-title").is_some());
    let (first, second) = (
        shell.find(cx, "kb-heading-1").unwrap(),
        shell.find(cx, "kb-heading-2").unwrap(),
    );
    assert!(first.origin.y < second.origin.y);
    // The fenced `# not a heading` is not one.
    assert!(shell.find(cx, "kb-heading-3").is_none());

    shell.click(cx, "kb-back");
    shell.wait(cx, "the list again", |s, cx| s.find(cx, headings).is_some());
}
