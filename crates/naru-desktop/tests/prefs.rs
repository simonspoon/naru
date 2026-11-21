//! Headless (GPUI TestPlatform) checks of the global Settings screen (task
//! 2910): tab routing, the Hooks tab (templates and Watchers), the Keyboard
//! tab, the Memory tab (the live notebook in the db), the Pricing tab with its
//! CC index reset, Appearance (themes, skins, the nav mark), Voice (the live,
//! speech, audio and listen sections, wake words, the people library) and
//! System (the Server section, the host, restart), each write checked in the
//! config file or the db it lands in. One loopback stub plays both `naru serve`
//! (`NARU_SERVE_URL`) and naru-audio (`NARU_AUDIO_URL`), so nothing real is
//! reached. The speech and listen sections ask the daemon for voices and models
//! on first read: the stub has none, which is the "could not ask" path, so the
//! voice and model pickers stay empty and only the typed boxes are exercised. Elements are found by the ids the live check reads from the
//! accessibility tree.
//!
//! Alone in its binary: the config file is process-wide (`NARU_CONFIG_FILE`,
//! set once, with an empty Claude Code projects dir so the CC reset reads
//! nothing real), so the tests take turns on it.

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
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

struct Env {
    _dir: tempfile::TempDir,
    config: PathBuf,
    stub: Arc<Stub>,
}

/// The loopback stub: `naru serve` and naru-audio in one.
struct Stub {
    /// naru-audio's voice library.
    people: Mutex<Vec<Value>>,
    next_id: Mutex<u64>,
    /// `<METHOD> <path>` of every request.
    log: Mutex<Vec<String>>,
    /// Answer serve's own routes with 503.
    serve_down: AtomicBool,
}

impl Stub {
    fn handle(&self, mut conn: TcpStream) {
        let mut buf = Vec::new();
        let mut chunk = [0u8; 4096];
        let (head_end, len) = loop {
            let n = conn.read(&mut chunk).unwrap_or(0);
            if n == 0 {
                return;
            }
            buf.extend_from_slice(&chunk[..n]);
            if let Some(at) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                let head = String::from_utf8_lossy(&buf[..at]).to_lowercase();
                let len = head
                    .lines()
                    .find_map(|l| l.strip_prefix("content-length:"))
                    .and_then(|v| v.trim().parse::<usize>().ok())
                    .unwrap_or(0);
                break (at + 4, len);
            }
        };
        while buf.len() < head_end + len {
            let n = conn.read(&mut chunk).unwrap_or(0);
            if n == 0 {
                break;
            }
            buf.extend_from_slice(&chunk[..n]);
        }
        let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
        let mut first = head.lines().next().unwrap_or("").split(' ');
        let (method, path) = (first.next().unwrap_or(""), first.next().unwrap_or(""));
        let body: Value = serde_json::from_slice(&buf[head_end..]).unwrap_or(Value::Null);
        self.log.lock().unwrap().push(format!("{method} {path}"));
        let (status, answer) = self.route(method, path, &body);
        let text = answer.to_string();
        let _ = write!(
            conn,
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
            text.len()
        );
    }

    fn route(&self, method: &str, path: &str, body: &Value) -> (&'static str, Value) {
        const PEOPLE: &str = "/v1/audio/speaker/people";
        let serve_up = !self.serve_down.load(Ordering::SeqCst);
        match (method, path) {
            ("GET", "/api/config/serve") if serve_up => (
                "200 OK",
                json!({
                    "port": {"value": null, "default": 7770, "effective": 7771, "flag": null},
                    "lan": {"value": null, "default": false, "effective": false, "flag": null},
                    "allow_host": {"value": null, "default": [], "effective": [], "flag": null},
                    "watch_queue": {"value": null, "default": false, "effective": false, "flag": null},
                    "watch_inbox": {"value": null, "default": false, "effective": false, "flag": true},
                    "watch_cost": {"value": null, "default": false, "effective": false, "flag": null},
                    "watch_retro": {"value": null, "default": false, "effective": false, "flag": null},
                    "watch_workflows": {"value": null, "default": true, "effective": true, "flag": null},
                    "restart_required": true,
                }),
            ),
            ("POST", "/api/restart") if serve_up => ("200 OK", json!({"restarting": true})),
            ("GET", PEOPLE) => (
                "200 OK",
                json!({"model": "stub", "people": *self.people.lock().unwrap()}),
            ),
            ("POST", PEOPLE) => {
                let mut next = self.next_id.lock().unwrap();
                *next += 1;
                let mut person = json!({"id": *next, "clips": []});
                for key in ["name", "owner", "instance"] {
                    if let Some(v) = body.get(key) {
                        person[key] = v.clone();
                    }
                }
                self.people.lock().unwrap().push(person.clone());
                ("201 Created", person)
            }
            ("DELETE", p) if p.starts_with(PEOPLE) => {
                let rest: Vec<&str> = p[PEOPLE.len()..].trim_matches('/').split('/').collect();
                let id: u64 = rest[0].parse().unwrap_or(0);
                let mut people = self.people.lock().unwrap();
                if rest.len() == 3 {
                    let clip: u64 = rest[2].parse().unwrap_or(0);
                    for person in people.iter_mut().filter(|p| p["id"] == id) {
                        person["clips"]
                            .as_array_mut()
                            .unwrap()
                            .retain(|c| c["id"] != clip);
                    }
                } else {
                    people.retain(|p| p["id"] != id);
                }
                ("200 OK", json!({"deleted": true}))
            }
            _ => (
                "404 Not Found",
                json!({"error": {"message": "no such route"}}),
            ),
        }
    }
}

static ENV: OnceLock<Env> = OnceLock::new();
static TURN: Mutex<()> = Mutex::new(());

/// Takes the turn on the process-wide config file and resets it to `config`
/// (`null` = no file at all).
fn setup(config: Value) -> (MutexGuard<'static, ()>, &'static Env) {
    let guard = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let env = ENV.get_or_init(|| {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config.json");
        std::fs::create_dir_all(dir.path().join("cc-projects")).unwrap();
        let stub = Arc::new(Stub {
            people: Mutex::new(Vec::new()),
            next_id: Mutex::new(10),
            log: Mutex::new(Vec::new()),
            serve_down: AtomicBool::new(false),
        });
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let served = stub.clone();
        std::thread::spawn(move || {
            for conn in listener.incoming().flatten() {
                let served = served.clone();
                std::thread::spawn(move || served.handle(conn));
            }
        });
        // SAFETY: set once, before any thread of this process reads them.
        unsafe {
            std::env::set_var("NARU_SERVE_URL", &url);
            std::env::set_var("NARU_AUDIO_URL", &url);
            std::env::set_var("NARU_CONFIG_FILE", &config);
            std::env::set_var("NARU_HOME", dir.path().join("home"));
            std::env::set_var("NARU_CC_PROJECTS_DIR", dir.path().join("cc-projects"));
            std::env::set_var("NARU_CC_LEDGER", dir.path().join("usage/headless.jsonl"));
        }
        Env {
            _dir: dir,
            config,
            stub,
        }
    });
    env.stub.people.lock().unwrap().clear();
    env.stub.log.lock().unwrap().clear();
    env.stub.serve_down.store(false, Ordering::SeqCst);
    if config.is_null() {
        let _ = std::fs::remove_file(&env.config);
    } else {
        std::fs::write(&env.config, serde_json::to_vec_pretty(&config).unwrap()).unwrap();
    }
    (guard, env)
}

