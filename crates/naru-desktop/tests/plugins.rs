//! Headless (GPUI TestPlatform) checks of the plugin panes (task 3029): the
//! `⋯` menu listing a plugin's surfaces, choosing one docking it, the host
//! document a running plugin gets (the right iframe `src` and a fresh key), the
//! frame bridge (hello, rpc, a message with the wrong key, an rpc error's
//! code, navigate), the status shells (approval, a failed plugin), the web
//! view hidden while an overlay is open or the pane is not its group's shown
//! tab, and a relaunch rebuilding a saved pane. A loopback stub plays serve's
//! plugin routes; the web view is a recording surface the test feeds.

mod common;

use futures::channel::mpsc::{UnboundedSender, unbounded};
use gpui::{
    AppContext as _, Bounds, Entity, Modifiers, Pixels, TestAppContext, VisualTestContext,
    WindowHandle,
};
use gpui_component::Root;
use naru::core::Store;
use naru_desktop::Main;
use naru_desktop::data::Data;
use naru_desktop::layout::{Layout, Rect};
use naru_desktop::serve::Serve;
use naru_desktop::whiteboard::{Surface, SurfaceFactory};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, Mutex, Once};
use std::time::{Duration, Instant};

fn isolate() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        // SAFETY: runs once, before any test body reads the environment.
        unsafe {
            std::env::set_var("SHELL", "/bin/sh");
            std::env::set_var("NARU_CLAUDE_BIN", "/nonexistent/naru-desktop-test-claude");
            let none = std::env::temp_dir().join("naru-desktop-test-no-transcripts");
            std::env::set_var("NARU_CC_PROJECTS_DIR", &none);
            std::env::set_var("NARU_CC_LEDGER", none.join("headless.jsonl"));
            std::env::set_var("NARU_SERVE_URL", "http://127.0.0.1:9");
        }
    });
}

// ---- the stub serve --------------------------------------------------------

struct S {
    plugins: Vec<Value>,
    /// (method, path, body) of every request.
    requests: Vec<(String, String, String)>,
    /// What an rpc answers: a result, or (status, code, message).
    rpc_error: Option<(u16, String, String)>,
}

#[derive(Clone)]
struct Stub {
    base: String,
    s: Arc<Mutex<S>>,
}

fn plugin(id: &str, name: &str, status: &str) -> Value {
    json!({
        "id": id, "name": name, "version": "1.2.3", "status": status,
        "pid": if status == "running" { json!(77) } else { Value::Null },
        "retry_in_ms": null,
        "last_error": if status == "failed" { json!("exited 3 times") } else { Value::Null },
        "approved": status != "needs_approval", "bundled": false,
        "entry": ["/bin/p", "--x"],
        "ui": {"dir": "ui", "rpc_timeout_ms": 120000,
               "page": {"title": format!("{name} page"), "path": "index.html", "nav": true},
               "panel": null},
        "permissions": ["cc.read", "tasks.write"],
        "approved_permissions": [], "new_permissions": ["cc.read", "tasks.write"],
    })
}

impl Stub {
    fn start() -> Stub {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let echo = {
            let mut p = plugin("echo", "Echo", "running");
            p["ui"]["page"] = Value::Null;
            p["ui"]["panel"] = json!({"title": "Echo panel", "path": "panel.html"});
            p
        };
        let s = Arc::new(Mutex::new(S {
            plugins: vec![
                plugin("cc-dashboard", "CC Dashboard", "running"),
                echo,
                plugin("gate", "Gate", "needs_approval"),
                plugin("crashy", "Crashy", "failed"),
            ],
            requests: Vec::new(),
            rpc_error: None,
        }));
        let shared = s.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let shared = shared.clone();
                std::thread::spawn(move || serve_one(stream, shared));
            }
        });
        Stub { base, s }
    }

    fn with<R>(&self, f: impl FnOnce(&mut S) -> R) -> R {
        f(&mut self.s.lock().unwrap())
    }

    fn requests(&self, method: &str, path: &str) -> Vec<String> {
        self.with(|s| {
            s.requests
                .iter()
                .filter(|(m, p, _)| m == method && p == path)
                .map(|(_, _, b)| b.clone())
                .collect()
        })
    }
}

