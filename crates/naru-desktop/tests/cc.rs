//! Headless (GPUI TestPlatform) checks of the CC Dashboard (task 2897): a
//! synthetic transcript tree ingested through the same `cc::sync` the CLI
//! runs, the overview's KPI labels against `cc::collect`, the tabs, a sort,
//! and a session row opening its detail. Elements are found by the ids the
//! live check reads from the accessibility tree.

use gpui::{
    AppContext as _, Bounds, Entity, Modifiers, Pixels, TestAppContext, VisualTestContext,
    WindowHandle,
};
use gpui_component::Root;
use naru::core::Store;
use naru::core::cc as core_cc;
use naru_desktop::Main;
use naru_desktop::cc::{Tab, kpis};
use naru_desktop::data::Data;
use naru_desktop::layout::Layout;
use std::path::Path;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

struct Shell {
    window: WindowHandle<Root>,
    main: Entity<Main>,
}

/// A projects tree with two sessions, `sA` (small) and `sB` (large), and the
/// env that points the app at it. Once per process: the env is global.
fn transcripts() -> &'static Path {
    static ROOT: OnceLock<tempfile::TempDir> = OnceLock::new();
    ROOT.get_or_init(|| {
        let tmp = tempfile::tempdir().unwrap();
        let proj = tmp.path().join("projects").join("-alpha");
        std::fs::create_dir_all(&proj).unwrap();
        let line = |sid: &str, n: u32, minute: u32, input: i64, output: i64| {
            format!(
                r#"{{"type":"assistant","uuid":"{sid}-{n}","sessionId":"{sid}","timestamp":"2026-06-15T01:{minute:02}:00.000Z","cwd":"/w/alpha","message":{{"model":"claude-opus-4-8","content":[{{"type":"text","text":"hello"}}],"usage":{{"input_tokens":{input},"output_tokens":{output},"cache_read_input_tokens":0,"cache_creation_input_tokens":0}}}}}}"#
            )
        };
        let user = |sid: &str, minute: u32| {
            format!(
                r#"{{"type":"user","uuid":"{sid}-u","sessionId":"{sid}","timestamp":"2026-06-15T01:{minute:02}:00.000Z","cwd":"/w/alpha","origin":{{"type":"human"}},"message":{{"role":"user","content":[{{"type":"text","text":"please"}}]}}}}"#
            )
        };
        let a = [user("sA", 0), line("sA", 1, 1, 1, 2)].join("\n");
        let b = [
            user("sB", 10),
            line("sB", 1, 11, 1000, 500),
            line("sB", 2, 12, 2000, 700),
        ]
        .join("\n");
        std::fs::write(proj.join("sA.jsonl"), a + "\n").unwrap();
        std::fs::write(proj.join("sB.jsonl"), b + "\n").unwrap();
        // SAFETY: set once, before any thread of this process reads them.
        unsafe {
            std::env::set_var("NARU_CC_PROJECTS_DIR", tmp.path().join("projects"));
            // Not the real headless ledger either (it holds thousands of rows).
            std::env::set_var("NARU_CC_LEDGER", tmp.path().join("usage").join("headless.jsonl"));
            // The subscription card must not reach the network or the keychain.
            std::env::set_var("NARU_CC_TOKEN", "test");
            std::env::set_var("NARU_CC_USAGE_URL", "http://127.0.0.1:9/");
        }
        tmp
    })
    .path()
}

fn open(cx: &mut TestAppContext, db: &Path, dir: &Path) -> Shell {
    open_at(cx, db, dir, "dashboard")
}

fn open_at(cx: &mut TestAppContext, db: &Path, dir: &Path, screen: &str) -> Shell {
    transcripts();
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
        let deadline = Instant::now() + Duration::from_secs(20);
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

    fn window_loaded(&self, cx: &mut TestAppContext, window: &str) -> bool {
        self.main
            .read_with(cx, |m, _| m.dashboard().generated().map(|g| g.0 == window))
            == Some(true)
    }
}