fn config_json(env: &Env) -> Value {
    serde_json::from_slice(&std::fs::read(&env.config).unwrap_or_else(|_| b"{}".to_vec())).unwrap()
}

struct Shell {
    window: WindowHandle<Root>,
    main: Entity<Main>,
}

fn open(cx: &mut TestAppContext, db: &Path, dir: &Path, screen: &str) -> Shell {
    open_with(cx, db, dir, screen).0
}

/// [`open`], also handing back a handle to the data thread.
fn open_with(cx: &mut TestAppContext, db: &Path, dir: &Path, screen: &str) -> (Shell, Data) {
    cx.executor().allow_parking();
    let layout = dir.join("layout.json");
    // Tall: every row of a long tab is on screen, so each can be clicked.
    Layout {
        screen: screen.into(),
        window: Some(naru_desktop::layout::Rect {
            x: 0.,
            y: 0.,
            w: 1400.,
            h: 5000.,
        }),
        ..Layout::default()
    }
    .save(&layout)
    .unwrap();
    let (data, changes) = Data::open(db.to_path_buf());
    let handle = data.clone();
    let (window, main) = cx.update(|cx| {
        gpui_component::init(cx);
        common::open_main(cx, (data, changes), layout).expect("open the main window")
    });
    (Shell { window, main }, handle)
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

    fn has(&self, cx: &mut TestAppContext, id: &str) -> bool {
        self.find(cx, id).is_some()
    }

    fn click(&self, cx: &mut TestAppContext, id: &str) {
        self.wait(cx, id, |s, cx| s.find(cx, id).is_some());
        let at = self.find(cx, id).unwrap().center();
        self.visual(cx).simulate_click(at, Modifiers::none());
    }

    /// Replaces what the input `id` holds with `text`.
    fn type_over(&self, cx: &mut TestAppContext, id: &str, text: &str) {
        self.click(cx, id);
        cx.simulate_keystrokes(self.window.into(), "cmd-a");
        if text.is_empty() {
            cx.simulate_keystrokes(self.window.into(), "backspace");
        } else {
            cx.simulate_input(self.window.into(), text);
        }
    }

    fn screen(&self, cx: &mut TestAppContext) -> String {
        self.main.read_with(cx, |m, _| m.screen())
    }

    fn tab(&self, cx: &mut TestAppContext) -> Option<&'static str> {
        self.main.read_with(cx, |m, _| m.prefs_tab())
    }
}

/// The marker element each tab draws once it has loaded.
const MARKERS: [(&str, &str); 7] = [
    ("hooks", "prefs-hooks-save"),
    ("keyboard", "prefs-keys-save"),
    ("appearance", "prefs-nav-mark"),
    ("voice", "prefs-live-save"),
    ("memory", "prefs-memory-meter"),
    ("pricing", "prefs-pricing-save"),
    ("system", "prefs-serve-save"),
];

#[gpui::test]
fn the_tab_row_opens_each_tab_and_it_is_saved_like_any_screen(cx: &mut TestAppContext) {
    let (_turn, _env) = setup(Value::Null);
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    Store::open(&db).unwrap();
    let shell = open(cx, &db, tmp.path(), "settings");
    shell.wait(cx, "the hooks tab", |s, cx| s.has(cx, "prefs-hooks-save"));
    assert_eq!(shell.tab(cx), Some("hooks"));
    assert_eq!(shell.screen(cx), "settings");
    assert!(shell.has(cx, "nav-settings"));
    assert_eq!(
        shell.main.read_with(cx, |m, _| m.screen_title()),
        "Settings"
    );
    for (tab, _) in MARKERS {
        assert!(shell.has(cx, &format!("settings-tab-{tab}")), "{tab}");
    }
    // The muted intro names the config file the tabs edit (the web's "Stored in").
    assert!(shell.has(cx, "prefs-config-path"));
    // No gestures tab: that is the old Mac app's camera.
    assert!(!shell.has(cx, "settings-tab-gestures"));

    for (tab, marker) in MARKERS {
        shell.click(cx, &format!("settings-tab-{tab}"));
        shell.wait(cx, marker, |s, cx| s.has(cx, marker));
        let route = if tab == "hooks" {
            "settings".to_string()
        } else {
            format!("settings/{tab}")
        };
        assert_eq!(shell.screen(cx), route);
        assert_eq!(shell.tab(cx), Some(tab));
        // Saved in the layout, as any screen is.
        assert_eq!(
            shell.main.read_with(cx, |m, _| m.layout().screen.clone()),
            route
        );
        // The nav row is the Settings row on every tab.
        assert!(shell.has(cx, "nav-settings"));
        assert!(!shell.has(cx, &format!("nav-settings/{tab}")));
    }
    // Only the open tab is drawn.
    assert!(!shell.has(cx, "prefs-hooks-save"));
}

#[gpui::test]
fn a_saved_tab_reopens_and_an_unknown_one_is_the_first(cx: &mut TestAppContext) {
    let (_turn, _env) = setup(Value::Null);
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    Store::open(&db).unwrap();
    let shell = open(cx, &db, tmp.path(), "settings/keyboard");
    shell.wait(cx, "the keyboard tab", |s, cx| s.has(cx, "prefs-keys-save"));
    assert_eq!(shell.tab(cx), Some("keyboard"));
    assert_eq!(shell.screen(cx), "settings/keyboard");

    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    Store::open(&db).unwrap();
    let shell = open(cx, &db, tmp.path(), "settings/mystery");
    shell.wait(cx, "hooks", |s, cx| s.has(cx, "prefs-hooks-save"));
    assert_eq!(shell.tab(cx), Some("hooks"));
    assert!(shell.has(cx, "nav-settings"));
}