fn serve_one(mut stream: TcpStream, s: Arc<Mutex<S>>) {
    let mut request = Vec::new();
    let mut buf = [0u8; 4096];
    let (head, body) = loop {
        let n = stream.read(&mut buf).unwrap_or(0);
        request.extend_from_slice(&buf[..n]);
        let text = String::from_utf8_lossy(&request).to_string();
        if let Some((head, got)) = text.split_once("\r\n\r\n") {
            let want = head
                .lines()
                .find_map(|l| {
                    l.to_ascii_lowercase()
                        .strip_prefix("content-length:")
                        .map(|v| v.trim().parse::<usize>().unwrap())
                })
                .unwrap_or(0);
            if got.len() >= want || n == 0 {
                break (head.to_string(), got.to_string());
            }
        } else if n == 0 {
            return;
        }
    };
    let mut line = head.lines().next().unwrap().split(' ');
    let (method, target) = (line.next().unwrap(), line.next().unwrap());
    let path = target.split('?').next().unwrap();
    let (status, answer) = {
        let mut s = s.lock().unwrap();
        s.requests.push((method.into(), path.into(), body.clone()));
        let parts: Vec<&str> = path.split('/').collect();
        match (method, parts.as_slice()) {
            ("GET", ["", "api", "plugins"]) => ("200 OK", Value::Array(s.plugins.clone())),
            ("POST", ["", "api", "plugins", _, "rpc"]) => match s.rpc_error.clone() {
                Some((code, kind, message)) => (
                    if code == 403 {
                        "403 Forbidden"
                    } else {
                        "500 Internal Server Error"
                    },
                    json!({"error": {"code": kind, "message": message}}),
                ),
                None => {
                    let method = serde_json::from_str::<Value>(&body).unwrap()["method"].clone();
                    ("200 OK", json!({"result": {"echo": method}}))
                }
            },
            ("POST", ["", "api", "plugins", id, "approve"]) => {
                let record = s.plugins.iter_mut().find(|p| p["id"] == *id).unwrap();
                record["status"] = json!("running");
                record["pid"] = json!(90);
                ("200 OK", record.clone())
            }
            ("POST", ["", "api", "plugins", id, "restart"]) => {
                ("200 OK", json!({"restarting": id}))
            }
            ("GET", ["", "api", "plugins", id, "log"]) => {
                ("200 OK", json!({"id": id, "log": "boom"}))
            }
            _ => (
                "404 Not Found",
                json!({"error": {"code": "not_found", "message": "no such route"}}),
            ),
        }
    };
    let body = answer.to_string();
    let _ = stream.write_all(
        format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .as_bytes(),
    );
}

// ---- the recording web view ------------------------------------------------

#[derive(Default)]
struct Rec {
    html: Vec<String>,
    evals: Vec<String>,
    visible: Vec<bool>,
}

struct Recorder {
    rec: Rc<RefCell<Rec>>,
    messages: Option<futures::channel::mpsc::UnboundedReceiver<String>>,
}

impl Surface for Recorder {
    fn load(&mut self, _: &str, _: &mut gpui::App) -> Result<(), String> {
        Err("a plugin view loads a document".to_string())
    }
    fn load_html(&mut self, html: &str, _: &mut gpui::App) -> Result<(), String> {
        self.rec.borrow_mut().html.push(html.to_string());
        Ok(())
    }
    fn set_visible(&mut self, visible: bool, _: &mut gpui::App) {
        self.rec.borrow_mut().visible.push(visible);
    }
    fn element(&self) -> Option<gpui::AnyElement> {
        None
    }
    fn eval(&mut self, js: &str, _: &mut gpui::App) {
        self.rec.borrow_mut().evals.push(js.to_string());
    }
    fn messages(&mut self) -> Option<futures::channel::mpsc::UnboundedReceiver<String>> {
        self.messages.take()
    }
}

