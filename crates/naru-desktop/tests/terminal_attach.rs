//! Checks of the Terminal's agent-session attach (task 2968): the header's
//! `terminal-attach` lists the background sessions `claude agents` reports,
//! a row opens a pane running `claude attach <id>`, the pane is transient (not
//! saved in the layout), and closing it ends only the attach client. A stub
//! `claude` (NARU_CLAUDE_BIN) stands in for the real one.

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
use naru_desktop::terminal::{Scope, TerminalView};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// Where the stub lives and the folder its one background row is in.
static STUB: OnceLock<(tempfile::TempDir, PathBuf)> = OnceLock::new();

fn env() -> &'static PathBuf {
    &STUB
        .get_or_init(|| {
            let dir = tempfile::tempdir().unwrap();
            // The row's folder is the first project's.
            let folder = dir.path().join("proj");
            std::fs::create_dir_all(&folder).unwrap();
            let bin = dir.path().join("claude-stub");
            std::fs::write(
                &bin,
                format!(
                    "#!/bin/sh\n\
                     if [ \"$1\" = agents ]; then\n\
                     printf '[{{\"pid\":1,\"id\":\"job123\",\"cwd\":\"%s\",\"kind\":\"background\",\"startedAt\":0,\"sessionId\":\"sess-1\",\"name\":\"fixit\"}}]' '{}'\n\
                     exit 0\n\
                     fi\n\
                     if [ \"$1\" = attach ]; then\n\
                     echo \"ATTACHED $2\"\n\
                     exec cat\n\
                     fi\n\
                     exit 1\n",
                    folder.display()
                ),
            )
            .unwrap();
            {
                use std::os::unix::fs::PermissionsExt as _;
                std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
            }
            // SAFETY: set once, before any test body of this binary reads it.
            unsafe {
                std::env::set_var("SHELL", "/bin/sh");
                std::env::set_var("NARU_CLAUDE_BIN", &bin);
            }
            (dir, folder)
        })
        .1
}