#[gpui::test]
fn hooks_save_lands_in_the_config_file_and_a_refused_template_is_shown(cx: &mut TestAppContext) {
    let (_turn, env) = setup(json!({
        "commands": {"queue-watcher": "echo hello"},
        "other": {"kept": true},
    }));
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    Store::open(&db).unwrap();
    let shell = open(cx, &db, tmp.path(), "settings");
    shell.wait(cx, "the hooks", |s, cx| {
        s.has(cx, "prefs-hook-queue-watcher")
    });
    shell.wait(cx, "the seed", |s, cx| {
        s.main.read_with(cx, |m, cx| {
            m.prefs().hooks().text("queue-watcher", cx).as_deref() == Some("echo hello")
        })
    });
    assert!(shell.has(cx, "prefs-hook-queue-watcher-default"));
    assert!(shell.has(cx, "prefs-hook-inbox-watcher"));

    // Edit the queue watcher: save.
    shell.type_over(cx, "prefs-hook-queue-watcher", "echo changed");
    shell.wait(cx, "unsaved", |s, cx| s.has(cx, "prefs-hooks-state"));
    shell.click(cx, "prefs-hooks-save");
    shell.wait(cx, "the template in the file", |_, _| {
        config_json(env)["commands"]["queue-watcher"] == "echo changed"
    });
    // The other sections of the file are untouched.
    assert_eq!(config_json(env)["other"], json!({"kept": true}));
    shell.wait(cx, "saved", |s, cx| {
        s.main.read_with(cx, |m, _| {
            *m.prefs().hooks().status() == naru_desktop::prefs::Save::Saved
        })
    });

    // A placeholder the action does not offer is named as it is typed, and the
    // server refuses the save: nothing is written, its message shows.
    shell.type_over(cx, "prefs-hook-inbox-watcher", "echo {nope}");
    shell.wait(cx, "the scope error", |s, cx| {
        s.has(cx, "prefs-hook-inbox-watcher-error")
    });
    shell.click(cx, "prefs-hooks-save");
    shell.wait(cx, "the refusal", |s, cx| s.has(cx, "prefs-hooks-error"));
    assert!(config_json(env)["commands"].get("inbox-watcher").is_none());
    assert_eq!(
        config_json(env)["commands"]["queue-watcher"],
        "echo changed"
    );

    // The draft survives a visit to another tab (and a reload on return).
    shell.click(cx, "settings-tab-keyboard");
    shell.wait(cx, "the keyboard", |s, cx| s.has(cx, "prefs-keys-save"));
    shell.click(cx, "settings-tab-hooks");
    shell.wait(cx, "the hooks again", |s, cx| {
        s.has(cx, "prefs-hook-inbox-watcher")
    });
    shell.wait(cx, "the reload", |s, cx| {
        s.main.read_with(cx, |m, _| m.prefs().hooks().loaded())
    });
    assert_eq!(
        shell
            .main
            .read_with(cx, |m, cx| m.prefs().hooks().text("inbox-watcher", cx)),
        Some("echo {nope}".to_string())
    );
    assert!(shell.has(cx, "prefs-hook-inbox-watcher-error"));

    // Reset to default clears the box; saving removes the configured key.
    shell.click(cx, "prefs-hook-inbox-watcher-reset");
    shell.wait(cx, "the box to clear", |s, cx| {
        s.main
            .read_with(cx, |m, cx| m.prefs().hooks().text("inbox-watcher", cx))
            == Some(String::new())
    });
    shell.click(cx, "prefs-hook-queue-watcher-reset");
    shell.wait(cx, "both clear", |s, cx| {
        s.main
            .read_with(cx, |m, cx| m.prefs().hooks().text("queue-watcher", cx))
            == Some(String::new())
    });
    shell.click(cx, "prefs-hooks-save");
    shell.wait(cx, "the key removed", |_, _| {
        config_json(env)["commands"].get("queue-watcher").is_none()
    });
}

#[gpui::test]
fn watchers_save_lands_in_the_config_file(cx: &mut TestAppContext) {
    let (_turn, env) = setup(Value::Null);
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    Store::open(&db).unwrap();
    let shell = open(cx, &db, tmp.path(), "settings");
    shell.wait(cx, "the watchers", |s, cx| {
        s.has(cx, "prefs-watchers-queue")
            && s.main.read_with(cx, |m, _| m.prefs().watchers().loaded())
    });

    // Out of range: named as it is typed, and Save does nothing.
    shell.type_over(cx, "prefs-watchers-queue", "0");
    shell.wait(cx, "the field error", |s, cx| {
        s.has(cx, "prefs-watchers-queue-error")
    });
    shell.click(cx, "prefs-watchers-save");
    cx.run_until_parked();
    assert!(!env.config.exists());

    shell.type_over(cx, "prefs-watchers-queue", "3");
    shell.wait(cx, "the error gone", |s, cx| {
        !s.has(cx, "prefs-watchers-queue-error")
    });
    shell.click(cx, "prefs-watchers-save");
    shell.wait(cx, "the limit in the file", |_, _| {
        config_json(env)["watchers"]["queue-concurrency"] == 3
    });
    shell.wait(cx, "saved", |s, cx| {
        s.main.read_with(cx, |m, _| {
            *m.prefs().watchers().status() == naru_desktop::prefs::Save::Saved
        })
    });

    // Blank is the default: the key goes.
    shell.type_over(cx, "prefs-watchers-queue", "");
    shell.click(cx, "prefs-watchers-save");
    shell.wait(cx, "the key removed", |_, _| {
        config_json(env)["watchers"]
            .get("queue-concurrency")
            .is_none()
    });
}

