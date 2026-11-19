//! Headless (GPUI TestPlatform) checks of the live hub (task 2896): the
//! session and its turns, Start / End / Send through serve, and the mic
//! switch over a control socket. Serve and naru-audio are one stub on a
//! loopback port (HTTP for `/api/live*`, a WebSocket for `/v1/audio/live`);
//! no real serve, audio server or microphone is involved. Elements are found
//! by the ids `scripts/desktop-live-hub-live.sh` reads from the accessibility
//! tree.

use gpui::{
    AppContext as _, Bounds, Entity, Modifiers, Pixels, TestAppContext, VisualTestContext,
    WindowHandle,
};
use gpui_component::Root;
use naru::core::Store;
use naru_desktop::Main;
use naru_desktop::data::Data;
use naru_desktop::layout::Layout;
use naru_desktop::live::POLL;
use naru_desktop::serve::Serve;
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tungstenite::Message;

#[derive(Default)]
struct S {
    session: Option<i64>,
    turns: Vec<Value>,
    /// (method, target, body) of every HTTP request.
    requests: Vec<(String, String, String)>,
    mode: String,
    seq: u64,
    /// The start frame is answered only when this is false.
    hold_ready: bool,
    /// Whether a `mode` frame changes the mode (as naru-audio does).
    obey: bool,
    /// Every text frame a socket sent.
    frames: Vec<Value>,
    open_sockets: usize,
    sockets_ever: usize,
    /// How long an utterance POST takes to answer.
    utterance_ms: u64,
    /// An `error` event for the next socket loop to send.
    error: Option<(String, String)>,
    /// Bumped to drop every open socket.
    drop_gen: u64,
}

#[derive(Clone)]
struct Stub {
    base: String,
    s: Arc<Mutex<S>>,
}