/// One web view the factory made: what it recorded, and where the test posts
/// the page's messages.
struct View {
    rec: Rc<RefCell<Rec>>,
    post: UnboundedSender<String>,
}

type Views = Rc<RefCell<Vec<View>>>;

fn recording_factory(views: &Views) -> SurfaceFactory {
    let views = views.clone();
    Rc::new(move |_, _| {
        let (post, messages) = unbounded();
        let rec = Rc::new(RefCell::new(Rec::default()));
        views.borrow_mut().push(View {
            rec: rec.clone(),
            post,
        });
        Ok(Box::new(Recorder {
            rec,
            messages: Some(messages),
        }) as Box<dyn Surface>)
    })
}

impl View {
    fn send(&self, message: Value) {
        self.post.unbounded_send(message.to_string()).unwrap();
    }

    /// The `k` of the host document's iframe `src`.
    fn key(&self) -> String {
        let html = self.rec.borrow().html.last().cloned().expect("a document");
        let after = html.split("#k=").nth(1).expect("a key in the src");
        after.split('"').next().unwrap().to_string()
    }

    /// Every `window.__naruPost(...)` the page was told to run, parsed.
    fn posts(&self) -> Vec<Value> {
        self.rec
            .borrow()
            .evals
            .iter()
            .map(|js| {
                let json = js
                    .strip_prefix("window.__naruPost(")
                    .and_then(|j| j.strip_suffix(')'))
                    .unwrap_or_else(|| panic!("not a post: {js}"));
                serde_json::from_str(json).unwrap()
            })
            .collect()
    }

    fn visible(&self) -> Option<bool> {
        self.rec.borrow().visible.last().copied()
    }
}

// ---- the shell -------------------------------------------------------------

struct Shell {
    window: WindowHandle<Root>,
    main: Entity<Main>,
}

fn seed(db: &Path) {
    let mut store = Store::open(db).unwrap();
    store
        .create_project("Alpha", None, None, None, None)
        .unwrap();
}

fn save_layout(path: &Path) {
    Layout {
        window: Some(Rect {
            x: 0.,
            y: 0.,
            w: 1600.,
            h: 1000.,
        }),
        ..Layout::default()
    }
    .save(path)
    .unwrap();
}

/// Opens the app as it launches and attaches the plugins to `stub`.
fn open(cx: &mut TestAppContext, db: &Path, layout: &Path, stub: &Stub, views: &Views) -> Shell {
    isolate();
    cx.executor().allow_parking();
    let (window, main) = cx.update(|cx| {
        gpui_component::init(cx);
        naru_desktop::open_main(cx, Data::open(db.to_path_buf()), layout.to_path_buf())
            .expect("open the main window")
    });
    let (base, factory) = (stub.base.clone(), recording_factory(views));
    main.update(cx, |m, cx| m.attach_plugins(Serve::new(&base), factory, cx));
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
        let at = self
            .find(cx, id)
            .unwrap_or_else(|| panic!("no element {id}"))
            .center();
        self.visual(cx).simulate_click(at, Modifiers::none());
    }

    fn ready(&self, cx: &mut TestAppContext) {
        self.wait(cx, "the nav and the plugin list", |s, cx| {
            s.find(cx, "nav-dashboard").is_some()
                && s.main.read_with(cx, |m, _| m.plugin_list().is_some())
        });
    }

    fn pane(
        &self,
        cx: &mut TestAppContext,
        key: &str,
    ) -> Option<naru_desktop::plugin_panes::PaneInfo> {
        self.main.read_with(cx, |m, _| m.plugin_pane(key))
    }

    /// Opens the `⋯` menu and chooses `item`.
    fn choose(&self, cx: &mut TestAppContext, item: &str) {
        self.click(cx, "panels-menu");
        let id = format!("panels-menu-{item}");
        self.wait(cx, "the menu item", |s, cx| s.find(cx, &id).is_some());
        self.click(cx, &id);
    }

    /// Waits for the first view the pane made to hold its host document.
    fn loaded(&self, cx: &mut TestAppContext, views: &Views, n: usize) {
        self.wait(cx, "the host document", |_, _| {
            views
                .borrow()
                .get(n)
                .is_some_and(|v| !v.rec.borrow().html.is_empty())
        });
    }
}