#[gpui::test]
fn keyboard_save_sends_only_what_changed_and_a_conflict_is_shown(cx: &mut TestAppContext) {
    let (_turn, env) = setup(json!({"keymap": {"live-listen": ["Mod+Alt+L"]}}));
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    Store::open(&db).unwrap();
    let shell = open(cx, &db, tmp.path(), "settings/keyboard");
    shell.wait(cx, "the keymap", |s, cx| {
        s.has(cx, "prefs-key-create-task")
            && s.main.read_with(cx, |m, _| m.prefs().keyboard().loaded())
    });
    for id in [
        "command-palette",
        "focus-left",
        "focus-down",
        "focus-up",
        "focus-right",
        "create-task",
        "live-listen",
        "live-cancel",
    ] {
        assert!(shell.has(cx, &format!("prefs-key-{id}")), "{id}");
        assert!(shell.has(cx, &format!("prefs-key-{id}-chords")), "{id}");
    }

    // A chord already bound to another action is refused as it is typed and
    // Save does nothing.
    shell.type_over(cx, "prefs-key-live-cancel", "h");
    shell.wait(cx, "the conflict", |s, cx| {
        s.has(cx, "prefs-key-live-cancel-error") && s.has(cx, "prefs-key-focus-left-error")
    });
    shell.click(cx, "prefs-keys-save");
    cx.run_until_parked();
    assert_eq!(
        config_json(env),
        json!({"keymap": {"live-listen": ["Mod+Alt+L"]}})
    );

    // Not a chord at all.
    shell.type_over(cx, "prefs-key-live-cancel", "Mod+");
    shell.wait(cx, "the invalid chord", |s, cx| {
        s.has(cx, "prefs-key-live-cancel-error") && !s.has(cx, "prefs-key-focus-left-error")
    });

    // A rebind saves alone (in the canonical spelling); the override already
    // in the file stays.
    shell.type_over(cx, "prefs-key-live-cancel", "Escape");
    shell.type_over(cx, "prefs-key-create-task", "Mod+Shift+N");
    shell.wait(cx, "no errors", |s, cx| {
        !s.has(cx, "prefs-key-live-cancel-error") && !s.has(cx, "prefs-key-create-task-error")
    });
    shell.click(cx, "prefs-keys-save");
    shell.wait(cx, "the chord in the file", |_, _| {
        config_json(env)["keymap"]["create-task"] == json!(["Mod+Shift+n"])
    });
    let keymap = config_json(env)["keymap"].clone();
    assert_eq!(keymap["live-listen"], json!(["Mod+Alt+L"]));
    // Escape is live-cancel's own default: an absence, never a stored copy.
    assert!(keymap.get("live-cancel").is_none());

    // Put back to the shipped chords: the override is removed.
    shell.wait(cx, "saved", |s, cx| {
        s.main.read_with(cx, |m, _| {
            *m.prefs().keyboard().status() == naru_desktop::prefs::Save::Saved
        })
    });
    shell.click(cx, "prefs-key-create-task-reset");
    shell.click(cx, "prefs-key-live-listen-reset");
    shell.click(cx, "prefs-keys-save");
    shell.wait(cx, "the overrides removed", |_, _| {
        let k = config_json(env)["keymap"].clone();
        k.get("create-task").is_none() && k.get("live-listen").is_none()
    });
}

#[gpui::test]
fn memory_add_edit_and_delete_land_in_the_db(cx: &mut TestAppContext) {
    let (_turn, _env) = setup(Value::Null);
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    let mut store = Store::open(&db).unwrap();
    let first = store.add_notebook_entry("prefers short answers").unwrap();
    let shell = open(cx, &db, tmp.path(), "settings/memory");
    let row = format!("prefs-memory-{}", first.id);
    shell.wait(cx, "the entry", |s, cx| s.has(cx, &row));
    assert!(shell.has(cx, &format!("{row}-meta")));
    assert!(shell.has(cx, "prefs-memory-meter"));

    // Add.
    shell.click(cx, "prefs-memory-add-input");
    cx.simulate_input(shell.window.into(), "likes tea");
    shell.click(cx, "prefs-memory-add");
    shell.wait(cx, "the entry in the db", |_, _| {
        store
            .list_notebook(false)
            .unwrap()
            .iter()
            .any(|e| e.body == "likes tea")
    });
    let added = store
        .list_notebook(false)
        .unwrap()
        .into_iter()
        .find(|e| e.body == "likes tea")
        .unwrap();
    shell.wait(cx, "the new row", |s, cx| {
        s.has(cx, &format!("prefs-memory-{}", added.id))
    });
    // The add box is empty again.
    shell.wait(cx, "the box to clear", |s, cx| {
        s.main.read_with(cx, |m, _| {
            !m.prefs().memory().busy() && m.prefs().memory().entries().len() == 2
        })
    });

    // A body past the entry length is named and not sent.
    shell.click(cx, "prefs-memory-add-input");
    cx.simulate_input(shell.window.into(), &"x".repeat(601));
    shell.wait(cx, "the length error", |s, cx| {
        s.has(cx, "prefs-memory-add-field-error")
    });
    shell.click(cx, "prefs-memory-add");
    cx.run_until_parked();
    assert_eq!(store.list_notebook(false).unwrap().len(), 2);
    shell.click(cx, "prefs-memory-add-input");
    cx.simulate_keystrokes(shell.window.into(), "cmd-a backspace");
    shell.wait(cx, "the length error gone", |s, cx| {
        !s.has(cx, "prefs-memory-add-field-error")
    });

    // Edit: replace the body in place.
    shell.click(cx, &format!("{row}-edit"));
    shell.click(cx, &format!("{row}-input"));
    cx.simulate_keystrokes(shell.window.into(), "cmd-a");
    cx.simulate_input(shell.window.into(), "prefers detail");
    shell.click(cx, &format!("{row}-save"));
    shell.wait(cx, "the edit in the db", |_, _| {
        store
            .list_notebook(false)
            .unwrap()
            .iter()
            .any(|e| e.id == first.id && e.body == "prefers detail")
    });
    shell.wait(cx, "the form to close", |s, cx| {
        !s.has(cx, &format!("{row}-input")) && s.has(cx, &row)
    });

    // Cancel leaves the entry alone.
    shell.click(cx, &format!("{row}-edit"));
    shell.click(cx, &format!("{row}-cancel"));
    shell.wait(cx, "cancel", |s, cx| !s.has(cx, &format!("{row}-input")));

    // Delete retires it: the active list no longer holds it.
    let doomed = format!("prefs-memory-{}", added.id);
    shell.click(cx, &format!("{doomed}-delete"));
    shell.wait(cx, "the entry retired", |_, _| {
        store.list_notebook(false).unwrap().len() == 1
    });
    shell.wait(cx, "the row to go", |s, cx| !s.has(cx, &doomed));

    // Another connection's entry shows without a click.
    let outside = store.add_notebook_entry("from outside").unwrap();
    shell.wait(cx, "the outside entry", |s, cx| {
        s.has(cx, &format!("prefs-memory-{}", outside.id))
    });
}