impl Stub {
    fn start() -> Stub {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let s = Arc::new(Mutex::new(S {
            obey: true,
            ..S::default()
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

    fn requests(&self, method: &str, target: &str) -> Vec<String> {
        self.with(|s| {
            s.requests
                .iter()
                .filter(|(m, t, _)| m == method && t == target)
                .map(|(_, _, b)| b.clone())
                .collect()
        })
    }
}

fn serve_one(mut stream: TcpStream, s: Arc<Mutex<S>>) {
    let mut peeked = vec![0u8; 4096];
    let head = loop {
        let n = stream.peek(&mut peeked).unwrap_or(0);
        let text = String::from_utf8_lossy(&peeked[..n]).to_string();
        if n == 0 || text.contains("\r\n\r\n") {
            break text;
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    if head.to_ascii_lowercase().contains("upgrade: websocket") {
        return socket(stream, s);
    }
    // Headers, then as many body bytes as Content-Length names.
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
        s.requests
            .push((method.into(), target.into(), body.clone()));
        match (method, path) {
            ("GET", "/api/live") => {
                let after = target
                    .split_once("after=")
                    .and_then(|(_, a)| a.parse::<i64>().ok())
                    .unwrap_or(0);
                let turns: Vec<&Value> = s
                    .turns
                    .iter()
                    .filter(|t| t["id"].as_i64().unwrap() > after)
                    .collect();
                let session = s.session.map(|id| json!({"id": id, "status": "live"}));
                ("200 OK", json!({"session": session, "turns": turns}))
            }
            ("POST", "/api/live") => {
                s.session = Some(5);
                ("201 Created", json!({"id": 5, "status": "live"}))
            }
            ("DELETE", "/api/live") => {
                s.session = None;
                ("200 OK", json!({"ok": true}))
            }
            ("POST", "/api/live/utterance") => {
                let wait = s.utterance_ms;
                drop(s);
                std::thread::sleep(Duration::from_millis(wait));
                ("201 Created", json!({"id": 99}))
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

/// naru-audio's side of one control socket.
fn socket(stream: TcpStream, s: Arc<Mutex<S>>) {
    let Ok(mut ws) = tungstenite::accept(stream) else {
        return;
    };
    ws.get_ref()
        .set_read_timeout(Some(Duration::from_millis(30)))
        .unwrap();
    let born = {
        let mut s = s.lock().unwrap();
        s.open_sockets += 1;
        s.sockets_ever += 1;
        s.drop_gen
    };
    let (mut started, mut ready, mut sent_seq) = (false, false, 0u64);
    loop {
        let (gen_now, hold, mode, seq) = {
            let s = s.lock().unwrap();
            (s.drop_gen, s.hold_ready, s.mode.clone(), s.seq)
        };
        if gen_now != born {
            break;
        }
        if started && !hold && !ready {
            let ready_frame = json!({"type": "ready", "role": "control", "resumed": false});
            let _ = ws.send(Message::text(ready_frame.to_string()));
            ready = true;
            sent_seq = 0;
        }
        if let Some((code, message)) = s.lock().unwrap().error.take() {
            let event = json!({"type": "error", "code": code, "message": message, "fatal": true});
            let _ = ws.send(Message::text(event.to_string()));
        }
        if ready && seq != sent_seq {
            let state = json!({"type": "state", "mode": mode, "seq": seq});
            let _ = ws.send(Message::text(state.to_string()));
            sent_seq = seq;
        }
        match ws.read() {
            Ok(Message::Text(text)) => {
                let v: Value = serde_json::from_str(text.as_str()).unwrap();
                let mut s = s.lock().unwrap();
                s.frames.push(v.clone());
                match v["type"].as_str() {
                    Some("start") => {
                        started = true;
                        if s.seq == 0 {
                            s.mode = v["mode"].as_str().unwrap().to_string();
                            s.seq = 1;
                        }
                    }
                    Some("mode") if s.obey => {
                        s.mode = v["mode"].as_str().unwrap().to_string();
                        s.seq += 1;
                    }
                    _ => {}
                }
            }
            Ok(Message::Close(_)) => break,
            Ok(_) => {}
            Err(tungstenite::Error::Io(e))
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) => {}
            Err(_) => break,
        }
    }
    s.lock().unwrap().open_sockets -= 1;
}

struct Shell {
    window: WindowHandle<Root>,
    main: Entity<Main>,
}

fn open(cx: &mut TestAppContext, stub: &Stub, dir: &Path) -> Shell {
    cx.executor().allow_parking();
    let db = dir.join("naru.db");
    Store::open(&db).unwrap();
    let layout = dir.join("layout.json");
    Layout {
        screen: "live".into(),
        ..Layout::default()
    }
    .save(&layout)
    .unwrap();
    let base = stub.base.clone();
    let (window, main) = cx.update(|cx| {
        gpui_component::init(cx);
        let (window, main) =
            naru_desktop::open_main(cx, Data::open(db), layout).expect("open the main window");
        main.update(cx, |m, cx| m.attach_live(Serve::new(&base), cx));
        (window, main)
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
        let at = self
            .find(cx, id)
            .unwrap_or_else(|| panic!("no element {id}"))
            .center();
        self.visual(cx).simulate_click(at, Modifiers::none());
    }

    fn mic(&self, cx: &mut TestAppContext) -> String {
        self.main
            .read_with(cx, |m, _| m.live().mic().label().to_string())
    }

    fn session(&self, cx: &mut TestAppContext) -> Option<i64> {
        self.main.read_with(cx, |m, _| m.live().session_id())
    }
}

fn turn(id: i64, role: &str, text: &str) -> Value {
    json!({"id": id, "role": role, "text": text})
}

#[gpui::test]
fn the_session_and_its_turns_show_oldest_first_and_a_typed_line_goes_to_serve(
    cx: &mut TestAppContext,
) {
    let tmp = tempfile::tempdir().unwrap();
    let stub = Stub::start();
    stub.with(|s| {
        s.session = Some(5);
        s.turns = vec![turn(2, "naru", "hello there"), turn(1, "user", "hi")];
    });
    let shell = open(cx, &stub, tmp.path());
    shell.wait(cx, "the turns", |s, cx| {
        s.find(cx, "live-turn-1").is_some() && s.find(cx, "live-turn-2").is_some()
    });
    assert_eq!(shell.session(cx), Some(5));
    let ids: Vec<i64> = shell
        .main
        .read_with(cx, |m, _| m.live().turns().iter().map(|t| t.id).collect());
    assert_eq!(ids, [1, 2]);
    let (one, two) = (
        shell.find(cx, "live-turn-1").unwrap(),
        shell.find(cx, "live-turn-2").unwrap(),
    );
    assert!(one.origin.y < two.origin.y, "oldest first");
    assert!(shell.find(cx, "live-start").is_none());
    assert!(shell.find(cx, "live-error").is_none());

    shell.click(cx, "live-input");
    cx.simulate_input(shell.window.into(), "ship it");
    shell.click(cx, "live-send");
    shell.wait(cx, "the utterance", |_, _| {
        !stub.requests("POST", "/api/live/utterance").is_empty()
    });
    let body: Value =
        serde_json::from_str(&stub.requests("POST", "/api/live/utterance")[0]).unwrap();
    assert_eq!(
        body,
        json!({"text": "ship it"}),
        "no client id: serve would 409"
    );

    // A new turn arrives through the cursor poll that the send woke.
    stub.with(|s| s.turns.push(turn(3, "user", "ship it")));
    cx.executor()
        .advance_clock(POLL + Duration::from_millis(100));
    shell.wait(cx, "turn 3", |s, cx| s.find(cx, "live-turn-3").is_some());
    assert!(
        stub.with(|s| s.requests.iter().any(|(_, t, _)| t == "/api/live?after=2")),
        "the poll carries the turn cursor"
    );
}

#[gpui::test]
fn start_and_end_go_to_serve(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let stub = Stub::start();
    let shell = open(cx, &stub, tmp.path());
    shell.wait(cx, "no conversation", |s, cx| {
        s.find(cx, "live-start").is_some()
    });
    assert!(shell.find(cx, "live-end").is_none());
    assert!(shell.find(cx, "live-mic").is_none());

    shell.click(cx, "live-start");
    shell.wait(cx, "the session", |s, cx| {
        s.session(cx) == Some(5) && s.find(cx, "live-end").is_some()
    });
    assert!(shell.find(cx, "live-start").is_none());
    assert_eq!(stub.requests("POST", "/api/live"), ["{}"]);

    shell.click(cx, "live-end");
    shell.wait(cx, "the end", |s, cx| {
        s.session(cx).is_none() && s.find(cx, "live-start").is_some()
    });
    assert_eq!(stub.requests("DELETE", "/api/live").len(), 1);

    shell.main.update(cx, |m, _| {
        assert!(!m.toggle_mic(), "no session, no socket: nothing to toggle");
    });
    assert!(shell.find(cx, "live-error").is_none());
}

#[gpui::test]
fn an_unreachable_serve_is_shown_in_live_error(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let dead = {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        format!("http://{}", l.local_addr().unwrap())
    };
    let stub = Stub {
        base: dead,
        s: Arc::default(),
    };
    let shell = open(cx, &stub, tmp.path());
    shell.wait(cx, "the error", |s, cx| s.find(cx, "live-error").is_some());
    assert!(
        shell.find(cx, "live-start").is_none(),
        "no state loaded yet"
    );
}

#[gpui::test]
fn the_mic_switch_sends_intents_and_shows_only_the_servers_state(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let stub = Stub::start();
    stub.with(|s| {
        s.session = Some(5);
        s.hold_ready = true;
    });
    let shell = open(cx, &stub, tmp.path());
    // Until naru-audio's first `state` the switch reads "connecting".
    shell.wait(cx, "the socket", |_, _| stub.with(|s| !s.frames.is_empty()));
    shell.wait(cx, "the switch", |s, cx| s.find(cx, "live-mic").is_some());
    assert_eq!(shell.mic(cx), "connecting");
    assert!(shell.find(cx, "live-mic-indicator").is_some());
    shell.click(cx, "live-mic");
    assert!(
        !stub.with(|s| s.frames.iter().any(|f| f["type"] == "mode")),
        "a disabled switch sends nothing"
    );
    let start = stub.with(|s| s.frames[0].clone());
    assert_eq!(
        start,
        json!({"type":"start","role":"control","conversation":"5","mode":"live"})
    );

    stub.with(|s| s.hold_ready = false);
    shell.wait(cx, "the first state", |s, cx| s.mic(cx) == "live");

    // Obey nothing: the press goes out, the shown mode does not move.
    stub.with(|s| s.obey = false);
    shell.click(cx, "live-mic");
    shell.wait(cx, "the intent", |_, _| {
        stub.with(|s| s.frames.iter().any(|f| f["type"] == "mode"))
    });
    assert_eq!(
        stub.with(|s| s.frames.last().unwrap().clone()),
        json!({"type":"mode","mode":"muted"})
    );
    for _ in 0..5 {
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(40));
    }
    assert_eq!(shell.mic(cx), "live", "only the server's state moves it");

    // The server's state (seq 2) moves it; a stale one (seq 2 again) does not.
    stub.with(|s| {
        s.mode = "muted".into();
        s.seq = 2;
    });
    shell.wait(cx, "muted", |s, cx| s.mic(cx) == "muted");
    stub.with(|s| {
        s.mode = "live".into();
        s.seq = 2;
    });
    for _ in 0..5 {
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(40));
    }
    assert_eq!(shell.mic(cx), "muted");

    // The shortcut's path: toggle_mic asks for the other mode.
    stub.with(|s| {
        s.obey = true;
        s.frames.clear();
    });
    assert!(shell.main.update(cx, |m, _| m.toggle_mic()));
    shell.wait(cx, "live again", |s, cx| s.mic(cx) == "live");
    assert_eq!(
        stub.with(|s| s.frames.last().unwrap().clone()),
        json!({"type":"mode","mode":"live"})
    );
}

#[gpui::test]
fn a_dropped_socket_reconnects_and_ending_the_session_closes_it(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let stub = Stub::start();
    stub.with(|s| s.session = Some(5));
    let shell = open(cx, &stub, tmp.path());
    shell.wait(cx, "live", |s, cx| s.mic(cx) == "live");
    assert_eq!(stub.with(|s| s.open_sockets), 1);

    stub.with(|s| s.drop_gen += 1);
    shell.wait(cx, "connecting", |s, cx| {
        s.mic(cx) == "connecting" || stub.with(|s| s.sockets_ever) >= 2
    });
    shell.wait(cx, "the reconnect", |s, cx| {
        stub.with(|s| s.sockets_ever) == 2 && s.mic(cx) == "live"
    });

    // The session ends elsewhere: the next poll closes the socket.
    stub.with(|s| s.session = None);
    cx.executor()
        .advance_clock(POLL + Duration::from_millis(100));
    shell.wait(cx, "no link", |s, cx| {
        !s.main.read_with(cx, |m, _| m.live().has_link())
    });
    shell.wait(cx, "the socket to close", |_, _| {
        stub.with(|s| s.open_sockets) == 0
    });
    assert_eq!(shell.mic(cx), "connecting");
    assert!(shell.find(cx, "live-mic-indicator").is_none());
}

#[gpui::test]
fn a_second_send_waits_for_the_first_to_answer(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let stub = Stub::start();
    stub.with(|s| {
        s.session = Some(5);
        s.utterance_ms = 400;
    });
    let shell = open(cx, &stub, tmp.path());
    shell.wait(cx, "the input", |s, cx| s.find(cx, "live-send").is_some());
    shell.click(cx, "live-input");
    cx.simulate_input(shell.window.into(), "once");
    shell.click(cx, "live-send");
    shell.click(cx, "live-send");
    shell.wait(cx, "the answer", |s, cx| {
        stub.requests("POST", "/api/live/utterance").len() == 1
            && !s.main.read_with(cx, |m, _| m.live().sending())
    });
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(stub.requests("POST", "/api/live/utterance").len(), 1);
}

#[gpui::test]
fn an_error_from_naru_audio_shows_in_live_error_until_the_next_state(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let stub = Stub::start();
    stub.with(|s| {
        s.session = Some(5);
        s.hold_ready = true;
        s.error = Some(("invalid_request".into(), "no such conversation".into()));
    });
    let shell = open(cx, &stub, tmp.path());
    shell.wait(cx, "the error", |s, cx| s.find(cx, "live-error").is_some());
    let error = shell
        .main
        .read_with(cx, |m, _| m.live().error().map(str::to_string));
    assert_eq!(
        error.as_deref(),
        Some("invalid_request: no such conversation")
    );
    assert_eq!(shell.mic(cx), "connecting");
    stub.with(|s| s.hold_ready = false);
    shell.wait(cx, "a state", |s, cx| {
        s.mic(cx) == "live" && s.find(cx, "live-error").is_none()
    });
}
