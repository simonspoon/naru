//! Headless (GPUI TestPlatform) checks of the knowledge base screen (tasks
//! 2895, 2995): the stats row, the Ask box (over a stub `claude`), the bubble
//! map and topic chips with their drill-down, the recent list, the duplicates
//! merge, and a note's page drawing its headings as elements of their own. The
//! only test in its binary because it sets `NARU_KB_DIR` (and the stub
//! `claude`) for the process.

mod common;

use gpui::{
    AppContext as _, Bounds, Entity, Modifiers, Pixels, TestAppContext, VisualTestContext,
    WindowHandle, px,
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
fn the_front_page_asks_picks_topics_merges_and_a_note_draws_its_headings(cx: &mut TestAppContext) {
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
    let twin = "The cache invalidation rule: every writer bumps the generation counter before \
                it touches the shared map, and every reader compares the counter afterwards.\n";
    write_note(&kb, "twins", "a", "Twin A", "2026-11-17T10:00:00Z", twin);
    write_note(&kb, "twins", "b", "Twin B", "2026-11-16T10:00:00Z", twin);
    // The stub `claude` `naru kb ask` would drive: a result envelope citing
    // the headings note.
    let stub = tmp.path().join("claude");
    fs::write(
        &stub,
        "#!/bin/sh\nprintf '%s' '{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"result\":\"\",\"structured_output\":{\"answer\":\"Headings live in **two** levels.\",\"sources\":[\"topics/gpui/headings.md\"]}}'\n",
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(&stub, fs::Permissions::from_mode(0o755)).unwrap();
    // SAFETY: the only test in this binary; set before the app reads them.
    unsafe {
        std::env::set_var("NARU_KB_DIR", &kb);
        std::env::set_var("NARU_CLAUDE_BIN", &stub);
        std::env::set_var("NARU_CONFIG_FILE", tmp.path().join("no-config.json"));
    }
    let db = tmp.path().join("naru.db");
    Store::open(&db).unwrap();

    cx.executor().allow_parking();
    let layout = tmp.path().join("layout.json");
    Layout {
        screen: "kb".into(),
        // Tall enough for the whole front page: a test clicks without
        // scrolling.
        window: Some(naru_desktop::layout::Rect {
            x: 0.,
            y: 0.,
            w: 1000.,
            h: 2400.,
        }),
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
        s.main.read_with(cx, |m, _| {
            m.kb().note_count() == Some(4) && m.kb().dupes_loaded() && m.kb().usage_loaded()
        }) && s.find(cx, headings).is_some()
    });
    assert!(shell.find(cx, plain).is_some());
    // Newest first.
    assert!(shell.find(cx, headings).unwrap().origin.y < shell.find(cx, plain).unwrap().origin.y);

    // The third stat card: no lookups logged.
    assert_eq!(
        shell.main.read_with(cx, |m, _| m.kb().hit_card()),
        (
            "—".to_string(),
            "lookup hit rate: 0 of 0 lookups found notes, 0 used (28 days)".to_string()
        )
    );
    assert!(shell.find(cx, "kb-stat-hit").is_some());

    // The bubble map: one bubble and one chip per topic, no "All" chip.
    for topic in ["gpui", "other", "twins"] {
        assert!(shell.find(cx, &format!("kb-bubble-{topic}")).is_some());
        assert!(shell.find(cx, &format!("kb-topic-{topic}")).is_some());
    }
    assert!(shell.find(cx, "kb-topic-all").is_none());
    // Circles (square boxes) inside the map, the biggest topic the biggest.
    let map = shell.find(cx, "kb-map").unwrap();
    let twins = shell.find(cx, "kb-bubble-twins").unwrap();
    let other = shell.find(cx, "kb-bubble-other").unwrap();
    assert!((twins.size.width - twins.size.height).abs() < px(1.));
    assert!(twins.size.width > other.size.width);
    assert!(map.contains(&twins.center()) && map.contains(&other.center()));
    assert!(shell.find(cx, "kb-drill-close").is_none());

    // A chip picks a topic and shows its notes; the same chip unpicks.
    let drilled = "kb-drill-note-topics/other/plain.md";
    shell.click(cx, "kb-topic-other");
    shell.wait(cx, "the drill-down", |s, cx| {
        s.find(cx, drilled).is_some() && s.find(cx, "kb-drill-close").is_some()
    });
    // Recent notes keep their own rows.
    assert!(shell.find(cx, plain).is_some());
    shell.click(cx, "kb-topic-other");
    shell.wait(cx, "unpicked", |s, cx| s.find(cx, drilled).is_none());

    // A bubble picks too; Close drops the drill-down.
    shell.click(cx, "kb-bubble-twins");
    shell.wait(cx, "the bubble's drill-down", |s, cx| {
        s.find(cx, "kb-drill-note-topics/twins/a.md").is_some()
            && s.find(cx, "kb-drill-note-topics/twins/b.md").is_some()
    });
    shell.click(cx, "kb-drill-close");
    shell.wait(cx, "closed", |s, cx| s.find(cx, "kb-drill-close").is_none());

    // Ask: type a question, press Ask; the stub's answer and its source.
    assert!(shell.find(cx, "kb-ask-input").is_some());
    shell.click(cx, "kb-ask-input");
    cx.simulate_input(shell.window.into(), "where are headings");
    shell.click(cx, "kb-ask");
    shell.wait(cx, "the answer", |s, cx| {
        s.main.read_with(cx, |m, _| m.kb().answered()) && s.find(cx, "kb-answer").is_some()
    });
    assert!(shell.find(cx, "kb-ask-error").is_none());
    let source = "kb-source-topics/gpui/headings.md";
    assert!(shell.find(cx, source).is_some());
    // Raw JSON is closed until asked for.
    assert!(shell.find(cx, "kb-raw-json").is_none());
    shell.click(cx, "kb-raw");
    shell.wait(cx, "raw json", |s, cx| s.find(cx, "kb-raw-json").is_some());
    // The source chip opens the note's page.
    shell.click(cx, source);
    shell.wait(cx, "the source note", |s, cx| {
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

    // Duplicates: the twins cluster; arming shows the confirm, cancel backs
    // out, confirming merges (the dropped file goes, the list reloads).
    let (a, b) = ("topics/twins/a.md", "topics/twins/b.md");
    let first_path = [a, b]
        .into_iter()
        .find(|p| shell.find(cx, &format!("kb-dupe-{p}")).is_some())
        .expect("a cluster of the twins");
    assert!(
        shell
            .find(cx, &format!("kb-merge-confirm-{first_path}"))
            .is_none()
    );
    shell.click(cx, &format!("kb-merge-{first_path}"));
    shell.wait(cx, "armed", |s, cx| {
        s.find(cx, &format!("kb-merge-confirm-{first_path}"))
            .is_some()
    });
    shell.click(cx, &format!("kb-merge-cancel-{first_path}"));
    shell.wait(cx, "disarmed", |s, cx| {
        s.find(cx, &format!("kb-merge-confirm-{first_path}"))
            .is_none()
    });
    assert!(kb.join(a).exists() && kb.join(b).exists());
    shell.click(cx, &format!("kb-merge-{first_path}"));
    shell.wait(cx, "armed again", |s, cx| {
        s.find(cx, &format!("kb-merge-confirm-{first_path}"))
            .is_some()
    });
    shell.click(cx, &format!("kb-merge-confirm-{first_path}"));
    shell.wait(cx, "the merge", |s, cx| {
        s.main.read_with(cx, |m, _| m.kb().note_count()) == Some(3)
            && s.find(cx, &format!("kb-dupe-{first_path}")).is_none()
    });
    // The first note of the cluster was kept, the other dropped.
    let dropped = if first_path == a { b } else { a };
    assert!(kb.join(first_path).exists());
    assert!(!kb.join(dropped).exists());
    // A merge that left the topic with one note keeps its chip.
    assert!(shell.find(cx, "kb-topic-twins").is_some());
}