#[gpui::test]
fn pricing_save_clear_and_new_rows_land_in_the_config_file(cx: &mut TestAppContext) {
    let (_turn, env) = setup(json!({
        "pricing": {"mine": {"input": 1, "output": 2, "cache_read": 3, "cache_write": 4, "cache_write_1h": 5}},
    }));
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    Store::open(&db).unwrap();
    let shell = open(cx, &db, tmp.path(), "settings/pricing");
    shell.wait(cx, "the table", |s, cx| {
        s.has(cx, "prefs-price-mine-input")
            && s.has(cx, "prefs-price-claude-opus-5-input")
            && s.main.read_with(cx, |m, _| m.prefs().pricing().loaded())
    });

    // Edit one rate of a built-in family: the other four are the built-in's.
    shell.type_over(cx, "prefs-price-claude-opus-5-input", "6");
    shell.click(cx, "prefs-pricing-save");
    shell.wait(cx, "the row in the file", |_, _| {
        config_json(env)["pricing"]["claude-opus-5"]["input"] == 6.0
    });
    let row = config_json(env)["pricing"]["claude-opus-5"].clone();
    assert_eq!(row["output"], 25.0);
    assert_eq!(row["cache_read"], 0.5);
    assert_eq!(
        config_json(env)["pricing"]["mine"]["output"],
        2.0,
        "an untouched row stays"
    );
    shell.wait(cx, "saved", |s, cx| {
        s.main.read_with(cx, |m, _| {
            *m.prefs().pricing().status() == naru_desktop::prefs::Save::Saved
        })
    });

    // A rate that is not a number is named and blocks the save.
    shell.type_over(cx, "prefs-price-claude-opus-5-output", "abc");
    shell.wait(cx, "the rate error", |s, cx| {
        s.has(cx, "prefs-price-claude-opus-5-error")
    });
    shell.click(cx, "prefs-pricing-save");
    cx.run_until_parked();
    assert_eq!(config_json(env)["pricing"]["claude-opus-5"]["output"], 25.0);
    // Reset the family: the override goes, and so does the error.
    shell.click(cx, "prefs-price-claude-opus-5-clear");
    shell.wait(cx, "the error gone", |s, cx| {
        !s.has(cx, "prefs-price-claude-opus-5-error")
    });

    // Clear the added row and add a new one in the same save.
    shell.click(cx, "prefs-price-mine-clear");
    shell.click(cx, "prefs-price-add");
    shell.wait(cx, "the new row", |s, cx| {
        s.has(cx, "prefs-price-new1-prefix")
    });
    // A half-filled new row is named, and blocks the save.
    shell.type_over(cx, "prefs-price-new1-prefix", "fresh-model");
    shell.type_over(cx, "prefs-price-new1-input", "1.5");
    shell.wait(cx, "the new row's errors", |s, cx| {
        s.has(cx, "prefs-pricing-errors")
    });
    shell.type_over(cx, "prefs-price-new1-output", "7");
    shell.type_over(cx, "prefs-price-new1-cache_read", "0.1");
    shell.type_over(cx, "prefs-price-new1-cache_write", "2");
    shell.type_over(cx, "prefs-price-new1-cache_write_1h", "3");
    shell.wait(cx, "no errors", |s, cx| !s.has(cx, "prefs-pricing-errors"));
    shell.click(cx, "prefs-pricing-save");
    shell.wait(cx, "the new row in the file", |_, _| {
        let pricing = config_json(env)["pricing"].clone();
        pricing["fresh-model"]["input"] == 1.5
            && pricing.get("mine").is_none()
            && pricing.get("claude-opus-5").is_none()
    });
    // The added row is an ordinary row now, and the form is clean.
    shell.wait(cx, "the row", |s, cx| {
        s.has(cx, "prefs-price-fresh-model-input") && !s.has(cx, "prefs-price-new1-prefix")
    });
}

#[gpui::test]
fn the_cc_index_reset_asks_first_and_shows_its_counts(cx: &mut TestAppContext) {
    let (_turn, _env) = setup(Value::Null);
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    Store::open(&db).unwrap();
    let shell = open(cx, &db, tmp.path(), "settings/pricing");
    shell.wait(cx, "the reset button", |s, cx| s.has(cx, "prefs-cc-reset"));

    // The first press only arms it; cancelling disarms.
    shell.click(cx, "prefs-cc-reset");
    shell.wait(cx, "the confirmation", |s, cx| {
        s.has(cx, "prefs-cc-confirm")
    });
    shell.click(cx, "prefs-cc-cancel");
    shell.wait(cx, "disarmed", |s, cx| s.has(cx, "prefs-cc-reset"));
    cx.run_until_parked();
    assert!(!shell.has(cx, "prefs-cc-report"));

    // The second press runs `cc::reset_and_sync` over the (empty) projects dir.
    shell.click(cx, "prefs-cc-reset");
    shell.click(cx, "prefs-cc-confirm");
    shell.wait(cx, "the report", |s, cx| s.has(cx, "prefs-cc-report"));
    assert_eq!(
        shell
            .main
            .read_with(cx, |m, _| m.prefs().pricing().cc().report().cloned()),
        Some(Ok([0, 0, 0, 0]))
    );
    shell.wait(cx, "the button back", |s, cx| s.has(cx, "prefs-cc-reset"));
}

/// The dark/light mode the shell has applied right now.
fn shell_is_dark(cx: &mut TestAppContext) -> bool {
    use gpui_component::ActiveTheme as _;
    cx.update(|cx| cx.theme().is_dark())
}

