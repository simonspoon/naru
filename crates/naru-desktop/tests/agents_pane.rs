//! The Agents dock pane (tasks 2977, 2982) draws the Claude Code sessions as the
//! web's Agents panel does (`agents::list_panel`, bucketed into live cards),
//! read here through a stub `claude agents --json`.

mod common;

use gpui::{AppContext as _, TestAppContext};
use naru::core::Store;
use naru_desktop::Main;
use naru_desktop::data::Data;
use naru_desktop::layout::Layout;
use std::time::{Duration, Instant};

const LISTING: &str = r#"[
 {"id":"job0001","cwd":"/tmp","kind":"background","startedAt":1783000000000,
  "sessionId":"11111111-0000-0000-0000-000000000001","name":"naru: Desktop parity",
  "status":"busy","state":"working"},
 {"id":"job0002","cwd":"/tmp","kind":"background","startedAt":1783000000000,
  "sessionId":"22222222-0000-0000-0000-000000000002","name":"finished one",
  "status":"idle","state":"done"}
]"#;

#[gpui::test]
fn the_agents_pane_lists_the_running_sessions_of_claude_agents(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let bin = dir.path().join("claude");
    std::fs::write(&bin, format!("#!/bin/sh\ncat <<'EOF'\n{LISTING}\nEOF\n")).unwrap();
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    // SAFETY: the only test of this binary; set before the app opens.
    unsafe {
        std::env::set_var("NARU_CLAUDE_BIN", &bin);
        let none = std::env::temp_dir().join("naru-desktop-test-no-transcripts");
        std::env::set_var("NARU_CC_PROJECTS_DIR", &none);
        std::env::set_var("NARU_CC_LEDGER", none.join("headless.jsonl"));
        std::env::set_var("NARU_CC_TOKEN", "test");
        std::env::set_var("NARU_CC_USAGE_URL", "http://127.0.0.1:9/");
    }
    let (db, path) = (dir.path().join("naru.db"), dir.path().join("layout.json"));
    Store::open(&db).unwrap();
    // The default dock: Agents is open, so the feed loads at launch.
    Layout {
        window: Some(naru_desktop::layout::Rect {
            x: 0.,
            y: 0.,
            w: 1600.,
            h: 1000.,
        }),
        ..Layout::default()
    }
    .save(&path)
    .unwrap();
    cx.executor().allow_parking();
    let (window, _main): (_, gpui::Entity<Main>) = cx.update(|cx| {
        gpui_component::init(cx);
        naru_desktop::open_main(cx, Data::open(db.clone()), path.clone()).unwrap()
    });
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        cx.run_until_parked();
        cx.update_window(window.into(), |_, w, cx| {
            w.refresh();
            w.draw(cx).clear(cx);
        })
        .unwrap();
        if visual
            .debug_bounds("agents-card-11111111-0000-0000-0000-000000000001")
            .is_some()
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the working session never showed"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    // The web's panel lists the DONE bucket too: its own section, its own card.
    for id in [
        "agents-section-active",
        "agents-section-done",
        "agents-card-22222222-0000-0000-0000-000000000002",
    ] {
        assert!(visual.debug_bounds(id).is_some(), "{id} is drawn");
    }
    assert!(
        visual.debug_bounds("agents-live-card").is_none(),
        "no live conversation, no pinned card"
    );
}
