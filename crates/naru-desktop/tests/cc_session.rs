//! Headless (GPUI TestPlatform) check of the session detail and timeline
//! (task 2897) over a synthetic transcript tree: the KPIs equal what
//! `cc::session_detail` (`naru cc session`) says, the timeline rows are the
//! graph's nodes (`naru cc graph`), a row opens its full text (`naru cc text`),
//! the Details select writes `cc_assignments`, and Back closes. The transcript
//! directory is a process-wide environment variable, set by the first test
//! only; the second reads no transcripts.

mod common;

use gpui::{
    AppContext as _, Bounds, Entity, Modifiers, Pixels, TestAppContext, VisualTestContext,
    WindowHandle,
};
use gpui_component::Root;
use naru::core::{Store, cc};
use naru_desktop::Main;
use naru_desktop::cc_session::{Mode, kpis, node_text_target, row_label};
use naru_desktop::data::Data;
use naru_desktop::layout::Layout;
use std::path::Path;
use std::time::{Duration, Instant};

struct Shell {
    window: WindowHandle<Root>,
    main: Entity<Main>,
}

const USAGE: &str = r#""usage":{"input_tokens":1,"output_tokens":2,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}"#;

/// One session `s1`: a human turn, an assistant turn with prose and a Bash
/// call, a `Task` call, and the subagent `a1` it spawned (with its sidecar).
fn transcripts(root: &Path) {
    let proj = root.join("-demo");
    std::fs::create_dir_all(proj.join("s1").join("subagents")).unwrap();
    let lines = [
        r#"{"type":"user","uuid":"u0","sessionId":"s1","timestamp":"2026-06-15T01:00:00.000Z","cwd":"/w","origin":{"type":"human"},"message":{"role":"user","content":[{"type":"text","text":"please look at the repo"}]}}"#.to_string(),
        format!(
            r#"{{"type":"assistant","uuid":"u1","sessionId":"s1","timestamp":"2026-06-15T01:01:00.000Z","cwd":"/w","message":{{"model":"claude-opus-4-8","content":[{{"type":"text","text":"here is the answer"}},{{"type":"tool_use","id":"tu1","name":"Bash","input":{{"command":"echo hello","description":"list"}}}}],{USAGE}}}}}"#
        ),
        format!(
            r#"{{"type":"assistant","uuid":"u2","sessionId":"s1","timestamp":"2026-06-15T01:02:00.000Z","cwd":"/w","message":{{"model":"claude-opus-4-8","content":[{{"type":"tool_use","id":"tu2","name":"Task","input":{{"description":"look around","prompt":"go and look"}}}}],{USAGE}}}}}"#
        ),
    ];
    std::fs::write(proj.join("s1.jsonl"), lines.join("\n") + "\n").unwrap();
    let sub = format!(
        r#"{{"type":"assistant","uuid":"u5","sessionId":"s1","agentId":"a1","isSidechain":true,"timestamp":"2026-06-15T01:04:00.000Z","cwd":"/w","attributionAgent":"Explore","message":{{"model":"claude-opus-4-8","content":[{{"type":"text","text":"subagent says hi"}}],{USAGE}}}}}"#
    );
    let dir = proj.join("s1").join("subagents");
    std::fs::write(dir.join("agent-a1.jsonl"), sub + "\n").unwrap();
    std::fs::write(
        dir.join("agent-a1.meta.json"),
        r#"{"toolUseId":"tu2","description":"look around","spawnDepth":1}"#,
    )
    .unwrap();
}