#[gpui::test]
fn a_theme_pick_lands_in_the_config_and_the_shell_applies_it(cx: &mut TestAppContext) {
    let (_turn, env) = setup(Value::Null);
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    let mut store = Store::open(&db).unwrap();
    store.create_mark_skin("Mine", "<html></html>").unwrap();
    let shell = open(cx, &db, tmp.path(), "settings/appearance");
    shell.wait(cx, "the pickers", |s, cx| {
        s.has(cx, "prefs-theme-light")
            && s.has(cx, "prefs-skin-custom-1")
            && s.main.read_with(cx, |m, _| m.prefs().appearance().loaded())
    });
    // No editor on a built-in theme.
    assert!(!shell.has(cx, "prefs-theme-save"));

    // Pick Light: saved, and the shell turns light on its own.
    shell.click(cx, "prefs-theme-light");
    shell.wait(cx, "light in the file", |_, _| {
        config_json(env)["appearance"]["theme"] == "light"
    });
    shell.wait(cx, "the shell to follow", |_, cx| !shell_is_dark(cx));
    shell.click(cx, "prefs-theme-dark");
    shell.wait(cx, "dark again", |_, _| {
        config_json(env)["appearance"]["theme"] == "dark"
    });

    // Duplicate Dark: a custom theme, picked, with its editor.
    shell.click(cx, "prefs-theme-dark-copy");
    shell.wait(cx, "the copy", |s, cx| {
        s.has(cx, "prefs-theme-slot-accent") && s.has(cx, "prefs-theme-custom-1")
    });
    assert_eq!(config_json(env)["appearance"]["theme"], "custom-1");
    // A typed colour that is not one is named; a good one saves to the theme.
    shell.type_over(cx, "prefs-theme-slot-accent", "red");
    shell.wait(cx, "the colour error", |s, cx| {
        s.has(cx, "prefs-theme-slot-accent-error")
    });
    shell.type_over(cx, "prefs-theme-slot-accent", "#F00");
    shell.type_over(cx, "prefs-theme-name", "Warm");
    shell.wait(cx, "no colour error", |s, cx| {
        !s.has(cx, "prefs-theme-slot-accent-error")
    });
    shell.click(cx, "prefs-theme-save");
    shell.wait(cx, "the theme in the db", |_, _| {
        let t = naru::core::theme::show(&store, "custom-1").unwrap();
        t.slots.accent == "#ff0000" && t.name == "Warm"
    });

    // The mark: a built-in skin, the nav switch, and deleting a custom skin.
    shell.click(cx, "prefs-skin-face");
    shell.wait(cx, "the skin in the file", |_, _| {
        config_json(env)["appearance"]["mark-skin"] == "face"
    });
    shell.click(cx, "prefs-nav-mark");
    shell.wait(cx, "the mark off", |_, _| {
        config_json(env)["appearance"]["nav-mark"] == "off"
    });
    shell.click(cx, "prefs-skin-custom-1");
    shell.wait(cx, "the custom skin chosen", |_, _| {
        config_json(env)["appearance"]["mark-skin"] == "custom-1"
    });
    shell.click(cx, "prefs-skin-custom-1-delete");
    shell.wait(cx, "the skin gone", |s, cx| {
        store.list_mark_skins().unwrap().is_empty() && !s.has(cx, "prefs-skin-custom-1")
    });
    // Deleting the chosen skin cleared the saved choice.
    assert!(config_json(env)["appearance"].get("mark-skin").is_none());

    // Delete the custom theme: gone, and the setting falls back to system.
    shell.click(cx, "prefs-theme-delete");
    shell.wait(cx, "the theme gone", |s, cx| {
        store.list_custom_themes().unwrap().is_empty() && !s.has(cx, "prefs-theme-custom-1")
    });
    assert!(config_json(env)["appearance"].get("theme").is_none());
    assert!(!shell.has(cx, "prefs-theme-save"));
}

#[gpui::test]
fn the_voice_sections_save_to_the_config_file(cx: &mut TestAppContext) {
    let (_turn, env) = setup(Value::Null);
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    Store::open(&db).unwrap();
    let shell = open(cx, &db, tmp.path(), "settings/voice");
    shell.wait(cx, "every section", |s, cx| {
        s.has(cx, "prefs-live-auto-send")
            && s.has(cx, "prefs-speech-speed")
            && s.has(cx, "prefs-audio-url")
            && s.has(cx, "prefs-listen-engine")
            && s.has(cx, "prefs-wake-entry")
            && s.has(cx, "prefs-people-name")
            && naru_desktop::prefs::form::Which::ALL
                .iter()
                .all(|w| s.main.read_with(cx, |m, _| m.prefs().form(*w).loaded()))
    });

    // Live: the wait, out of range first.
    shell.type_over(cx, "prefs-live-auto-send", "10");
    shell.wait(cx, "the range error", |s, cx| {
        s.has(cx, "prefs-live-auto-send-error")
    });
    shell.click(cx, "prefs-live-save");
    cx.run_until_parked();
    assert!(!env.config.exists());
    shell.type_over(cx, "prefs-live-auto-send", "3000");
    shell.type_over(cx, "prefs-live-handoff", "50000");
    shell.click(cx, "prefs-live-save");
    shell.wait(cx, "the live settings in the file", |_, _| {
        let live = config_json(env)["live"].clone();
        live["auto-send-ms"] == 3000 && live["handoff-tokens"] == 50000
    });

    // Speech: the speed (snapped to the step) and a voice name.
    shell.type_over(cx, "prefs-speech-speed", "9");
    shell.wait(cx, "the speed error", |s, cx| {
        s.has(cx, "prefs-speech-speed-error")
    });
    shell.type_over(cx, "prefs-speech-speed", "1.24");
    shell.type_over(cx, "prefs-speech-voice", "bm_george");
    shell.click(cx, "prefs-speech-save");
    shell.wait(cx, "the speech settings in the file", |_, _| {
        let speech = config_json(env)["speech"].clone();
        speech["speed"] == 1.25 && speech["voice"] == "bm_george"
    });
    // Speed 1 is the default: the key goes.
    shell.type_over(cx, "prefs-speech-speed", "1");
    shell.click(cx, "prefs-speech-save");
    shell.wait(cx, "the speed removed", |_, _| {
        config_json(env)["speech"].get("speed").is_none()
    });

    // Audio: test the typed address, then save it.
    shell.type_over(cx, "prefs-audio-url", "127.0.0.1:1");
    shell.click(cx, "prefs-audio-test");
    shell.wait(cx, "the test result", |s, cx| {
        s.main
            .read_with(cx, |m, _| m.prefs().audio_test().line().is_some())
    });
    assert_eq!(
        shell
            .main
            .read_with(cx, |m, _| m.prefs().audio_test().line().map(String::from)),
        Some("Not reachable at http://127.0.0.1:1".to_string())
    );
    assert!(shell.has(cx, "prefs-audio-test-result"));
    shell.click(cx, "prefs-audio-save");
    shell.wait(cx, "the address in the file", |_, _| {
        config_json(env)["audio"]["url"] == "http://127.0.0.1:1"
    });

    // Listen: the engine by its choice, and a vocabulary line.
    shell.click(cx, "prefs-listen-engine-choice-browser");
    shell.type_over(cx, "prefs-listen-vocabulary", "a:b");
    shell.wait(cx, "the vocabulary error", |s, cx| {
        s.has(cx, "prefs-listen-vocabulary-error")
    });
    shell.type_over(cx, "prefs-listen-vocabulary", "kubectl :2");
    shell.wait(cx, "no vocabulary error", |s, cx| {
        !s.has(cx, "prefs-listen-vocabulary-error")
    });
    shell.click(cx, "prefs-listen-save");
    shell.wait(cx, "the listen settings in the file", |_, _| {
        let listen = config_json(env)["listen"].clone();
        listen["engine"] == "browser" && listen["vocabulary"] == "kubectl :2"
    });
    // The server's default engine typed out again is a removal.
    shell.click(cx, "prefs-listen-engine-choice-server");
    shell.click(cx, "prefs-listen-save");
    shell.wait(cx, "the engine removed", |_, _| {
        config_json(env)["listen"].get("engine").is_none()
    });

    // The earlier saves survived the later ones.
    assert_eq!(config_json(env)["live"]["auto-send-ms"], 3000);
    assert_eq!(config_json(env)["speech"]["voice"], "bm_george");
}