fn alive(pid: u32) -> bool {
    std::process::Command::new("kill")
        .args(["-0", &pid.to_string()])
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn has_line(text: &str, line: &str) -> bool {
    text.lines().any(|l| l.trim_end() == line)
}

struct Shell {
    window: WindowHandle<Root>,
    main: Entity<Main>,
    layout: PathBuf,
}

/// Two projects: 1 holds the stub's session, 2 does not.
fn open(cx: &mut TestAppContext, dir: &Path, screen: &str) -> Shell {
    let folder = env().clone();
    cx.executor().allow_parking();
    let db = dir.join("naru.db");
    let other = dir.join("other");
    std::fs::create_dir_all(&other).unwrap();
    {
        let mut store = Store::open(&db).unwrap();
        store
            .create_project("Alpha", None, None, Some(folder.to_str().unwrap()), None)
            .unwrap();
        store
            .create_project("Beta", None, None, Some(other.to_str().unwrap()), None)
            .unwrap();
    }
    let layout = dir.join("layout.json");
    Layout {
        screen: screen.into(),
        ..Layout::default()
    }
    .save(&layout)
    .unwrap();
    let (window, main) = cx.update(|cx| {
        gpui_component::init(cx);
        common::open_main(cx, Data::open(db), layout.clone()).expect("open the main window")
    });
    Shell {
        window,
        main,
        layout,
    }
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

    fn views(&self, cx: &mut TestAppContext, scope: Scope) -> Vec<Entity<TerminalView>> {
        self.main.read_with(cx, |m, _| m.terminal_views(scope))
    }

    fn titles(&self, cx: &mut TestAppContext, scope: Scope) -> Vec<String> {
        self.main
            .read_with(cx, |m, _| m.terminal_pane_titles(scope))
    }

    /// The panes' prompt: the first shell is reading.
    fn ready(&self, cx: &mut TestAppContext, scope: Scope) {
        self.wait(cx, "the shell's prompt", |s, cx| {
            s.views(cx, scope)
                .first()
                .is_some_and(|v| !v.read_with(cx, |v, _| v.text()).is_empty())
        });
    }
}

#[gpui::test]
fn choosing_an_agent_attaches_a_transient_pane_that_closes_alone(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let shell = open(cx, tmp.path(), "projects/1/terminal");
    let scope = Scope::Project(1);
    shell.ready(cx, scope);
    assert!(shell.find(cx, "terminal-attach-list").is_none());

    // The list is read off the UI thread and shows `<id> <name>`.
    shell.click(cx, "terminal-attach");
    shell.wait(cx, "the attachable row", |s, cx| {
        s.find(cx, "terminal-attach-job123").is_some()
    });
    assert!(shell.find(cx, "terminal-attach-list").is_some());
    assert!(shell.find(cx, "terminal-attach-empty").is_none());
    shell.click(cx, "terminal-attach-job123");

    shell.wait(cx, "the attach pane", |s, cx| s.views(cx, scope).len() == 2);
    assert_eq!(shell.titles(cx, scope), ["shell", "agent job123"]);
    assert!(shell.find(cx, "terminal-attach-list").is_none());
    let agent = shell.views(cx, scope)[1].clone();
    let mine = shell.views(cx, scope)[0].clone();
    shell.wait(cx, "ATTACHED in the grid", |_, cx| {
        has_line(&agent.read_with(cx, |v, _| v.text()), "ATTACHED job123")
    });

    // The new pane has the keyboard: typing reaches the attach client.
    shell.wait(cx, "the pane's focus", |s, cx| {
        cx.update_window(s.window.into(), |_, window, cx| {
            agent.read(cx).is_focused(window)
        })
        .unwrap()
    });
    shell.visual(cx).simulate_input("hello-attach");
    shell.visual(cx).simulate_keystrokes("enter");
    shell.wait(cx, "the echo", |_, cx| {
        agent
            .read_with(cx, |v, _| v.text())
            .lines()
            .filter(|l| l.trim_end() == "hello-attach")
            .count()
            >= 1
    });

    // Transient: the saved tree holds the shell's leaf only.
    let saved = Layout::load(&shell.layout);
    let tree = saved.panels["terminal-panes"]["project:1"].to_string();
    assert_eq!(tree.matches("\"id\"").count(), 2, "{tree}"); // root + one leaf

    // Ctrl-D ends `cat`: the closed banner has the web's words; reconnect
    // runs the attach again.
    shell.visual(cx).simulate_keystrokes("ctrl-d");
    shell.wait(cx, "the closed banner", |s, cx| {
        s.find(cx, "terminal-closed").is_some()
    });
    shell.click(cx, "terminal-reconnect");
    shell.wait(cx, "a fresh attach", |_, cx| {
        !agent.read_with(cx, |v, _| v.is_closed())
            && has_line(&agent.read_with(cx, |v, _| v.text()), "ATTACHED job123")
    });

    // Closing the pane ends the attach client, never the shell.
    let (agent_pid, shell_pid) = (
        agent.read_with(cx, |v, _| v.pid()).unwrap(),
        mine.read_with(cx, |v, _| v.pid()).unwrap(),
    );
    assert!(alive(agent_pid));
    shell.click(cx, "terminal-pane-close-1");
    shell.wait(cx, "the pane to go", |s, cx| s.views(cx, scope).len() == 1);
    let deadline = Instant::now() + Duration::from_secs(5);
    while alive(agent_pid) {
        assert!(Instant::now() < deadline, "the attach client lives");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(alive(shell_pid));
    assert_eq!(shell.titles(cx, scope), ["shell"]);
}

#[gpui::test]
fn a_project_with_no_background_agent_says_so(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let shell = open(cx, tmp.path(), "projects/2/terminal");
    shell.ready(cx, Scope::Project(2));
    shell.click(cx, "terminal-attach");
    shell.wait(cx, "the empty note", |s, cx| {
        s.find(cx, "terminal-attach-empty").is_some()
    });
    assert!(shell.find(cx, "terminal-attach-job123").is_none());
    // The button closes the list again.
    shell.click(cx, "terminal-attach");
    shell.wait(cx, "the list to close", |s, cx| {
        s.find(cx, "terminal-attach-list").is_none()
    });
}