/// The first dashboard load lands, then "All time" loads and the overview's
/// numbers are the ones `cc::collect` computes from the same transcripts.
#[gpui::test]
fn the_overview_carries_the_collected_numbers(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    let mut store = Store::open(&db).unwrap();
    let shell = open(cx, &db, tmp.path());
    shell.wait(cx, "the screen", |s, cx| {
        s.find(cx, "cc-window-all").is_some()
    });
    assert_eq!(
        shell
            .main
            .read_with(cx, |m, _| m.dashboard().window().to_string()),
        "30d"
    );
    shell.click(cx, "cc-window-all");
    shell.wait(cx, "the all-time load", |s, cx| {
        s.window_loaded(cx, "all") && s.find(cx, "cc-kpi-sessions").is_some()
    });

    core_cc::sync(&mut store, false).unwrap();
    let expected = core_cc::collect(&store, "all").unwrap();
    assert_eq!(expected.overview.sessions, 2, "the seeded sessions");
    let want: Vec<(String, String)> = kpis(&expected.overview)
        .into_iter()
        .map(|k| (k.id.to_string(), k.raw))
        .collect();
    let got = shell.main.read_with(cx, |m, _| {
        kpis(m.dashboard().overview().unwrap())
            .into_iter()
            .map(|k| (k.id.to_string(), k.raw))
            .collect::<Vec<_>>()
    });
    assert_eq!(got, want);
    assert_eq!(got[0], ("cc-kpi-sessions".to_string(), "2".to_string()));
    assert_eq!(got[1], ("cc-kpi-messages".to_string(), "3".to_string()));
    assert_eq!(got[2], ("cc-kpi-tokens".to_string(), "4203".to_string()));
    for (id, _) in &want {
        assert!(shell.find(cx, id).is_some(), "no card {id}");
    }
    assert!(shell.find(cx, "cc-generated").is_some());
    assert!(shell.find(cx, "cc-error").is_none());
    assert!(
        shell
            .main
            .read_with(cx, |m, _| m.dashboard().generated().unwrap().1)
            > 0
    );
}

#[gpui::test]
fn tabs_sort_and_a_session_row_opens_its_detail(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    let shell = open(cx, &db, tmp.path());
    shell.wait(cx, "the screen", |s, cx| {
        s.find(cx, "cc-window-all").is_some()
    });
    shell.click(cx, "cc-window-all");
    shell.wait(cx, "the all-time load", |s, cx| s.window_loaded(cx, "all"));

    shell.click(cx, "cc-tab-skills-agents");
    shell.wait(cx, "the scorecard", |s, cx| {
        s.main.read_with(cx, |m, _| m.dashboard().tab()) == Tab::SkillsAgents
            && s.find(cx, "cc-sort-scorecard-agent").is_none()
            && s.find(cx, "cc-kpi-sessions").is_none()
    });
    shell.click(cx, "cc-tab-projects");
    shell.wait(cx, "the projects table", |s, cx| {
        s.find(cx, "cc-sort-projects-tokens").is_some()
    });
    assert!(shell.find(cx, "cc-project-/w/alpha").is_some());

    shell.click(cx, "cc-tab-sessions");
    shell.wait(cx, "the sessions table", |s, cx| {
        s.find(cx, "cc-session-sA").is_some() && s.find(cx, "cc-session-sB").is_some()
    });
    let hint = shell.find(cx, "cc-sessions-count");
    assert!(hint.is_some());
    // Newest first by default: sB started later.
    let y = |s: &Shell, cx: &mut TestAppContext, id: &str| s.find(cx, id).unwrap().origin.y;
    assert!(y(&shell, cx, "cc-session-sB") < y(&shell, cx, "cc-session-sA"));

    // Tokens: sB has more. The first click sorts descending.
    shell.click(cx, "cc-sort-sessions-tokens");
    shell.wait(cx, "the sort", |s, cx| {
        s.main.read_with(cx, |m, _| m.dashboard().sort("sessions")) == Some(("tokens", true))
    });
    assert!(y(&shell, cx, "cc-session-sB") < y(&shell, cx, "cc-session-sA"));
    // The same header again flips to ascending.
    shell.click(cx, "cc-sort-sessions-tokens");
    shell.wait(cx, "the flip", |s, cx| {
        s.main.read_with(cx, |m, _| m.dashboard().sort("sessions")) == Some(("tokens", false))
    });
    assert!(y(&shell, cx, "cc-session-sA") < y(&shell, cx, "cc-session-sB"));

    shell.click(cx, "cc-session-sA");
    shell.wait(cx, "the session", |s, cx| {
        s.main
            .read_with(cx, |m, _| m.opened_cc_session().map(str::to_string))
            .as_deref()
            == Some("sA")
    });
    // The detail replaces the dashboard.
    shell.wait(cx, "the dashboard hidden", |s, cx| {
        s.find(cx, "cc-tab-sessions").is_none()
    });
}