#[gpui::test]
fn wake_words_save_through_the_ambient_config(cx: &mut TestAppContext) {
    let (_turn, _env) = setup(Value::Null);
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    Store::open(&db).unwrap();
    let shell = open(cx, &db, tmp.path(), "settings/voice");
    shell.wait(cx, "the wake words", |s, cx| {
        s.has(cx, "prefs-wake-0") && s.main.read_with(cx, |m, _| m.prefs().wake().loaded())
    });
    assert_eq!(
        shell.main.read_with(cx, |m, _| m.prefs().wake().words()),
        ["Naru"]
    );

    // A too-short word is named and blocks the save.
    shell.click(cx, "prefs-wake-entry");
    cx.simulate_input(shell.window.into(), "ab");
    shell.click(cx, "prefs-wake-add");
    shell.wait(cx, "the problem", |s, cx| s.has(cx, "prefs-wake-problem"));
    shell.click(cx, "prefs-wake-save");
    cx.run_until_parked();
    assert_eq!(naru::core::config::ambient().unwrap().wake_words, ["Naru"]);
    shell.click(cx, "prefs-wake-1-remove");
    shell.wait(cx, "the word removed", |s, cx| !s.has(cx, "prefs-wake-1"));

    // Add one, make it primary, save.
    shell.click(cx, "prefs-wake-entry");
    cx.simulate_input(shell.window.into(), "Jarvis");
    shell.click(cx, "prefs-wake-add");
    shell.wait(cx, "the word", |s, cx| s.has(cx, "prefs-wake-1"));
    shell.click(cx, "prefs-wake-1-primary");
    shell.wait(cx, "the order", |s, cx| {
        s.main.read_with(cx, |m, _| m.prefs().wake().words()) == ["Jarvis", "Naru"]
    });
    shell.click(cx, "prefs-wake-save");
    shell.wait(cx, "the list in the config", |_, _| {
        naru::core::config::ambient().unwrap().wake_words == ["Jarvis", "Naru"]
    });
    shell.wait(cx, "saved", |s, cx| {
        s.main.read_with(cx, |m, _| {
            *m.prefs().wake().status() == naru_desktop::prefs::Save::Saved
                && !m.prefs().wake().dirty()
        })
    });

    // Wake on voice off: the list is empty (explicit "voice wake off").
    shell.click(cx, "prefs-wake-on");
    shell.wait(cx, "the list emptied", |s, cx| !s.has(cx, "prefs-wake-0"));
    shell.click(cx, "prefs-wake-save");
    shell.wait(cx, "off in the config", |_, _| {
        naru::core::config::ambient().unwrap().wake_words.is_empty()
    });
}

#[gpui::test]
fn the_voice_library_adds_and_deletes_people_and_clips_and_the_guard_toggles(
    cx: &mut TestAppContext,
) {
    let (_turn, env) = setup(Value::Null);
    env.stub.people.lock().unwrap().push(json!({
        "id": 5, "name": "Bob", "owner": false, "instance": null,
        "clips": [
            {"id": 51, "created_at": 1_700_000_000, "seconds": 3.2, "has_audio": true},
            {"id": 52, "seconds": 0, "has_audio": false},
        ],
    }));
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    Store::open(&db).unwrap();
    let shell = open(cx, &db, tmp.path(), "settings/voice");
    shell.wait(cx, "the library", |s, cx| {
        s.has(cx, "prefs-person-5") && s.has(cx, "prefs-clip-5-51") && s.has(cx, "prefs-guard")
    });

    // Add a person who is "me": the daemon gets the name, the owner flag and
    // this instance's id.
    shell.click(cx, "prefs-people-name");
    cx.simulate_input(shell.window.into(), "Ann  Lee");
    shell.click(cx, "prefs-people-owner");
    shell.click(cx, "prefs-people-add");
    shell.wait(cx, "the person in the library", |s, cx| {
        env.stub.people.lock().unwrap().len() == 2 && s.has(cx, "prefs-person-11")
    });
    let ann = env.stub.people.lock().unwrap()[1].clone();
    assert_eq!(ann["name"], "Ann Lee");
    assert_eq!(ann["owner"], true);
    assert!(ann["instance"].is_string(), "{ann}");

    // Delete a clip, then the person.
    shell.click(cx, "prefs-clip-5-51-delete");
    shell.wait(cx, "the clip gone", |s, cx| {
        !s.has(cx, "prefs-clip-5-51") && s.has(cx, "prefs-clip-5-52")
    });
    shell.click(cx, "prefs-person-5-delete");
    shell.wait(cx, "the person gone", |s, cx| {
        !s.has(cx, "prefs-person-5") && env.stub.people.lock().unwrap().len() == 1
    });
    assert!(
        env.stub
            .log
            .lock()
            .unwrap()
            .iter()
            .any(|l| l == "DELETE /v1/audio/speaker/people/5/clips/51")
    );

    // The voice guard is a config switch, not the daemon's.
    assert!(!naru::core::config::voice_guard().unwrap());
    shell.click(cx, "prefs-guard");
    shell.wait(cx, "the guard on", |_, _| {
        naru::core::config::voice_guard().unwrap()
    });
    shell.wait(cx, "the guard shown", |s, cx| {
        s.main.read_with(cx, |m, _| m.prefs().people().guard()) == Some(true)
    });
}