fn hello(id: i64, key: &str) -> Value {
    json!({"naru": 2, "k": key, "id": id, "method": "naru.hello", "params": {}})
}

#[gpui::test]
fn the_menu_lists_surfaces_and_choosing_one_docks_a_frame_that_says_hello_and_calls(
    cx: &mut TestAppContext,
) {
    let tmp = tempfile::tempdir().unwrap();
    let (db, path) = (tmp.path().join("naru.db"), tmp.path().join("layout.json"));
    seed(&db);
    save_layout(&path);
    let stub = Stub::start();
    let views: Views = Rc::default();
    let shell = open(cx, &db, &path, &stub, &views);
    shell.ready(cx);

    // The menu: the built-ins, then one row per plugin surface in name order.
    shell.click(cx, "panels-menu");
    shell.wait(cx, "the plugin rows", |s, cx| {
        s.find(cx, "panels-menu-plugin-page-cc-dashboard").is_some()
    });
    for id in [
        "panels-menu-main",
        "panels-menu-plugin-echo",
        "panels-menu-plugin-page-gate",
        "panels-menu-plugin-page-crashy",
    ] {
        assert!(shell.find(cx, id).is_some(), "{id}");
    }
    // Echo has a panel only, CC Dashboard a page only.
    assert!(shell.find(cx, "panels-menu-plugin-page-echo").is_none());
    assert!(shell.find(cx, "panels-menu-plugin-cc-dashboard").is_none());
    let order = |s: &Shell, cx: &mut TestAppContext, id: &str| s.find(cx, id).unwrap().origin.y;
    assert!(
        order(&shell, cx, "panels-menu-plugin-page-cc-dashboard")
            < order(&shell, cx, "panels-menu-plugin-echo"),
        "CC Dashboard sorts before Echo"
    );
    shell.click(cx, "panels-menu-plugin-page-cc-dashboard");

    // Docked: the panel body, and a web view with the document loaded.
    shell.wait(cx, "the panel", |s, cx| {
        s.find(cx, "dock-panel-plugin-page-cc-dashboard").is_some()
    });
    shell.loaded(cx, &views, 0);
    let key = "plugin-page:cc-dashboard";
    assert!(shell.pane(cx, key).unwrap().docked);
    let html = views.borrow()[0].rec.borrow().html[0].clone();
    assert!(
        html.contains(&format!(
            "src=\"{}/plugins/cc-dashboard/ui/index.html#k=",
            stub.base
        )),
        "{html}"
    );
    let frame_key = views.borrow()[0].key();
    assert_eq!(frame_key.len(), 32);
    shell.wait(cx, "the view shown", |_, _| {
        views.borrow()[0].visible() == Some(true)
    });

    // hello is answered with the surface, the route and the theme.
    let guard = views.borrow();
    let view = &guard[0];
    view.send(hello(1, &frame_key));
    shell.wait(cx, "the hello reply", |_, _| !view.posts().is_empty());
    let reply = view.posts()[0].clone();
    assert_eq!(reply["naru"], 2);
    assert_eq!(reply["id"], 1);
    assert_eq!(reply["result"]["surface"], "page");
    assert_eq!(reply["result"]["route"], "");
    assert!(
        reply["result"]["theme"]["--naru-bg"]
            .as_str()
            .unwrap()
            .starts_with("rgb(")
    );
    assert!(shell.pane(cx, key).unwrap().ready);

    // An rpc is forwarded to the pane's own plugin and surface, and counted.
    view.send(
        json!({"naru": 2, "k": frame_key, "id": 2, "method": "cc.dashboard", "params": {"a": 1}}),
    );
    shell.wait(cx, "the rpc reply", |_, _| view.posts().len() == 2);
    assert_eq!(
        view.posts()[1],
        json!({"naru": 2, "id": 2, "result": {"echo": "cc.dashboard"}})
    );
    let sent = stub.requests("POST", "/api/plugins/cc-dashboard/rpc");
    assert_eq!(sent.len(), 1);
    assert_eq!(
        serde_json::from_str::<Value>(&sent[0]).unwrap(),
        json!({"method": "cc.dashboard", "params": {"a": 1}, "surface": "page"})
    );
    assert_eq!(shell.pane(cx, key).unwrap().calls, 1);
    assert_eq!(
        naru_desktop::plugin_panes::frame_label("CC Dashboard", true, 1),
        "CC Dashboard: ready, 1 calls answered"
    );

    // A message with the wrong (or no) key is dropped without a word; the
    // next good one is the only one answered, and nothing reached serve.
    view.send(json!({"naru": 2, "k": "bogus", "id": 3, "method": "cc.dashboard"}));
    view.send(json!({"naru": 2, "id": 4, "method": "cc.dashboard"}));
    view.send(json!({"naru": 2, "k": frame_key, "id": 5, "method": "naru.setContext", "params": {"label": "L", "detail": "D"}}));
    shell.wait(cx, "the context reply", |_, _| view.posts().len() == 3);
    assert_eq!(view.posts()[2], json!({"naru": 2, "id": 5, "result": null}));
    assert_eq!(
        stub.requests("POST", "/api/plugins/cc-dashboard/rpc").len(),
        1
    );
    assert_eq!(
        shell.pane(cx, key).unwrap().context,
        Some((Some("L".to_string()), Some("D".to_string())))
    );

    // A usage error and an rpc error pass their codes through.
    view.send(json!({"naru": 2, "k": frame_key, "id": 6, "method": "naru.navigate", "params": {"hash": "x"}}));
    stub.with(|s| s.rpc_error = Some((403, "forbidden".into(), "not approved".into())));
    view.send(json!({"naru": 2, "k": frame_key, "id": 7, "method": "cc.dashboard"}));
    shell.wait(cx, "both errors", |_, _| view.posts().len() == 5);
    let posts = view.posts();
    assert_eq!(posts[3]["error"]["code"], "usage");
    assert_eq!(
        posts[4],
        json!({"naru": 2, "id": 7, "error": {"code": "forbidden", "message": "not approved"}})
    );
    assert_eq!(
        shell.pane(cx, key).unwrap().calls,
        1,
        "a refusal is not an answered call"
    );

    // navigate: the plugin's own route is recorded and pushed as an event
    // (setRoute alone is not); an app route opens that screen.
    view.send(json!({"naru": 2, "k": frame_key, "id": 8, "method": "naru.navigate", "params": {"hash": "#/p/cc-dashboard/sessions/a%20b"}}));
    shell.wait(cx, "the route event", |_, _| view.posts().len() == 7);
    let posts = view.posts();
    assert_eq!(posts[5], event("route", json!({"route": "sessions/a b"})));
    assert_eq!(posts[6], json!({"naru": 2, "id": 8, "result": null}));
    view.send(json!({"naru": 2, "k": frame_key, "id": 9, "method": "naru.setRoute", "params": {"route": "/x"}}));
    view.send(json!({"naru": 2, "k": frame_key, "id": 10, "method": "naru.navigate", "params": {"hash": "#/inbox"}}));
    view.send(json!({"naru": 2, "k": frame_key, "id": 11, "method": "naru.navigate", "params": {"hash": "#/nowhere"}}));
    shell.wait(cx, "the replies", |_, _| view.posts().len() == 10);
    assert_eq!(shell.pane(cx, key).unwrap().route, "x");
    assert_eq!(
        shell.main.read_with(cx, |m, _| m.layout().screen.clone()),
        "inbox"
    );
    assert_eq!(
        view.posts()[9],
        json!({"naru": 2, "id": 11, "result": null})
    );
}