fn open(cx: &mut TestAppContext, db: &Path, dir: &Path) -> Shell {
    cx.executor().allow_parking();
    let layout = dir.join("layout.json");
    Layout {
        screen: "dashboard".into(),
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
        let deadline = Instant::now() + Duration::from_secs(15);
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

#[gpui::test]
fn a_session_opens_to_its_detail_timeline_text_and_assignment(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("projects");
    transcripts(&root);
    // SAFETY: the other test never touches transcripts, and this runs before
    // the app (and so any sync) starts here.
    unsafe {
        std::env::set_var("NARU_CC_PROJECTS_DIR", &root);
        std::env::set_var("NARU_CC_LEDGER", "/nonexistent/headless.jsonl");
        // The dashboard's usage card reads serve: not the real one.
        std::env::set_var("NARU_SERVE_URL", "http://127.0.0.1:9");
    }
    let db = tmp.path().join("naru.db");
    let mut store = Store::open(&db).unwrap();
    let project = store
        .create_project("Alpha", None, None, Some("/w"), None)
        .unwrap();
    cc::sync(&mut store, false).unwrap();
    let want = cc::session_detail(&store, "s1").unwrap().unwrap();
    assert_eq!(want.agent_runs, 1, "the fixture has one subagent run");

    let shell = open(cx, &db, tmp.path());
    shell.wait(cx, "the dashboard route", |s, cx| {
        s.main.read_with(cx, |m, _| m.screen()) == "dashboard"
    });
    let main = shell.main.clone();
    shell
        .window
        .update(cx, |_, window, cx| {
            main.update(cx, |m, cx| m.open_cc_session("s1".into(), window, cx))
        })
        .unwrap();

    // Detail: every KPI card is drawn, and its label is the raw value.
    shell.wait(cx, "the detail", |s, cx| {
        s.main
            .read_with(cx, |m, _| m.cc_session().detail().is_some())
            && s.find(cx, "cc-session-kpi-tokens").is_some()
    });
    assert!(shell.find(cx, "cc-session-title").is_some());
    let got = shell
        .main
        .read_with(cx, |m, _| m.cc_session().detail().cloned().unwrap());
    let cards = kpis(&got);
    let label = |name: &str| cards.iter().find(|k| k.name == name).unwrap().label.clone();
    assert_eq!(label("tokens"), want.total_tokens.to_string());
    assert_eq!(label("cost"), format!("{:.2}", want.est_cost_usd));
    assert_eq!(label("messages"), want.messages.to_string());
    assert_eq!(label("tool-calls"), want.tool_calls.to_string());
    assert_eq!(label("agent-runs"), "1");
    assert_eq!(label("duration"), format!("{:.1}", want.duration_minutes));
    for card in &cards {
        assert!(
            shell
                .find(cx, &format!("cc-session-kpi-{}", card.name))
                .is_some(),
            "no card {}",
            card.name
        );
    }
    assert!(
        shell.find(cx, "cc-session-gantt-1").is_some(),
        "the subagent row"
    );

    // Timeline: the rows are the graph's nodes but the session root.
    let graph = cc::session_graph(&store, "s1", 5000).unwrap().unwrap();
    shell.click(cx, "cc-session-view-timeline");
    shell.wait(cx, "the timeline rows", |s, cx| {
        s.main.read_with(cx, |m, _| m.cc_session().mode()) == Mode::Timeline
            && s.find(cx, "cc-timeline-row-0").is_some()
    });
    let rows = shell
        .main
        .read_with(cx, |m, _| m.cc_session().rows().to_vec());
    assert_eq!(rows.len(), graph.nodes.len() - 1);
    let mut got_ids: Vec<_> = rows.iter().map(|r| r.node.id.clone()).collect();
    let mut want_ids: Vec<_> = graph
        .nodes
        .iter()
        .filter(|n| n.id != "session")
        .map(|n| n.id.clone())
        .collect();
    got_ids.sort();
    want_ids.sort();
    assert_eq!(got_ids, want_ids);
    assert!(
        rows.iter()
            .any(|r| r.node.id == "agent:a1" && r.indent == 0),
        "the subagent header"
    );
    assert!(
        row_label(&rows[0]).contains("please look at the repo"),
        "{}",
        row_label(&rows[0])
    );
    for i in 0..rows.len() {
        assert!(shell.find(cx, &format!("cc-timeline-row-{i}")).is_some());
    }

    // A row with text opens it, verbatim from the transcript.
    let at = rows
        .iter()
        .position(|r| r.node.id == "tool:tu1" && node_text_target(&r.node))
        .expect("the Bash row");
    shell.click(cx, &format!("cc-timeline-row-{at}"));
    shell.wait(cx, "the node text", |s, cx| {
        s.find(cx, "cc-node-text").is_some()
            && s.main
                .read_with(cx, |m, _| m.cc_session().node_text().is_some())
    });
    let want_text = cc::node_text(&store, "s1", "tool:tu1").unwrap();
    let text = shell
        .main
        .read_with(cx, |m, _| m.cc_session().node_text().unwrap().text.clone());
    assert_eq!(text, want_text.text);
    assert!(text.contains("echo hello"));
    shell.click(cx, "cc-node-text-close");
    shell.wait(cx, "the text closed", |s, cx| {
        s.find(cx, "cc-node-text").is_none() && s.find(cx, "cc-timeline-row-0").is_some()
    });

    // Assign the session to a project, then back to auto.
    shell.click(cx, "cc-session-view-detail");
    shell.wait(cx, "the detail again", |s, cx| {
        s.find(cx, "cc-session-assign").is_some()
    });
    shell.click(cx, "cc-session-assign");
    let pick = format!("cc-session-assign-{}", project.id);
    shell.wait(cx, "the choices", |s, cx| s.find(cx, &pick).is_some());
    shell.click(cx, &pick);
    shell.wait(cx, "the assignment", |s, cx| {
        let assigned = store.cc_assignments(None).unwrap();
        assigned.len() == 1
            && assigned[0].session_id == "s1"
            && assigned[0].agent_id.is_empty()
            && assigned[0].project_id == project.id
            && s.main.read_with(cx, |m, _| {
                m.cc_session().detail().map(|d| d.assigned_project_id) == Some(Some(project.id))
            })
    });
    shell.click(cx, "cc-session-assign");
    shell.wait(cx, "the unassign choice", |s, cx| {
        s.find(cx, "cc-session-unassign").is_some()
    });
    shell.click(cx, "cc-session-unassign");
    shell.wait(cx, "no assignment", |s, cx| {
        store.cc_assignments(None).unwrap().is_empty()
            && s.main.read_with(cx, |m, _| {
                m.cc_session().detail().map(|d| d.assigned_project_id) == Some(None)
            })
    });
    assert!(
        shell
            .main
            .read_with(cx, |m, _| m.cc_session().error().is_none())
    );

    // Refresh reloads without error; Back closes the session.
    shell.click(cx, "cc-session-refresh");
    shell.wait(cx, "the refresh", |s, cx| {
        s.find(cx, "cc-session-kpi-tokens").is_some()
    });
    shell.click(cx, "cc-session-back");
    shell.wait(cx, "back to the dashboard", |s, cx| {
        s.find(cx, "cc-session").is_none()
            && s.main
                .read_with(cx, |m, _| m.cc_session().open_session().is_none())
    });
}

#[gpui::test]
fn an_unknown_session_shows_the_error_and_back_still_works(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    Store::open(&db).unwrap();
    let shell = open(cx, &db, tmp.path());
    shell.wait(cx, "the dashboard route", |s, cx| {
        s.main.read_with(cx, |m, _| m.screen()) == "dashboard"
    });
    let main = shell.main.clone();
    shell
        .window
        .update(cx, |_, window, cx| {
            main.update(cx, |m, cx| m.open_cc_session("nope".into(), window, cx))
        })
        .unwrap();
    shell.wait(cx, "the error", |s, cx| {
        s.find(cx, "cc-session-error").is_some()
    });
    let error = shell
        .main
        .read_with(cx, |m, _| m.cc_session().error().map(str::to_string));
    assert!(error.unwrap().contains("no ingested session nope"));
    shell.click(cx, "cc-session-back");
    shell.wait(cx, "closed", |s, cx| s.find(cx, "cc-session").is_none());
}