fn raw_kpis(shell: &Shell, cx: &mut TestAppContext) -> Vec<(String, String)> {
    shell.main.read_with(cx, |m, _| {
        kpis(m.dashboard().overview().unwrap())
            .into_iter()
            .map(|k| (k.id.to_string(), k.raw))
            .collect()
    })
}

/// The project tab `projects/<id>/dashboard` (task 2913): the overview of the
/// sessions under the project's folder only, equal to what
/// `cc::collect_for_project` (`GET /api/projects/<id>/cc`) computes, with no
/// tabs and no account-wide live or subscription cards, its sessions inline;
/// another project's tab starts over with its own (here: none).
#[gpui::test]
fn a_project_dashboard_is_scoped_to_the_projects_folder(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    let mut store = Store::open(&db).unwrap();
    let alpha = store
        .create_project("Alpha", None, None, Some("/w/alpha"), None)
        .unwrap();
    let beta = store
        .create_project("Beta", None, None, Some("/w/beta"), None)
        .unwrap();
    let shell = open_at(
        cx,
        &db,
        tmp.path(),
        &format!("projects/{}/dashboard", alpha.id),
    );
    shell.wait(cx, "the screen", |s, cx| {
        s.find(cx, "cc-window-all").is_some()
    });
    assert_eq!(
        shell.main.read_with(cx, |m, _| m.dashboard().scope()),
        Some(alpha.id)
    );
    shell.click(cx, "cc-window-all");
    shell.wait(cx, "the all-time load", |s, cx| {
        s.window_loaded(cx, "all") && s.find(cx, "cc-kpi-sessions").is_some()
    });

    core_cc::sync(&mut store, false).unwrap();
    let expected = core_cc::collect_for_project(&store, "all", &["/w/alpha"]).unwrap();
    assert_eq!(expected.overview.sessions, 2);
    let want: Vec<(String, String)> = kpis(&expected.overview)
        .into_iter()
        .map(|k| (k.id.to_string(), k.raw))
        .collect();
    assert_eq!(raw_kpis(&shell, cx), want);
    // Sessions inline; no tabs, no live or subscription card.
    shell.wait(cx, "the sessions", |s, cx| {
        s.find(cx, "cc-session-sA").is_some() && s.find(cx, "cc-sessions-count").is_some()
    });
    for id in [
        "cc-tab-overview",
        "cc-tab-sessions",
        "cc-live-15",
        "cc-usage-error",
    ] {
        assert!(
            shell.find(cx, id).is_none(),
            "{id} on the project dashboard"
        );
    }
    assert!(shell.find(cx, "project-tab-dashboard").is_some());

    // A session opens over the project's dashboard and Back returns to it.
    // The rows sit under the charts: scroll the page to them first.
    let body = shell.find(cx, "cc").unwrap();
    shell.visual(cx).simulate_event(gpui::ScrollEvent {
        position: body.center(),
        delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(-2000.))),
        ..Default::default()
    });
    shell.wait(cx, "the row in view", |s, cx| {
        s.find(cx, "cc-session-sA")
            .is_some_and(|r| body.contains(&r.center()))
    });
    shell.click(cx, "cc-session-sA");
    shell.wait(cx, "the session", |s, cx| {
        s.main
            .read_with(cx, |m, _| m.opened_cc_session().map(str::to_string))
            .as_deref()
            == Some("sA")
            && s.find(cx, "cc-session-back").is_some()
    });
    shell.click(cx, "cc-session-back");
    shell.wait(cx, "back on the dashboard", |s, cx| {
        s.find(cx, "cc-kpi-sessions").is_some()
    });

    // Another project: its own (empty) numbers, the window back to 30d.
    shell.click(cx, &format!("nav-project-{}", beta.id));
    shell.wait(cx, "beta's board", |s, cx| {
        s.find(cx, "project-tab-dashboard").is_some() && s.find(cx, "cc").is_none()
    });
    shell.click(cx, "project-tab-dashboard");
    shell.wait(cx, "beta's dashboard", |s, cx| {
        s.main.read_with(cx, |m, _| m.dashboard().scope()) == Some(beta.id)
            && s.find(cx, "cc-window-all").is_some()
    });
    assert_eq!(
        shell
            .main
            .read_with(cx, |m, _| m.dashboard().window().to_string()),
        "30d"
    );
    shell.click(cx, "cc-window-all");
    shell.wait(cx, "beta's all-time load", |s, cx| {
        s.window_loaded(cx, "all") && s.find(cx, "cc-kpi-sessions").is_some()
    });
    assert_eq!(
        raw_kpis(&shell, cx)[0],
        ("cc-kpi-sessions".to_string(), "0".to_string())
    );
    assert!(shell.find(cx, "cc-session-sA").is_none());
}