fn event(name: &str, data: Value) -> Value {
    json!({"naru": 2, "event": name, "data": data})
}

#[gpui::test]
fn the_view_is_hidden_behind_the_menu_and_behind_another_tab(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let (db, path) = (tmp.path().join("naru.db"), tmp.path().join("layout.json"));
    seed(&db);
    save_layout(&path);
    let stub = Stub::start();
    let views: Views = Rc::default();
    let shell = open(cx, &db, &path, &stub, &views);
    shell.ready(cx);
    shell.choose(cx, "plugin-page-cc-dashboard");
    shell.loaded(cx, &views, 0);
    shell.wait(cx, "shown", |_, _| {
        views.borrow()[0].visible() == Some(true)
    });

    // The `⋯` menu covers it: a native view would paint over the popover.
    shell.click(cx, "panels-menu");
    shell.wait(cx, "hidden by the menu", |_, _| {
        views.borrow()[0].visible() == Some(false)
    });
    // A click on the backdrop, away from the list, closes it.
    shell
        .visual(cx)
        .simulate_click(gpui::point(gpui::px(5.), gpui::px(600.)), Modifiers::none());
    shell.wait(cx, "shown again", |_, _| {
        views.borrow()[0].visible() == Some(true)
    });
    assert_eq!(views.borrow()[0].rec.borrow().html.len(), 1, "no reload");

    // A second plugin pane in the same tab group takes the shown tab.
    shell.choose(cx, "plugin-echo");
    shell.wait(cx, "the second pane", |s, cx| {
        s.find(cx, "dock-panel-plugin-echo").is_some() && views.borrow().len() == 2
    });
    shell.loaded(cx, &views, 1);
    shell.wait(cx, "the first hidden", |_, _| {
        views.borrow()[0].visible() == Some(false) && views.borrow()[1].visible() == Some(true)
    });
    let html = views.borrow()[1].rec.borrow().html[0].clone();
    assert!(html.contains("/plugins/echo/ui/panel.html#k="), "{html}");
    let (first, second) = (
        shell.pane(cx, "plugin-page:cc-dashboard").unwrap(),
        shell.pane(cx, "plugin:echo").unwrap(),
    );
    assert!(first.docked && second.docked);
    assert!(!first.visible && second.visible);
}