#[gpui::test]
fn the_server_section_saves_what_changed_and_says_when_serve_is_down(cx: &mut TestAppContext) {
    let (_turn, env) = setup(json!({"serve": {"watch-inbox": true}}));
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    Store::open(&db).unwrap();

    // Serve down: the stored values show, and the section says so.
    env.stub.serve_down.store(true, Ordering::SeqCst);
    let shell = open(cx, &db, tmp.path(), "settings/system");
    shell.wait(cx, "the unavailable note", |s, cx| {
        s.has(cx, "prefs-serve-unavailable") && s.has(cx, "prefs-serve-port")
    });
    assert_eq!(
        shell
            .main
            .read_with(cx, |m, _| m.prefs().system().serve().serve_reachable()),
        Some(false)
    );

    // Serve up (reopen the tab): its flags and restart notice show.
    env.stub.serve_down.store(false, Ordering::SeqCst);
    shell.click(cx, "settings-tab-hooks");
    shell.wait(cx, "the hooks", |s, cx| s.has(cx, "prefs-hooks-save"));
    shell.click(cx, "settings-tab-system");
    shell.wait(cx, "serve's answer", |s, cx| {
        s.has(cx, "prefs-serve-restart-required") && !s.has(cx, "prefs-serve-unavailable")
    });
    // `--watch-inbox` pins that switch on this run.
    assert!(shell.has(cx, "prefs-serve-watch-inbox-pin"));

    // A port out of range is named and saves nothing.
    shell.type_over(cx, "prefs-serve-port", "0");
    shell.wait(cx, "the port error", |s, cx| {
        s.has(cx, "prefs-serve-port-error")
    });
    shell.click(cx, "prefs-serve-save");
    cx.run_until_parked();
    assert_eq!(config_json(env), json!({"serve": {"watch-inbox": true}}));

    // A port and a watcher switch, as the keys update_config_serve builds.
    shell.type_over(cx, "prefs-serve-port", "7781");
    shell.click(cx, "prefs-serve-watch-queue");
    shell.wait(cx, "no port error", |s, cx| {
        !s.has(cx, "prefs-serve-port-error")
    });
    shell.click(cx, "prefs-serve-save");
    shell.wait(cx, "the serve settings in the file", |_, _| {
        let serve = config_json(env)["serve"].clone();
        serve["port"] == 7781 && serve["watch-queue"] == true && serve["watch-inbox"] == true
    });
    shell.wait(cx, "saved", |s, cx| {
        s.main.read_with(cx, |m, _| {
            *m.prefs().system().serve().status() == naru_desktop::prefs::Save::Saved
        })
    });

    // The host's figures are read off the main thread, and Restart asks first.
    shell.wait(cx, "the host", |s, cx| {
        s.has(cx, "prefs-sys-mem") && s.has(cx, "prefs-restart")
    });
    shell.click(cx, "prefs-restart");
    shell.wait(cx, "the confirmation", |s, cx| {
        s.has(cx, "prefs-restart-confirm")
    });
    shell.click(cx, "prefs-restart-cancel");
    shell.wait(cx, "disarmed", |s, cx| s.has(cx, "prefs-restart"));
    assert!(
        !env.stub
            .log
            .lock()
            .unwrap()
            .iter()
            .any(|l| l == "POST /api/restart"),
        "cancelling must not restart"
    );
    shell.click(cx, "prefs-restart");
    shell.click(cx, "prefs-restart-confirm");
    shell.wait(cx, "the restart", |s, cx| {
        s.has(cx, "prefs-restart-result")
            && env
                .stub
                .log
                .lock()
                .unwrap()
                .iter()
                .any(|l| l == "POST /api/restart")
    });
}

#[gpui::test]
fn blanking_a_row_that_holds_tiers_is_refused_until_it_is_reset(cx: &mut TestAppContext) {
    let tiered = json!({
        "input": 0.8, "output": 4, "cache_read": 0.08, "cache_write": 1, "cache_write_1h": 1.6,
        "tiers": [{"above_tokens": 100000, "input": 0.5, "output": 2.5, "cache_read": 0.05,
                   "cache_write": 0.625, "cache_write_1h": 1.0}],
    });
    let (_turn, env) = setup(json!({"pricing": {"claude-haiku-5-5": tiered}}));
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    Store::open(&db).unwrap();
    let shell = open(cx, &db, tmp.path(), "settings/pricing");
    let row = "prefs-price-claude-haiku-5-5";
    shell.wait(cx, "the row", |s, cx| {
        s.has(cx, &format!("{row}-input"))
            && s.main.read_with(cx, |m, _| m.prefs().pricing().loaded())
    });
    assert!(shell.has(cx, &format!("{row}-tiers")));
    assert!(!shell.has(cx, &format!("{row}-error")));

    // Blanking every box by hand would drop the tiers silently: refused.
    for field in [
        "input",
        "output",
        "cache_read",
        "cache_write",
        "cache_write_1h",
    ] {
        shell.type_over(cx, &format!("{row}-{field}"), "");
    }
    shell.wait(cx, "the refusal", |s, cx| {
        s.has(cx, &format!("{row}-error"))
    });
    shell.click(cx, "prefs-pricing-save");
    cx.run_until_parked();
    assert_eq!(
        config_json(env)["pricing"]["claude-haiku-5-5"]["tiers"]
            .as_array()
            .map(Vec::len),
        Some(1)
    );

    // The row's reset is the deliberate way: the override, tiers and all, goes.
    shell.click(cx, &format!("{row}-clear"));
    shell.wait(cx, "no refusal", |s, cx| {
        !s.has(cx, &format!("{row}-error"))
    });
    shell.click(cx, "prefs-pricing-save");
    shell.wait(cx, "the row removed", |_, _| {
        config_json(env)["pricing"]
            .get("claude-haiku-5-5")
            .is_none()
    });
}

#[gpui::test]
fn text_typed_while_a_save_is_in_flight_survives_it(cx: &mut TestAppContext) {
    let (_turn, env) = setup(Value::Null);
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    Store::open(&db).unwrap();
    let (shell, data) = open_with(cx, &db, tmp.path(), "settings");
    shell.wait(cx, "the hooks", |s, cx| {
        s.has(cx, "prefs-hook-inbox-watcher")
            && s.main.read_with(cx, |m, _| m.prefs().hooks().loaded())
    });

    // Keep the data thread busy so the save, which runs on it, stays in flight.
    let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
    drop(data.call(move |_| {
        let _ = release_rx.recv();
        Ok(())
    }));
    shell.type_over(cx, "prefs-hook-queue-watcher", "echo saved");
    shell.click(cx, "prefs-hooks-save");
    shell.wait(cx, "the save in flight", |s, cx| {
        s.main.read_with(cx, |m, _| {
            *m.prefs().hooks().status() == naru_desktop::prefs::Save::Saving
        })
    });
    // Typed while it runs: another box, and a further edit of the saved one.
    shell.type_over(cx, "prefs-hook-inbox-watcher", "echo typed during");
    release_tx.send(()).unwrap();
    shell.wait(cx, "the save landed", |s, cx| {
        s.main.read_with(cx, |m, _| {
            *m.prefs().hooks().status() == naru_desktop::prefs::Save::Saved
        })
    });
    assert_eq!(config_json(env)["commands"]["queue-watcher"], "echo saved");
    assert!(config_json(env)["commands"].get("inbox-watcher").is_none());
    // The box typed during the save kept its text, and is still unsaved.
    let text = |action: &str| {
        shell
            .main
            .read_with(cx, |m, cx| m.prefs().hooks().text(action, cx))
    };
    assert_eq!(text("inbox-watcher").as_deref(), Some("echo typed during"));
    assert_eq!(text("queue-watcher").as_deref(), Some("echo saved"));
    assert!(
        shell
            .main
            .read_with(cx, |m, cx| m.prefs().hooks().dirty(cx))
    );
    shell.click(cx, "prefs-hooks-save");
    shell.wait(cx, "the second save", |_, _| {
        config_json(env)["commands"]["inbox-watcher"] == "echo typed during"
    });
}