/// The scorecard's `since` / `until (exclusive)` inputs (task 2969): a typed
/// complete date bounds the load as `naru cc scorecard --since/--until`; a
/// half-typed one waits; a bad one is core's validation error, shown as the
/// scorecard's error while the rest of the dashboard stays.
#[gpui::test]
fn the_scorecard_date_inputs_bound_the_load(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    let shell = open(cx, &db, tmp.path());
    shell.wait(cx, "the screen", |s, cx| {
        s.find(cx, "cc-window-all").is_some()
    });
    shell.click(cx, "cc-window-all");
    shell.wait(cx, "the all-time load", |s, cx| s.window_loaded(cx, "all"));
    shell.click(cx, "cc-tab-skills-agents");
    shell.wait(cx, "the date inputs", |s, cx| {
        s.find(cx, "cc-score-since").is_some() && s.find(cx, "cc-score-until").is_some()
    });
    let bounds = |s: &Shell, cx: &mut TestAppContext| {
        s.main.read_with(cx, |m, _| {
            let (a, b) = m.dashboard().score_bounds();
            (a.to_string(), b.to_string())
        })
    };
    assert_eq!(bounds(&shell, cx), (String::new(), String::new()));

    shell.click(cx, "cc-score-since");
    cx.simulate_input(shell.window.into(), "2026-0");
    cx.run_until_parked();
    assert_eq!(
        bounds(&shell, cx).0,
        "",
        "a half-typed date does not reload"
    );
    cx.simulate_input(shell.window.into(), "6-01");
    shell.wait(cx, "the since bound", |s, cx| {
        bounds(s, cx).0 == "2026-06-01"
    });
    shell.wait(cx, "the bounded load", |s, cx| {
        s.find(cx, "cc-scorecard-error").is_none() && s.window_loaded(cx, "all")
    });

    shell.click(cx, "cc-score-until");
    cx.simulate_input(shell.window.into(), "2026-13-45");
    shell.wait(cx, "the until bound", |s, cx| {
        bounds(s, cx).1 == "2026-13-45"
    });
    shell.wait(cx, "core's validation error", |s, cx| {
        s.find(cx, "cc-scorecard-error").is_some()
    });
    // The dashboard around it stays.
    assert!(
        shell
            .main
            .read_with(cx, |m, _| m.dashboard().overview().is_some())
    );
}