#[gpui::test]
fn approval_shows_the_prompt_and_allow_posts_the_approve(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let (db, path) = (tmp.path().join("naru.db"), tmp.path().join("layout.json"));
    seed(&db);
    save_layout(&path);
    let stub = Stub::start();
    let views: Views = Rc::default();
    let shell = open(cx, &db, &path, &stub, &views);
    shell.ready(cx);
    shell.choose(cx, "plugin-page-gate");
    shell.wait(cx, "the prompt", |s, cx| {
        s.find(cx, "plugin-allow-gate").is_some()
    });
    // No frame, and so no view, while it waits for approval.
    assert!(views.borrow().is_empty());
    shell.click(cx, "plugin-allow-gate");
    shell.wait(cx, "the approve", |_, _| {
        !stub
            .requests("POST", "/api/plugins/gate/approve")
            .is_empty()
    });
    // The answer replaces the record, so the shell moves on to a frame.
    shell.wait(cx, "the frame", |s, cx| {
        s.find(cx, "plugin-allow-gate").is_none() && !views.borrow().is_empty()
    });
    shell.loaded(cx, &views, 0);
    let html = views.borrow()[0].rec.borrow().html[0].clone();
    assert!(html.contains("/plugins/gate/ui/index.html#k="), "{html}");
}

#[gpui::test]
fn a_failed_plugin_offers_restart_and_its_log(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let (db, path) = (tmp.path().join("naru.db"), tmp.path().join("layout.json"));
    seed(&db);
    save_layout(&path);
    let stub = Stub::start();
    let views: Views = Rc::default();
    let shell = open(cx, &db, &path, &stub, &views);
    shell.ready(cx);
    shell.choose(cx, "plugin-page-crashy");
    shell.wait(cx, "the failed shell", |s, cx| {
        s.find(cx, "plugin-restart-crashy").is_some() && s.find(cx, "plugin-log-crashy").is_some()
    });
    shell.click(cx, "plugin-restart-crashy");
    shell.wait(cx, "the restart", |_, _| {
        !stub
            .requests("POST", "/api/plugins/crashy/restart")
            .is_empty()
    });
    shell.click(cx, "plugin-log-crashy");
    shell.wait(cx, "the log", |s, cx| {
        s.find(cx, "plugin-log-text-crashy").is_some()
            && s.pane(cx, "plugin-page:crashy").unwrap().log.as_deref() == Some("boom")
    });
    // Hide log folds it again.
    shell.click(cx, "plugin-log-crashy");
    shell.wait(cx, "the log hidden", |s, cx| {
        s.find(cx, "plugin-log-text-crashy").is_none()
    });
    assert!(views.borrow().is_empty());
}

#[gpui::test]
fn a_saved_plugin_pane_is_rebuilt_on_relaunch(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let (db, path) = (tmp.path().join("naru.db"), tmp.path().join("layout.json"));
    seed(&db);
    save_layout(&path);
    let stub = Stub::start();
    let views: Views = Rc::default();
    let shell = open(cx, &db, &path, &stub, &views);
    shell.ready(cx);
    shell.choose(cx, "plugin-page-cc-dashboard");
    shell.wait(cx, "it saved", |_, _| {
        std::fs::read_to_string(&path)
            .is_ok_and(|text| text.contains("PluginPanel") && text.contains("cc-dashboard"))
    });

    let again_views: Views = Rc::default();
    let again = open(cx, &db, &path, &stub, &again_views);
    again.ready(cx);
    again.wait(cx, "the panel", |s, cx| {
        s.find(cx, "dock-panel-plugin-page-cc-dashboard").is_some()
    });
    again.loaded(cx, &again_views, 0);
    assert!(again.pane(cx, "plugin-page:cc-dashboard").unwrap().docked);
    assert!(
        again_views.borrow()[0].rec.borrow().html[0]
            .contains("/plugins/cc-dashboard/ui/index.html#k=")
    );
}

#[gpui::test]
fn a_plugin_that_leaves_the_list_hides_its_view(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let (db, path) = (tmp.path().join("naru.db"), tmp.path().join("layout.json"));
    seed(&db);
    save_layout(&path);
    let stub = Stub::start();
    let views: Views = Rc::default();
    let shell = open(cx, &db, &path, &stub, &views);
    shell.ready(cx);
    shell.choose(cx, "plugin-page-cc-dashboard");
    shell.loaded(cx, &views, 0);
    shell.wait(cx, "shown", |_, _| {
        views.borrow()[0].visible() == Some(true)
    });

    // Uninstalled: a call finds it down, which asks for the list at once.
    stub.with(|s| {
        s.plugins.retain(|p| p["id"] != "cc-dashboard");
        s.rpc_error = Some((503, "unavailable".into(), "gone".into()));
    });
    let key = views.borrow()[0].key();
    views.borrow()[0].send(json!({"naru": 2, "k": key, "id": 1, "method": "cc.dashboard"}));
    shell.wait(cx, "hidden", |_, _| {
        views.borrow()[0].visible() == Some(false)
    });
    assert!(!shell.pane(cx, "plugin-page:cc-dashboard").unwrap().visible);
}
