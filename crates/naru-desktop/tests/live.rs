//! Headless (GPUI TestPlatform) checks of the live hub (task 2896): the
//! session and its turns, Start / End / Send through serve, and the mic
//! switch over a control socket. Serve and naru-audio are one stub on a
//! loopback port (HTTP for `/api/live*`, a WebSocket for `/v1/audio/live`);
//! no real serve, audio server or microphone is involved. Elements are found
//! by the ids `scripts/desktop-live-hub-live.sh` reads from the accessibility
//! tree.

mod common;

use base64::Engine as _;
use gpui::{
    AppContext as _, Bounds, Entity, Modifiers, Pixels, TestAppContext, VisualTestContext,
    WindowHandle,
};
use gpui_component::Root;
use naru::core::Store;
use naru_desktop::Main;
use naru_desktop::audio::{Io, IoFactory};
use naru_desktop::data::Data;
use naru_desktop::layout::Layout;
use naru_desktop::live::POLL;
use naru_desktop::serve::Serve;
use naru_desktop::whiteboard::{Surface, SurfaceFactory};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::rc::Rc;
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
    /// What a `speak` is answered with: "" (audio then final), "cancelled",
    /// "empty" (only a final, no audio), "error" (audio, then an error for it
    /// preceded by one for another speak).
    speak_mode: String,
    /// An `error` event for the next socket loop to send.
    error: Option<(String, String)>,
    /// The session's boards, bodiless.
    boards: Vec<Value>,
    /// What `GET /api/live/boards` answers (`None` = 404, as before the route).
    history: Option<Value>,
    /// Every binary frame a socket sent.
    binary: Vec<Vec<u8>>,
    /// The `speaker` the session reports.
    speaker: Option<String>,
    /// An `utterance` event for the next audio socket loop to send.
    utterance_out: Option<String>,
    /// Raw events for the next audio socket loop to send, in order.
    events_out: Vec<Value>,
    /// Bumped to drop every open socket.
    drop_gen: u64,
    /// The session's `ambient`.
    ambient: Option<bool>,
    /// An utterance POST is refused with a 409.
    utterance_fail: bool,
    /// What `GET /api/live/ambient/log` answers; `None` is serve's 503.
    ambient_log: Option<Value>,
    /// The driver's `context_tokens` and `agent_ended`, and the voice guard.
    context_tokens: Option<i64>,
    agent_ended: Option<String>,
    guard: bool,
    /// What `GET /api/live/boards/{id}/ink-state` answers, by board id.
    ink_state: std::collections::HashMap<i64, Value>,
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
    // A turn's picture: a 1x1 PNG, as serve's ink route hands one out.
    if method == "GET" && path.starts_with("/api/live/turns/") && path.ends_with("/ink") {
        s.lock()
            .unwrap()
            .requests
            .push((method.into(), target.into(), body.clone()));
        let _ = stream.write_all(
            format!(
                "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                PNG.len()
            )
            .as_bytes(),
        );
        let _ = stream.write_all(PNG);
        return;
    }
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
                let session = s
                    .session
                    .map(|id| json!({"id": id, "status": "live", "speaker": s.speaker, "ambient": s.ambient}));
                (
                    "200 OK",
                    json!({"session": session, "turns": turns, "boards": s.boards,
                        "context_tokens": s.context_tokens, "agent_ended": s.agent_ended}),
                )
            }
            ("GET", "/api/voice/guard") => ("200 OK", json!({"live": s.guard, "instance": "x"})),
            ("POST", "/api/live/restart") => {
                s.agent_ended = None;
                ("200 OK", json!({"id": 5, "status": "live"}))
            }
            ("POST", "/api/live") => {
                s.session = Some(5);
                ("201 Created", json!({"id": 5, "status": "live"}))
            }
            ("DELETE", "/api/live") => {
                s.session = None;
                ("200 OK", json!({"ok": true}))
            }
            ("GET", "/api/live/ambient/log") => match &s.ambient_log {
                Some(log) => ("200 OK", log.clone()),
                None => (
                    "503 Service Unavailable",
                    json!({"error": {"code": "unavailable", "message": "naru-audio is not running"}}),
                ),
            },
            ("GET", "/api/live/boards") => match &s.history {
                Some(page) => ("200 OK", page.clone()),
                None => (
                    "404 Not Found",
                    json!({"error": {"code": "not_found", "message": "no"}}),
                ),
            },
            ("POST", "/api/live/boards") => ("201 Created", json!({"id": 99})),
            ("GET", p) if p.starts_with("/api/live/boards/") && p.ends_with("/ink-state") => {
                let id: i64 = p.split('/').nth(4).unwrap().parse().unwrap();
                (
                    "200 OK",
                    json!({"state": s.ink_state.get(&id), "updated_at": null}),
                )
            }
            ("PUT", p) if p.starts_with("/api/live/boards/") && p.ends_with("/ink-state") => {
                ("200 OK", json!({"updated_at": "now"}))
            }
            ("POST", p) if p.starts_with("/api/live/boards/") && p.ends_with("/pin") => {
                ("200 OK", json!({}))
            }
            // A markdown board's body: plain text, as serve's render route.
            ("GET", p) if p.starts_with("/api/live/boards/") && p.ends_with("/render") => {
                let id = p.split('/').nth(4).unwrap_or_default();
                (
                    "200 OK",
                    json!(format!("# Heading {id}\n\n1. **bold** item")),
                )
            }
            ("POST", "/api/live/speaker" | "/api/live/leave") => ("200 OK", json!({})),
            ("POST", p) if p.starts_with("/api/live/turns/") => ("200 OK", json!({})),
            ("POST", "/api/live/utterance") => {
                let (wait, fail) = (s.utterance_ms, s.utterance_fail);
                drop(s);
                std::thread::sleep(Duration::from_millis(wait));
                if fail {
                    (
                        "409 Conflict",
                        json!({"error": {"code": "conflict", "message": "another client speaks"}}),
                    )
                } else {
                    ("201 Created", json!({"id": 99}))
                }
            }
            _ => (
                "404 Not Found",
                json!({"error": {"code": "not_found", "message": "no such route"}}),
            ),
        }
    };
    let body = match answer {
        Value::String(text) => text,
        answer => answer.to_string(),
    };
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
    let mut is_audio = false;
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
        if is_audio && let Some(text) = s.lock().unwrap().utterance_out.take() {
            let event = json!({"type": "utterance", "id": 0, "text": text});
            let _ = ws.send(Message::text(event.to_string()));
        }
        if is_audio {
            for event in std::mem::take(&mut s.lock().unwrap().events_out) {
                let _ = ws.send(Message::text(event.to_string()));
            }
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
            Ok(Message::Binary(bytes)) => s.lock().unwrap().binary.push(bytes.to_vec()),
            Ok(Message::Text(text)) => {
                let v: Value = serde_json::from_str(text.as_str()).unwrap();
                let mut replies = Vec::new();
                let mut s = s.lock().unwrap();
                s.frames.push(v.clone());
                match v["type"].as_str() {
                    Some("speak") => {
                        let id = v["id"].as_str().unwrap();
                        let pcm: Vec<u8> = (0..1600).flat_map(|_| 1000i16.to_le_bytes()).collect();
                        let data = base64::engine::general_purpose::STANDARD.encode(pcm);
                        let chunk = json!({"type":"speak_audio","id":id,"seq":0,"rate":16000,"final":false,"data":data});
                        let last = json!({"type":"speak_audio","id":id,"seq":1,"rate":16000,"final":true,"data":""});
                        match s.speak_mode.as_str() {
                            "cancelled" => replies.push(json!({"type":"speak_audio","id":id,"seq":0,"rate":16000,"final":true,"cancelled":true,"data":""})),
                            "empty" => replies.push(last),
                            "error" => {
                                replies.push(chunk);
                                replies.push(json!({"type":"error","code":"stale","message":"not this one","fatal":false,"id":"999"}));
                                replies.push(json!({"type":"error","code":"synth_failed","message":"boom","fatal":false,"id":id}));
                            }
                            _ => {
                                replies.push(chunk);
                                replies.push(last);
                            }
                        }
                    }
                    Some("start") => {
                        started = true;
                        is_audio = v["role"] == "audio";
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
                drop(s);
                for reply in replies {
                    let _ = ws.send(Message::text(reply.to_string()));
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
    open_on(cx, stub, dir, "live")
}

fn open_on(cx: &mut TestAppContext, stub: &Stub, dir: &Path, screen: &str) -> Shell {
    cx.executor().allow_parking();
    let db = dir.join("naru.db");
    Store::open(&db).unwrap();
    let layout = dir.join("layout.json");
    Layout {
        screen: screen.into(),
        ..Layout::default()
    }
    .save(&layout)
    .unwrap();
    let base = stub.base.clone();
    let (window, main) = cx.update(|cx| {
        gpui_component::init(cx);
        let (window, main) =
            common::open_main(cx, Data::open(db), layout).expect("open the main window");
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

/// A 1x1 PNG.
const PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0xf8, 0xcf, 0xc0, 0xf0,
    0x1f, 0x00, 0x05, 0x00, 0x01, 0xff, 0x89, 0x99, 0x3d, 0x1d, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

#[gpui::test]
fn turns_are_bubbles_on_their_sides_and_a_pasted_picture_shows_in_its_bubble(
    cx: &mut TestAppContext,
) {
    let tmp = tempfile::tempdir().unwrap();
    let stub = Stub::start();
    stub.with(|s| {
        s.session = Some(5);
        s.turns = vec![
            json!({"id": 1, "role": "user", "text": "look at this", "image_path": "/x/1.png"}),
            turn(2, "naru", "let me see"),
        ];
    });
    let shell = open(cx, &stub, tmp.path());
    shell.wait(cx, "the picture", |s, cx| {
        s.find(cx, "live-turn-image-1").is_some()
    });
    assert_eq!(stub.requests("GET", "/api/live/turns/1/ink").len(), 1);
    assert!(stub.requests("GET", "/api/live/turns/2/ink").is_empty());
    let (user, naru) = (
        shell.find(cx, "live-turn-1").unwrap(),
        shell.find(cx, "live-turn-2").unwrap(),
    );
    let picture = shell.find(cx, "live-turn-image-1").unwrap();
    assert!(
        picture.origin.y >= user.origin.y
            && picture.origin.y + picture.size.height <= user.origin.y + user.size.height,
        "the picture sits in the person's turn"
    );
    // The rows span the transcript; the bubbles sit at opposite sides.
    assert!(user.origin.x == naru.origin.x, "{user:?} {naru:?}");
    assert!(
        picture.origin.x > naru.origin.x + naru.size.width / 2.,
        "the person's bubble is on the right"
    );
    // No caption line repeats the last Naru turn under the transcript.
    assert!(shell.find(cx, "live-caption").is_none());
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
    let shell = open_audio(cx, &stub, tmp.path(), mem_io());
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
    shell.wait(cx, "joined", |s, cx| {
        s.main.read_with(cx, |m, _| m.live().joined())
    });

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

/// Audio devices in memory: 800 samples captured per call, playback is
/// instant, and what was played is the reference.
struct MemIo {
    played: u64,
    reference: Vec<i16>,
}

impl Io for MemIo {
    fn captured(&mut self) -> Vec<i16> {
        std::thread::sleep(Duration::from_millis(5));
        vec![7; 800]
    }
    fn play(&mut self, pcm: &[i16], _rate: u32) {
        self.played += pcm.len() as u64;
        self.reference.extend_from_slice(pcm);
    }
    fn played_reference(&mut self) -> Vec<i16> {
        std::mem::take(&mut self.reference)
    }
    fn queued(&self) -> usize {
        0
    }
    fn played_secs(&self) -> f64 {
        self.played as f64 / 16000.0
    }
    fn reset(&mut self) {
        self.played = 0;
    }
}

fn mem_io() -> IoFactory {
    Arc::new(|| {
        Ok(Box::new(MemIo {
            played: 0,
            reference: Vec::new(),
        }) as Box<dyn Io>)
    })
}

fn open_audio(cx: &mut TestAppContext, stub: &Stub, dir: &Path, io: IoFactory) -> Shell {
    let shell = open(cx, stub, dir);
    shell.main.update(cx, |m, _| m.set_audio_io(io));
    shell
}

fn audio_frames(stub: &Stub, kind: &str) -> Vec<Value> {
    stub.with(|s| {
        s.frames
            .iter()
            .filter(|f| f["type"] == kind)
            .cloned()
            .collect()
    })
}

#[gpui::test]
fn joining_streams_audio_posts_utterances_and_speaks_new_turns_with_captions(
    cx: &mut TestAppContext,
) {
    let tmp = tempfile::tempdir().unwrap();
    let stub = Stub::start();
    stub.with(|s| {
        s.session = Some(5);
        s.turns = vec![turn(1, "naru", "old history")];
    });
    let shell = open_audio(cx, &stub, tmp.path(), mem_io());
    shell.wait(cx, "the join button", |s, cx| {
        s.find(cx, "live-join").is_some()
            && s.main.read_with(cx, |m, _| m.live().turns().len()) == 1
    });
    assert!(!shell.main.read_with(cx, |m, _| m.live().joined()));
    shell.wait(cx, "the mic state", |s, cx| s.mic(cx) == "live");
    shell.click(cx, "live-join");
    shell.wait(cx, "joined", |s, cx| {
        s.main.read_with(cx, |m, _| m.live().joined())
    });

    // The claim, with a stable `desktop-` id.
    shell.wait(cx, "the claim", |_, _| {
        !stub.requests("POST", "/api/live/speaker").is_empty()
    });
    let claim: Value =
        serde_json::from_str(&stub.requests("POST", "/api/live/speaker")[0]).unwrap();
    let client = claim["client"].as_str().unwrap().to_string();
    assert!(client.starts_with("desktop-"), "{client}");
    assert_eq!(
        shell
            .main
            .read_with(cx, |m, _| m.live().client().map(str::to_string)),
        Some(client.clone())
    );

    // The audio socket: role audio, typed frames, the session's conversation.
    let start = stub
        .with(|s| s.frames.iter().find(|f| f["role"] == "audio").cloned())
        .expect("an audio start frame");
    assert_eq!(start["conversation"], "5");
    assert_eq!(start["typed_frames"], true);
    assert_eq!(start["rate"], 16000);
    shell.wait(cx, "mic frames", |_, _| {
        stub.with(|s| {
            s.binary
                .iter()
                .filter(|b| b[0] == 0x00 && b.len() == 3201)
                .count()
        }) >= 2
    });

    // What naru-audio heard is posted as the person's turn, once the
    // silence wait is over.
    stub.with(|s| s.utterance_out = Some("hello naru".into()));
    shell.wait(cx, "the utterance", |_, cx| {
        cx.executor().advance_clock(Duration::from_millis(500));
        !stub.requests("POST", "/api/live/utterance").is_empty()
    });
    assert_eq!(
        serde_json::from_str::<Value>(&stub.requests("POST", "/api/live/utterance")[0]).unwrap(),
        json!({"text": "hello naru"})
    );

    // A new turn is spoken and marked played; the history turn never is.
    stub.with(|s| s.turns.push(turn(2, "naru", "this is spoken aloud")));
    cx.executor()
        .advance_clock(POLL + Duration::from_millis(100));
    shell.wait(cx, "played", |_, _| {
        !stub.requests("POST", "/api/live/turns/2/played").is_empty()
    });
    let speaks = audio_frames(&stub, "speak");
    assert_eq!(speaks.len(), 1, "{speaks:?}");
    assert_eq!(speaks[0]["id"], "2");
    assert_eq!(speaks[0]["text"], "this is spoken aloud");
    let flags: Vec<bool> = audio_frames(&stub, "agent_speaking")
        .iter()
        .map(|f| f["value"].as_bool().unwrap())
        .collect();
    assert_eq!(flags, [true, false]);
    assert!(
        stub.with(|s| s.binary.iter().any(|b| b[0] == 0x01)),
        "the played audio goes back as the speaker reference"
    );
    shell.wait(cx, "the full caption", |s, cx| {
        s.main.read_with(cx, |m, _| {
            m.live().speaking().is_none()
                && m.live().caption().as_deref() == Some("this is spoken aloud")
        })
    });

    // Leaving gives the voice back and closes the audio socket.
    shell.click(cx, "live-join");
    shell.wait(cx, "left", |s, cx| {
        !s.main.read_with(cx, |m, _| m.live().joined())
            && !stub.requests("POST", "/api/live/leave").is_empty()
    });
    assert_eq!(
        serde_json::from_str::<Value>(&stub.requests("POST", "/api/live/leave")[0]).unwrap(),
        json!({"client": client})
    );
    shell.wait(cx, "the audio socket to close", |_, _| {
        stub.with(|s| s.open_sockets) == 1
    });
}

#[gpui::test]
fn a_pause_mid_thought_is_one_turn_and_an_open_segment_holds_the_send(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let stub = Stub::start();
    stub.with(|s| s.session = Some(5));
    let shell = open_audio(cx, &stub, tmp.path(), mem_io());
    shell.wait(cx, "the join button", |s, cx| {
        s.find(cx, "live-join").is_some()
    });
    shell.wait(cx, "the mic state", |s, cx| s.mic(cx) == "live");
    shell.click(cx, "live-join");
    shell.wait(cx, "joined", |s, cx| {
        s.main.read_with(cx, |m, _| m.live().joined())
    });
    let posts = || stub.requests("POST", "/api/live/utterance");

    // The first part lands, then the person starts talking again.
    push(
        &shell,
        &stub,
        cx,
        vec![
            json!({"type": "utterance", "id": 0, "text": "so I was thinking"}),
            json!({"type": "speech", "active": true, "at": 3.0}),
        ],
    );
    // A segment longer than the silence wait (and its grace) sends nothing.
    for _ in 0..4 {
        shell.wait(cx, "settled", |_, _| true);
        cx.executor().advance_clock(Duration::from_secs(2));
    }
    shell.wait(cx, "settled", |_, _| true);
    assert!(posts().is_empty(), "{:?}", posts());

    // The segment ends; while it is still being transcribed (longer than
    // the silence wait) nothing goes either.
    push(
        &shell,
        &stub,
        cx,
        vec![json!({"type": "speech", "active": false, "at": 11.0})],
    );
    for _ in 0..3 {
        cx.executor().advance_clock(Duration::from_secs(2));
        shell.wait(cx, "settled", |_, _| true);
    }
    assert!(posts().is_empty(), "{:?}", posts());

    // Its words arrive: one turn, after the wait.
    push(
        &shell,
        &stub,
        cx,
        vec![json!({"type": "utterance", "id": 1, "text": "about lunch."})],
    );
    assert!(posts().is_empty(), "nothing before the wait: {:?}", posts());
    shell.wait(cx, "the turn", |_, cx| {
        cx.executor().advance_clock(Duration::from_millis(500));
        !posts().is_empty()
    });
    assert_eq!(posts().len(), 1);
    assert_eq!(
        serde_json::from_str::<Value>(&posts()[0]).unwrap(),
        json!({"text": "so I was thinking about lunch."})
    );

    // A segment the daemon drops (a clearing partial) holds nothing up:
    // the held reply goes after the ordinary wait, not the 10 s fallback.
    push(
        &shell,
        &stub,
        cx,
        vec![
            json!({"type": "utterance", "id": 2, "text": "yes"}),
            json!({"type": "speech", "active": true, "at": 20.0}),
            json!({"type": "speech", "active": false, "at": 20.5}),
            json!({"type": "partial", "segment": 9, "text": ""}),
        ],
    );
    for _ in 0..6 {
        cx.executor().advance_clock(Duration::from_millis(500));
        shell.wait(cx, "settled", |_, _| true);
    }
    assert_eq!(posts().len(), 2, "{:?}", posts());
    assert_eq!(
        serde_json::from_str::<Value>(&posts()[1]).unwrap(),
        json!({"text": "yes"})
    );
}

/// Sends `events` on the audio socket and lets the app take them in (they
/// come over a real socket thread).
fn push(shell: &Shell, stub: &Stub, cx: &mut TestAppContext, events: Vec<Value>) {
    stub.with(|s| s.events_out = events);
    shell.wait(cx, "the events sent", |_, _| {
        stub.with(|s| s.events_out.is_empty())
    });
    std::thread::sleep(Duration::from_millis(200));
    shell.wait(cx, "settled", |_, _| true);
}

#[gpui::test]
fn a_device_that_cannot_be_opened_shows_an_error_and_opens_nothing(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let stub = Stub::start();
    stub.with(|s| s.session = Some(5));
    let refuse: IoFactory = Arc::new(|| Err("no input device named \"BlackHole 2ch\"".to_string()));
    let shell = open_audio(cx, &stub, tmp.path(), refuse);
    shell.wait(cx, "the join button", |s, cx| {
        s.find(cx, "live-join").is_some()
    });
    shell.wait(cx, "the mic state", |s, cx| s.mic(cx) == "live");
    shell.click(cx, "live-join");
    shell.wait(cx, "the error", |s, cx| s.find(cx, "live-error").is_some());
    let error = shell
        .main
        .read_with(cx, |m, _| m.live().error().map(str::to_string));
    assert_eq!(
        error.as_deref(),
        Some("no input device named \"BlackHole 2ch\"")
    );
    assert!(!shell.main.read_with(cx, |m, _| m.live().joined()));
    std::thread::sleep(Duration::from_millis(200));
    assert!(
        stub.with(|s| s.frames.iter().all(|f| f["role"] != "audio")),
        "no audio socket was dialled"
    );
    assert!(stub.requests("POST", "/api/live/speaker").is_empty());
    // A failed join leaves nothing claimed: the voice is given back.
    shell.wait(cx, "the leave", |_, _| {
        !stub.requests("POST", "/api/live/leave").is_empty()
    });
}

#[gpui::test]
fn the_claim_is_sent_again_while_serve_names_this_client(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let stub = Stub::start();
    stub.with(|s| s.session = Some(5));
    let shell = open_audio(cx, &stub, tmp.path(), mem_io());
    shell.wait(cx, "the join button", |s, cx| {
        s.find(cx, "live-join").is_some()
    });
    shell.wait(cx, "the mic state", |s, cx| s.mic(cx) == "live");
    shell.click(cx, "live-join");
    shell.wait(cx, "the first claim", |_, _| {
        stub.requests("POST", "/api/live/speaker").len() == 1
    });
    let client = shell
        .main
        .read_with(cx, |m, _| m.live().client().unwrap().to_string());
    // Held by someone else: nothing is re-sent, however many polls pass.
    stub.with(|s| s.speaker = Some("desktop-other".into()));
    for _ in 0..3 {
        cx.executor()
            .advance_clock(POLL + Duration::from_millis(100));
        shell.wait(cx, "a poll", |_, _| true);
    }
    assert_eq!(stub.requests("POST", "/api/live/speaker").len(), 1);
    // Held by this client: re-sent once the last claim is SPEAKER_REFRESH old.
    stub.with(|s| s.speaker = Some(client));
    let deadline = Instant::now() + Duration::from_secs(10);
    while stub.requests("POST", "/api/live/speaker").len() < 2 {
        assert!(Instant::now() < deadline, "the claim was never refreshed");
        cx.executor()
            .advance_clock(POLL + Duration::from_millis(100));
        shell.wait(cx, "a poll", |_, _| true);
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// Joins on a stub in `speak_mode`.
fn joined(cx: &mut TestAppContext, stub: &Stub, dir: &Path, mode: &str) -> Shell {
    stub.with(|s| {
        s.session = Some(5);
        s.speak_mode = mode.into();
    });
    let shell = open_audio(cx, stub, dir, mem_io());
    shell.wait(cx, "the mic state", |s, cx| {
        s.mic(cx) == "live" && s.find(cx, "live-join").is_some()
    });
    shell.click(cx, "live-join");
    shell.wait(cx, "joined", |s, cx| {
        s.main.read_with(cx, |m, _| m.live().joined())
    });
    shell
}

/// Adds Naru turn `id` and waits for the app to ask for it to be spoken.
fn say(cx: &mut TestAppContext, shell: &Shell, stub: &Stub, id: i64) {
    stub.with(|s| s.turns.push(turn(id, "naru", &format!("turn number {id}"))));
    cx.executor()
        .advance_clock(POLL + Duration::from_millis(100));
    shell.wait(cx, "the speak", |_, _| {
        audio_frames(stub, "speak")
            .iter()
            .any(|f| f["id"].as_str().and_then(|s| s.parse::<i64>().ok()) == Some(id))
    });
}

fn played(stub: &Stub, id: i64) -> bool {
    !stub
        .requests("POST", &format!("/api/live/turns/{id}/played"))
        .is_empty()
}

fn idle(shell: &Shell, cx: &mut TestAppContext) {
    shell.wait(cx, "the queue to move on", |s, cx| {
        s.main.read_with(cx, |m, _| m.live().speaking().is_none())
    });
}

#[gpui::test]
fn a_cancelled_speak_is_not_played_and_the_next_turn_is_still_spoken(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let stub = Stub::start();
    let shell = joined(cx, &stub, tmp.path(), "cancelled");
    say(cx, &shell, &stub, 2);
    idle(&shell, cx);
    assert!(!played(&stub, 2));
    stub.with(|s| s.speak_mode = String::new());
    say(cx, &shell, &stub, 3);
    shell.wait(cx, "turn 3 played", |_, _| played(&stub, 3));
    assert!(!played(&stub, 2));
}

#[gpui::test]
fn an_error_for_the_current_speak_releases_the_mic_and_a_stale_one_is_ignored(
    cx: &mut TestAppContext,
) {
    let tmp = tempfile::tempdir().unwrap();
    let stub = Stub::start();
    let shell = joined(cx, &stub, tmp.path(), "error");
    say(cx, &shell, &stub, 2);
    shell.wait(cx, "the error", |s, cx| s.find(cx, "live-error").is_some());
    let error = shell
        .main
        .read_with(cx, |m, _| m.live().error().map(str::to_string));
    assert_eq!(
        error.as_deref(),
        Some("synth_failed: boom"),
        "the id-999 error is ignored"
    );
    // `agent_speaking: true` shut the mic; the error opens it again.
    shell.wait(cx, "agent_speaking false", |_, _| {
        audio_frames(&stub, "agent_speaking")
            .iter()
            .map(|f| f["value"].as_bool().unwrap())
            .collect::<Vec<_>>()
            == [true, false]
    });
    assert!(!played(&stub, 2));
    idle(&shell, cx);
}

#[gpui::test]
fn a_speak_with_no_audio_finishes_and_is_marked_played(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let stub = Stub::start();
    let shell = joined(cx, &stub, tmp.path(), "empty");
    say(cx, &shell, &stub, 2);
    shell.wait(cx, "turn 2 marked played", |_, _| played(&stub, 2));
    idle(&shell, cx);
}

#[gpui::test]
fn the_press_that_starts_a_session_also_joins_it(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let stub = Stub::start();
    let shell = open_audio(cx, &stub, tmp.path(), mem_io());
    shell.wait(cx, "no conversation", |s, cx| {
        s.find(cx, "live-start").is_some()
    });
    shell.click(cx, "live-start");
    shell.wait(cx, "joined by the one press", |s, cx| {
        s.session(cx) == Some(5) && s.main.read_with(cx, |m, _| m.live().joined())
    });
    assert_eq!(stub.requests("POST", "/api/live"), ["{}"]);
    assert!(!audio_frames(&stub, "start").is_empty());
}

#[gpui::test]
fn joining_waits_for_naru_audios_mode_rather_than_guess(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let stub = Stub::start();
    stub.with(|s| {
        s.session = Some(5);
        s.hold_ready = true; // the control socket never reports a state
    });
    let shell = open_audio(cx, &stub, tmp.path(), mem_io());
    shell.wait(cx, "the join button", |s, cx| {
        s.find(cx, "live-join").is_some()
    });
    shell.click(cx, "live-join");
    shell.wait(cx, "the error", |s, cx| s.find(cx, "live-error").is_some());
    std::thread::sleep(Duration::from_millis(150));
    assert!(stub.with(|s| s.frames.iter().all(|f| f["role"] != "audio")));
    assert!(!shell.main.read_with(cx, |m, _| m.live().joined()));
}

/// A web view that only records what it is told.
#[derive(Default)]
struct Rec {
    made: usize,
    attempts: usize,
    /// How many loads still fail.
    refuse: usize,
    loads: Vec<String>,
    visible: Vec<bool>,
}

struct Recorder(Rc<RefCell<Rec>>);

impl Surface for Recorder {
    fn load(&mut self, url: &str, _: &mut gpui::App) -> Result<(), String> {
        let mut rec = self.0.borrow_mut();
        rec.attempts += 1;
        if rec.refuse > 0 {
            rec.refuse -= 1;
            return Err("refused".into());
        }
        rec.loads.push(url.to_string());
        Ok(())
    }
    fn set_visible(&mut self, visible: bool, _: &mut gpui::App) {
        self.0.borrow_mut().visible.push(visible);
    }
    fn element(&self) -> Option<gpui::AnyElement> {
        None
    }
}

fn recorder(cx: &mut TestAppContext, shell: &Shell) -> Rc<RefCell<Rec>> {
    let rec = Rc::new(RefCell::new(Rec::default()));
    let made = rec.clone();
    let factory: SurfaceFactory = Rc::new(move |_, _| {
        made.borrow_mut().made += 1;
        Ok(Box::new(Recorder(made.clone())) as Box<dyn Surface>)
    });
    shell.main.update(cx, |m, _| m.set_board_surface(factory));
    rec
}

fn board(id: i64, kind: &str, title: &str) -> Value {
    json!({"id": id, "session_id": 5, "kind": kind, "title": title, "created_at": "now", "pinned_at": null})
}

fn board_label(shell: &Shell, cx: &mut TestAppContext) -> String {
    shell.main.read_with(cx, |m, _| m.live().board_label())
}

#[gpui::test]
fn the_whiteboard_follows_pushes_steps_and_loads_the_render_route(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let stub = Stub::start();
    stub.with(|s| {
        s.session = Some(5);
        s.boards = vec![board(3, "markdown", "Notes"), board(8, "html", "Plan")];
    });
    let shell = open(cx, &stub, tmp.path());
    let rec = recorder(cx, &shell);
    shell.wait(cx, "the label", |s, cx| board_label(s, cx) == "2/2: Plan");
    assert!(shell.find(cx, "live-board").is_some());
    assert!(shell.find(cx, "live-board-web").is_some());
    shell.wait(cx, "the web view", |_, _| rec.borrow().made == 1);
    assert_eq!(
        rec.borrow().loads.last().unwrap(),
        &format!("{}/api/live/boards/8/render", stub.base)
    );
    assert_eq!(rec.borrow().visible.last(), Some(&true));

    // Step back, then to the end (which does not wrap).
    // A markdown board is drawn natively from the render route's text: the
    // web view is hidden, not pointed at it.
    shell.click(cx, "live-board-prev");
    shell.wait(cx, "board 1", |s, cx| board_label(s, cx) == "1/2: Notes");
    shell.wait(cx, "the markdown", |s, cx| {
        s.find(cx, "live-board-markdown").is_some()
    });
    assert_eq!(stub.requests("GET", "/api/live/boards/3/render").len(), 1);
    assert_eq!(rec.borrow().visible.last(), Some(&false));
    assert_eq!(rec.borrow().loads.len(), 1, "no load for a markdown board");
    shell.click(cx, "live-board-prev");
    shell.wait(cx, "no wrap", |s, cx| board_label(s, cx) == "1/2: Notes");
    shell.click(cx, "live-board-next");
    shell.wait(cx, "board 2", |s, cx| board_label(s, cx) == "2/2: Plan");
    shell.click(cx, "live-board-prev");
    shell.wait(cx, "board 1 again", |s, cx| {
        board_label(s, cx) == "1/2: Notes"
    });

    // A push replaces what is showing, even from a step back.
    stub.with(|s| s.boards.push(board(12, "html", "Fresh")));
    cx.executor()
        .advance_clock(POLL + Duration::from_millis(100));
    shell.wait(cx, "the new board", |s, cx| {
        board_label(s, cx) == "3/3: Fresh"
    });
    shell.wait(cx, "its load", |_, _| {
        rec.borrow()
            .loads
            .last()
            .unwrap()
            .ends_with("/api/live/boards/12/render")
    });

    // The session ends: no board, the view is hidden.
    stub.with(|s| {
        s.session = None;
        s.boards.clear();
    });
    cx.executor()
        .advance_clock(POLL + Duration::from_millis(100));
    shell.wait(cx, "no board", |s, cx| board_label(s, cx) == "No board");
    shell.wait(cx, "hidden", |_, _| {
        rec.borrow().visible.last() == Some(&false)
    });
    // Back to the html board after the markdown one: no second web view, and
    // the markdown body was read once however often it showed.
    assert_eq!(rec.borrow().made, 1);
    assert_eq!(stub.requests("GET", "/api/live/boards/3/render").len(), 1);
}

#[gpui::test]
fn the_web_view_is_hidden_off_the_live_screen(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let stub = Stub::start();
    stub.with(|s| {
        s.session = Some(5);
        s.boards = vec![board(3, "html", "Notes")];
    });
    let shell = open(cx, &stub, tmp.path());
    let rec = recorder(cx, &shell);
    shell.wait(cx, "shown", |_, _| {
        rec.borrow().visible.last() == Some(&true)
    });

    shell.click(cx, "nav-inbox");
    shell.wait(cx, "hidden on the inbox", |_, _| {
        rec.borrow().visible.last() == Some(&false)
    });
    shell.click(cx, "nav-live");
    shell.wait(cx, "shown again", |_, _| {
        rec.borrow().visible.last() == Some(&true)
    });
    assert_eq!(rec.borrow().made, 1, "one web view, reused");

    // Without a surface factory (the headless default) nothing is made.
    let plain = Stub::start();
    plain.with(|s| {
        s.session = Some(5);
        s.boards = vec![board(3, "markdown", "Notes")];
    });
    let tmp2 = tempfile::tempdir().unwrap();
    let other = open(cx, &plain, tmp2.path());
    other.wait(cx, "the label", |s, cx| board_label(s, cx) == "1/1: Notes");
    assert!(
        !other
            .main
            .read_with(cx, |m, _| m.live().board_web_visible())
    );
}

#[gpui::test]
fn a_load_the_web_view_refuses_is_reported_and_retried(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let stub = Stub::start();
    stub.with(|s| {
        s.session = Some(5);
        s.boards = vec![board(3, "html", "Notes")];
    });
    let shell = open(cx, &stub, tmp.path());
    let rec = recorder(cx, &shell);
    rec.borrow_mut().refuse = usize::MAX;
    let error = |s: &Shell, cx: &mut TestAppContext| {
        s.main
            .read_with(cx, |m, _| m.live().error().map(str::to_string))
    };
    shell.wait(cx, "the error", |s, cx| {
        error(s, cx).is_some_and(|e| e.contains("could not load"))
    });
    assert!(
        rec.borrow().loads.is_empty(),
        "a refused load is not recorded as loaded"
    );
    // Every render asks again; once the view accepts, it is loaded.
    rec.borrow_mut().refuse = 0;
    shell.wait(cx, "the load", |_, _| rec.borrow().loads.len() == 1);
    shell.wait(cx, "the error to clear", |s, cx| error(s, cx).is_none());
    assert!(rec.borrow().attempts >= 2);
}

fn pinned_board(id: i64, kind: &str, title: &str) -> Value {
    json!({"id": id, "session_id": 1, "kind": kind, "title": title, "created_at": "then", "pinned_at": "then"})
}

#[gpui::test]
fn the_whiteboard_steps_through_the_history_and_pins_like_the_web(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let stub = Stub::start();
    stub.with(|s| {
        s.session = Some(5);
        s.boards = vec![board(8, "html", "Plan")];
        // Another session's board, a pinned old one, and more below.
        s.history = Some(json!({
            "boards": [board(8, "html", "Plan"), board(6, "html", "Earlier")],
            "pinned": [pinned_board(2, "html", "Kept")],
            "has_more": true,
        }));
    });
    let shell = open(cx, &stub, tmp.path());
    shell.wait(cx, "the merged history", |s, cx| {
        board_label(s, cx) == "3/3: Plan"
    });
    // The poll's newest is what shows; the steps, more, pin, new, zoom and
    // fill are all there.
    for id in [
        "live-board-prev",
        "live-board-next",
        "live-board-more",
        "live-board-pin",
        "live-board-new",
        "live-board-zoom-out",
        "live-board-zoom-reset",
        "live-board-zoom-in",
        "live-board-maximize",
    ] {
        assert!(shell.find(cx, id).is_some(), "{id}");
    }
    // "more" asks below the oldest loaded board (not the pinned one).
    stub.with(|s| {
        s.history = Some(json!({
            "boards": [board(4, "html", "Oldest")],
            "pinned": [pinned_board(2, "html", "Kept")],
            "has_more": false,
        }))
    });
    shell.click(cx, "live-board-more");
    shell.wait(cx, "the older page", |s, cx| {
        board_label(s, cx) == "4/4: Plan"
    });
    assert!(stub.with(|s| {
        s.requests
            .iter()
            .any(|(m, t, _)| m == "GET" && t == "/api/live/boards?limit=10&before=6")
    }));
    shell.wait(cx, "more to go", |s, cx| {
        s.find(cx, "live-board-more").is_none()
    });
    // Pinning posts the flip for the board showing.
    shell.click(cx, "live-board-pin");
    shell.wait(cx, "the pin", |_, _| {
        stub.requests("POST", "/api/live/boards/8/pin") == [r#"{"pinned":true}"#]
    });
    // New board posts to the conversation.
    shell.click(cx, "live-board-new");
    shell.wait(cx, "the new board", |_, _| {
        stub.requests("POST", "/api/live/boards").len() == 1
    });
    // The session ends: the history still shows (as on the web), with no
    // new-board button.
    stub.with(|s| {
        s.session = None;
        s.boards.clear();
    });
    cx.executor()
        .advance_clock(POLL + Duration::from_millis(100));
    shell.wait(cx, "no new-board button", |s, cx| {
        s.find(cx, "live-board-new").is_none()
    });
    assert!(shell.find(cx, "live-board-markdown").is_none());
    assert_ne!(board_label(&shell, cx), "No board");
}

#[gpui::test]
fn the_whiteboard_zooms_resets_per_board_and_fills_the_screen(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let stub = Stub::start();
    stub.with(|s| {
        s.session = Some(5);
        s.boards = vec![board(3, "markdown", "Notes"), board(8, "html", "Plan")];
    });
    let shell = open(cx, &stub, tmp.path());
    let rec = recorder(cx, &shell);
    let zoom =
        |s: &Shell, cx: &mut TestAppContext| s.main.read_with(cx, |m, _| m.live().board_zoom());
    shell.wait(cx, "the label", |s, cx| board_label(s, cx) == "2/2: Plan");
    shell.click(cx, "live-board-zoom-in");
    shell.wait(cx, "125%", |s, cx| zoom(s, cx) == 1.25);
    shell.click(cx, "live-board-zoom-in");
    shell.wait(cx, "156%", |s, cx| zoom(s, cx) == 1.5625);
    shell.click(cx, "live-board-zoom-out");
    shell.click(cx, "live-board-zoom-out");
    shell.click(cx, "live-board-zoom-out");
    shell.wait(cx, "80%", |s, cx| zoom(s, cx) == 0.8);
    shell.click(cx, "live-board-zoom-reset");
    shell.wait(cx, "100%", |s, cx| zoom(s, cx) == 1.0);
    // Another board on screen starts at 100%.
    shell.click(cx, "live-board-zoom-in");
    shell.wait(cx, "125% again", |s, cx| zoom(s, cx) == 1.25);
    shell.click(cx, "live-board-prev");
    shell.wait(cx, "reset by the step", |s, cx| {
        board_label(s, cx) == "1/2: Notes" && zoom(s, cx) == 1.0
    });
    // Fill: the conversation leaves, the board stays; again restores.
    assert!(shell.find(cx, "live-input").is_some());
    shell.click(cx, "live-board-maximize");
    shell.wait(cx, "filled", |s, cx| s.find(cx, "live-input").is_none());
    assert!(shell.find(cx, "live-board-markdown").is_some());
    shell.click(cx, "live-board-maximize");
    shell.wait(cx, "restored", |s, cx| s.find(cx, "live-input").is_some());
    let _ = rec;
}

// ---- the pen (task 2984) ----

fn press(at: gpui::Point<Pixels>) -> gpui::MouseDownEvent {
    gpui::MouseDownEvent {
        button: gpui::MouseButton::Left,
        position: at,
        modifiers: Modifiers::none(),
        click_count: 1,
        first_mouse: false,
    }
}

/// One left-drag across the board's ink overlay, at `row` (0..1) of its height.
fn draw(shell: &Shell, cx: &mut TestAppContext, row: f32) {
    let b = shell.find(cx, "live-board-ink").expect("the ink overlay");
    let y = b.origin.y + b.size.height * row;
    let x0 = b.origin.x + b.size.width * 0.2;
    let mut visual = shell.visual(cx);
    visual.simulate_event(press(gpui::point(x0, y)));
    for i in 1..=4 {
        visual.simulate_event(gpui::MouseMoveEvent {
            position: gpui::point(x0 + gpui::px(20. * i as f32), y + gpui::px(5. * i as f32)),
            pressed_button: Some(gpui::MouseButton::Left),
            modifiers: Modifiers::none(),
        });
    }
    visual.simulate_event(gpui::MouseUpEvent {
        button: gpui::MouseButton::Left,
        position: gpui::point(x0 + gpui::px(80.), y + gpui::px(20.)),
        modifiers: Modifiers::none(),
        click_count: 1,
    });
}

fn md_board_open(cx: &mut TestAppContext, stub: &Stub, dir: &Path) -> Shell {
    stub.with(|s| {
        s.session = Some(5);
        s.boards = vec![board(3, "markdown", "Notes")];
    });
    let shell = open(cx, stub, dir);
    shell.wait(cx, "the board", |s, cx| board_label(s, cx) == "1/1: Notes");
    shell.wait(cx, "the pen", |s, cx| {
        s.find(cx, "live-board-pen").is_some()
    });
    settled(&shell, cx, stub, 3);
    shell
}

/// The board's saved ink was asked for and answered (a save before that is
/// dropped, as the app does).
fn settled(shell: &Shell, cx: &mut TestAppContext, stub: &Stub, id: i64) {
    let path = format!("/api/live/boards/{id}/ink-state");
    shell.wait(cx, "the ink restore", |_, _| {
        !stub.requests("GET", &path).is_empty()
    });
    for _ in 0..5 {
        shell.wait(cx, "settle", |_, _| true);
        std::thread::sleep(Duration::from_millis(30));
    }
}

/// The last ink saved for board `id`, once the 500 ms debounce has passed
/// and `done` holds of it.
fn saved(
    shell: &Shell,
    cx: &mut TestAppContext,
    stub: &Stub,
    id: i64,
    what: &str,
    done: impl Fn(&Value) -> bool,
) -> Value {
    let path = format!("/api/live/boards/{id}/ink-state");
    let last = |stub: &Stub| {
        stub.requests("PUT", &path)
            .last()
            .map(|b| serde_json::from_str::<Value>(b).unwrap())
    };
    shell.wait(cx, what, |_, cx| {
        cx.executor().advance_clock(Duration::from_millis(600));
        last(stub).is_some_and(|v| done(&v))
    });
    last(stub).unwrap()
}

fn pen_on(shell: &Shell, cx: &mut TestAppContext) {
    shell.click(cx, "live-board-pen");
    shell.wait(cx, "the overlay", |s, cx| {
        s.find(cx, "live-board-ink").is_some() && s.find(cx, "live-board-undo").is_some()
    });
}

#[gpui::test]
fn a_drag_with_the_pen_draws_undo_and_clear_take_it_back(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let stub = Stub::start();
    let shell = md_board_open(cx, &stub, tmp.path());
    // Pen up: no undo or clear, and the overlay is there (it holds no ink).
    assert!(shell.find(cx, "live-board-undo").is_none());
    assert!(shell.find(cx, "live-board-clear").is_none());
    pen_on(&shell, cx);
    assert!(shell.find(cx, "live-board-clear").is_some());

    draw(&shell, cx, 0.2);
    let v = saved(&shell, cx, &stub, 3, "one stroke", |v| {
        v["strokes"].as_array().is_some_and(|s| s.len() == 1)
    });
    assert_eq!(v["v"], 1);
    assert_eq!(v["dirty"], true, "new ink is unsent");
    assert_eq!(v["images"], json!([]));
    shell.click(cx, "live-board-undo");
    saved(&shell, cx, &stub, 3, "undone", |v| {
        v["strokes"].as_array().is_some_and(|s| s.is_empty())
    });

    draw(&shell, cx, 0.2);
    draw(&shell, cx, 0.5);
    saved(&shell, cx, &stub, 3, "two strokes", |v| {
        v["strokes"].as_array().is_some_and(|s| s.len() == 2)
    });
    shell.click(cx, "live-board-clear");
    saved(&shell, cx, &stub, 3, "cleared", |v| {
        v["strokes"].as_array().is_some_and(|s| s.is_empty())
    });

    // Pen down again: the tools go, the ink overlay stays.
    shell.click(cx, "live-board-pen");
    shell.wait(cx, "no tools", |s, cx| {
        s.find(cx, "live-board-undo").is_none() && s.find(cx, "live-board-clear").is_none()
    });
    assert!(shell.find(cx, "live-board-ink").is_some());
    // A drag with the pen up draws nothing.
    let before = stub.requests("PUT", "/api/live/boards/3/ink-state").len();
    draw(&shell, cx, 0.3);
    cx.executor().advance_clock(Duration::from_millis(700));
    shell.wait(cx, "settle", |_, _| true);
    assert_eq!(
        stub.requests("PUT", "/api/live/boards/3/ink-state").len(),
        before
    );
}

#[gpui::test]
fn a_saved_ink_state_is_restored_and_drawing_adds_to_it(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let stub = Stub::start();
    stub.with(|s| {
        s.ink_state.insert(
            3,
            json!({"v": 1, "strokes": [[{"x": 10.0, "y": 10.0}, {"x": 50.0, "y": 40.0}]],
                   "images": [], "dirty": false}),
        );
    });
    let shell = md_board_open(cx, &stub, tmp.path());
    pen_on(&shell, cx);
    draw(&shell, cx, 0.4);
    // Two strokes: the saved one and the new one, so the saved one was read.
    let v = saved(&shell, cx, &stub, 3, "two strokes", |v| {
        v["strokes"].as_array().is_some_and(|s| s.len() == 2)
    });
    assert_eq!(v["strokes"][0][0], json!({"x": 10.0, "y": 10.0}));
    assert_eq!(v["dirty"], true);
    // Undo twice walks back through the new then the saved stroke.
    shell.click(cx, "live-board-undo");
    shell.click(cx, "live-board-undo");
    saved(&shell, cx, &stub, 3, "none left", |v| {
        v["strokes"].as_array().is_some_and(|s| s.is_empty())
    });
}

#[gpui::test]
fn a_typed_turn_carries_new_ink_and_marks_it_sent(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let stub = Stub::start();
    let shell = md_board_open(cx, &stub, tmp.path());
    pen_on(&shell, cx);
    draw(&shell, cx, 0.3);
    saved(&shell, cx, &stub, 3, "unsent save", |v| {
        v["dirty"] == true && v["strokes"].as_array().is_some_and(|s| s.len() == 1)
    });
    let puts = stub.requests("PUT", "/api/live/boards/3/ink-state").len();

    shell.click(cx, "live-input");
    cx.simulate_input(shell.window.into(), "look at this");
    shell.click(cx, "live-send");
    shell.wait(cx, "the utterance", |_, _| {
        !stub.requests("POST", "/api/live/utterance").is_empty()
    });
    let body: Value =
        serde_json::from_str(&stub.requests("POST", "/api/live/utterance")[0]).unwrap();
    assert_eq!(body["text"], "look at this");
    assert_eq!(body["ink"]["board_id"], 3, "{body}");
    let png = base64::engine::general_purpose::STANDARD
        .decode(body["ink"]["png_base64"].as_str().expect("a png"))
        .unwrap();
    assert!(png.starts_with(b"\x89PNG"), "a PNG");

    // Marked sent: a save with dirty false follows.
    let v = saved(&shell, cx, &stub, 3, "marked sent", |v| v["dirty"] == false);
    assert_eq!(v["strokes"].as_array().unwrap().len(), 1);
    assert!(stub.requests("PUT", "/api/live/boards/3/ink-state").len() > puts);

    // The next turn goes plain: no ink.
    shell.click(cx, "live-input");
    cx.simulate_input(shell.window.into(), "again");
    shell.click(cx, "live-send");
    shell.wait(cx, "the second utterance", |_, _| {
        stub.requests("POST", "/api/live/utterance").len() == 2
    });
    let body: Value =
        serde_json::from_str(&stub.requests("POST", "/api/live/utterance")[1]).unwrap();
    assert_eq!(body, json!({"text": "again"}));
}

#[gpui::test]
fn unsent_ink_freezes_the_board_until_it_is_sent(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let stub = Stub::start();
    stub.with(|s| {
        s.session = Some(5);
        s.boards = vec![board(2, "html", "Plan"), board(3, "markdown", "Notes")];
    });
    let shell = open(cx, &stub, tmp.path());
    let _rec = recorder(cx, &shell);
    shell.wait(cx, "the label", |s, cx| board_label(s, cx) == "2/2: Notes");
    shell.wait(cx, "the markdown", |s, cx| {
        s.find(cx, "live-board-markdown").is_some()
    });
    settled(&shell, cx, &stub, 3);
    pen_on(&shell, cx);
    draw(&shell, cx, 0.3);
    saved(&shell, cx, &stub, 3, "unsent", |v| v["dirty"] == true);

    // Stepping, zoom and fill do nothing.
    let zoom =
        |s: &Shell, cx: &mut TestAppContext| s.main.read_with(cx, |m, _| m.live().board_zoom());
    shell.click(cx, "live-board-prev");
    shell.click(cx, "live-board-zoom-in");
    shell.click(cx, "live-board-maximize");
    shell.wait(cx, "settle", |_, _| true);
    assert_eq!(board_label(&shell, cx), "2/2: Notes");
    assert_eq!(zoom(&shell, cx), 1.0);
    assert!(!shell.main.read_with(cx, |m, _| m.live().board_maximized()));
    assert!(shell.find(cx, "live-input").is_some());

    // A pushed board does not take the view away.
    stub.with(|s| s.boards.push(board(12, "markdown", "Fresh")));
    cx.executor()
        .advance_clock(POLL + Duration::from_millis(100));
    // Three boards, still on the one being drawn on.
    shell.wait(cx, "the push, held", |s, cx| {
        board_label(s, cx) == "2/3: Notes"
    });
    cx.executor()
        .advance_clock(POLL + Duration::from_millis(100));
    shell.wait(cx, "settle", |_, _| true);
    assert_eq!(board_label(&shell, cx), "2/3: Notes", "the view is held");

    // Send: the freeze lifts and stepping works again.
    shell.click(cx, "live-input");
    cx.simulate_input(shell.window.into(), "sent");
    shell.click(cx, "live-send");
    saved(&shell, cx, &stub, 3, "marked sent", |v| v["dirty"] == false);
    // The held view lets go: the ordinary rule jumps to the board pushed
    // meanwhile (the web's `heldBoardView` leaves `seen` alone), and stepping
    // works again.
    shell.wait(cx, "the jump to the pushed board", |s, cx| {
        board_label(s, cx) == "3/3: Fresh"
    });
    shell.click(cx, "live-board-prev");
    shell.wait(cx, "stepped", |s, cx| board_label(s, cx) == "2/3: Notes");
    shell.click(cx, "live-board-zoom-in");
    shell.wait(cx, "zoomed", |s, cx| zoom(s, cx) > 1.0);

    // And a later push moves the view as usual.
    stub.with(|s| s.boards.push(board(13, "markdown", "Later")));
    cx.executor()
        .advance_clock(POLL + Duration::from_millis(100));
    shell.wait(cx, "the later board", |s, cx| {
        board_label(s, cx) == "4/4: Later"
    });
}

#[gpui::test]
fn the_pen_on_a_web_board_breaks_nothing_without_a_snapshot(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let stub = Stub::start();
    stub.with(|s| {
        s.session = Some(5);
        s.boards = vec![board(8, "html", "Plan")];
    });
    let shell = open(cx, &stub, tmp.path());
    let rec = recorder(cx, &shell);
    shell.wait(cx, "the board", |s, cx| board_label(s, cx) == "1/1: Plan");
    shell.wait(cx, "the pen", |s, cx| {
        s.find(cx, "live-board-pen").is_some()
    });
    shell.wait(cx, "the web view", |_, _| rec.borrow().made == 1);
    shell.click(cx, "live-board-pen");
    shell.wait(cx, "undo", |s, cx| s.find(cx, "live-board-undo").is_some());
    // The snapshot fails in a headless run: no still, the board still stands.
    for _ in 0..5 {
        shell.wait(cx, "settle", |_, _| true);
        std::thread::sleep(Duration::from_millis(30));
    }
    assert!(shell.find(cx, "live-board-still").is_none());
    assert!(shell.find(cx, "live-board-pen").is_some());
    assert_eq!(board_label(&shell, cx), "1/1: Plan");
    shell.click(cx, "live-board-pen");
    shell.wait(cx, "no undo", |s, cx| {
        s.find(cx, "live-board-undo").is_none()
    });
}

fn heard(id: i64, text: &str) -> Value {
    json!({"type": "utterance", "id": id, "text": text, "speaker": {"reason": "scored", "is_him": true}})
}

fn ambient_label(shell: &Shell, cx: &mut TestAppContext, id: &str) -> bool {
    shell.find(cx, id).is_some()
}

#[gpui::test]
fn ambient_shows_the_log_oldest_first_and_follows_new_lines(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let stub = Stub::start();
    stub.with(|s| {
        s.session = Some(5);
        s.ambient = Some(true);
        s.ambient_log = Some(json!({"events": [
            heard(1, "first"),
            {"type": "wake", "at_ms": 9, "text": "hey naru"},
        ]}));
    });
    let shell = open_on(cx, &stub, tmp.path(), "ambient");
    shell.wait(cx, "the lines and the status", |s, cx| {
        ambient_label(s, cx, "ambient-line-1") && s.main.read_with(cx, |m, _| m.ambient_on())
    });
    let (one, two) = (
        shell.find(cx, "ambient-line-0").unwrap(),
        shell.find(cx, "ambient-line-1").unwrap(),
    );
    assert!(one.origin.y < two.origin.y, "oldest first");
    let got: Vec<(String, String)> = shell.main.read_with(cx, |m, _| {
        m.ambient()
            .lines()
            .unwrap()
            .iter()
            .map(|l| (l.speaker.clone(), l.text.clone()))
            .collect()
    });
    assert_eq!(
        got,
        [
            ("You".into(), "first".into()),
            ("Wake word".into(), "hey naru".into())
        ]
    );
    assert!(shell.find(cx, "ambient-status").is_some());

    // The next 1 s read brings a new line.
    stub.with(|s| {
        s.ambient_log.as_mut().unwrap()["events"]
            .as_array_mut()
            .unwrap()
            .push(heard(3, "second"))
    });
    cx.executor()
        .advance_clock(naru_desktop::ambient::TICK + Duration::from_millis(100));
    shell.wait(cx, "the new line", |s, cx| {
        ambient_label(s, cx, "ambient-line-2")
    });
}

#[gpui::test]
fn ambient_shows_an_unreachable_log_and_stops_polling_off_the_screen(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let stub = Stub::start();
    let shell = open_on(cx, &stub, tmp.path(), "ambient");
    shell.wait(cx, "the error", |s, cx| {
        ambient_label(s, cx, "ambient-error")
    });
    // Serve's message, behind the URL and status the serve client adds.
    let error = shell
        .main
        .read_with(cx, |m, _| m.ambient().error().map(str::to_string));
    assert!(
        error
            .as_deref()
            .is_some_and(|e| e.ends_with("HTTP 503: naru-audio is not running")),
        "{error:?}"
    );
    assert!(
        !shell.main.read_with(cx, |m, _| m.ambient_on()),
        "no session: not listening"
    );

    // An empty log once it answers.
    stub.with(|s| s.ambient_log = Some(json!({"events": []})));
    cx.executor()
        .advance_clock(naru_desktop::ambient::TICK + Duration::from_millis(100));
    shell.wait(cx, "the empty note", |s, cx| {
        ambient_label(s, cx, "ambient-empty")
    });
    assert!(shell.find(cx, "ambient-error").is_none());

    // Leaving the screen stops the reads.
    shell.click(cx, "nav-inbox");
    shell.wait(cx, "the inbox", |s, cx| s.find(cx, "ambient").is_none());
    for _ in 0..2 {
        cx.executor()
            .advance_clock(naru_desktop::ambient::TICK + Duration::from_millis(100));
        cx.run_until_parked();
    }
    let reads = stub.requests("GET", "/api/live/ambient/log").len();
    for _ in 0..3 {
        cx.executor()
            .advance_clock(naru_desktop::ambient::TICK + Duration::from_millis(100));
        cx.run_until_parked();
    }
    assert_eq!(stub.requests("GET", "/api/live/ambient/log").len(), reads);
}

// ---- the header's live controls (task 2981) ------------------------------

fn frame_modes(stub: &Stub) -> Vec<String> {
    audio_frames(stub, "mode")
        .iter()
        .filter_map(|f| f["mode"].as_str().map(str::to_string))
        .collect()
}

#[gpui::test]
fn the_header_attaches_and_one_press_starts_and_joins_a_conversation(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let stub = Stub::start();
    let shell = open_audio(cx, &stub, tmp.path(), mem_io());
    shell.wait(cx, "the primary", |s, cx| {
        s.find(cx, "header-live-primary").is_some()
    });
    for id in [
        "header-live-mark",
        "header-mic",
        "header-pause",
        "header-speech",
        "header-end",
        "header-live-secondary",
    ] {
        assert!(shell.find(cx, id).is_none(), "{id}");
    }

    shell.click(cx, "header-live-primary");
    shell.wait(cx, "the session", |s, cx| {
        s.session(cx) == Some(5) && s.find(cx, "header-live-mark").is_some()
    });
    assert_eq!(stub.requests("POST", "/api/live"), ["{}"]);
    // The one press joined too (the web's start then claimVoice): Detach
    // moves into the cluster (header-end), so no primary press is left, and
    // Pause, the speaker and End are there.
    shell.wait(cx, "joined", |s, cx| {
        s.main.read_with(cx, |m, _| m.live().joined())
    });
    assert!(shell.find(cx, "header-live-primary").is_none());
    for id in ["header-mic", "header-pause", "header-speech", "header-end"] {
        assert!(shell.find(cx, id).is_some(), "{id}");
    }
}

#[gpui::test]
fn the_header_shows_the_context_the_voice_guard_and_a_restart_when_the_agent_ended(
    cx: &mut TestAppContext,
) {
    let tmp = tempfile::tempdir().unwrap();
    let stub = Stub::start();
    stub.with(|s| {
        s.session = Some(5);
        s.context_tokens = Some(78_200);
        s.guard = true;
        s.agent_ended = Some("done".into());
    });
    let shell = open(cx, &stub, tmp.path());
    shell.wait(cx, "the readouts", |s, cx| {
        s.find(cx, "header-live-ctx").is_some() && s.find(cx, "header-voice-guard").is_some()
    });
    shell.click(cx, "header-live-primary");
    shell.wait(cx, "the restart", |_, _| {
        !stub.requests("POST", "/api/live/restart").is_empty()
    });
}

#[gpui::test]
fn the_header_pauses_mutes_speech_switches_to_ambient_and_detaches(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let stub = Stub::start();
    let shell = joined(cx, &stub, tmp.path(), "");
    shell.wait(cx, "every control", |s, cx| {
        [
            "header-mic",
            "header-ambient",
            "header-pause",
            "header-speech",
            "header-end",
        ]
        .iter()
        .all(|id| s.find(cx, id).is_some())
    });
    // Joined: Detach moves into the cluster, so no primary press is left.
    assert!(shell.find(cx, "header-live-primary").is_none());

    // The mic is the very switch the chat has.
    shell.click(cx, "header-mic");
    shell.wait(cx, "muted", |s, cx| s.mic(cx) == "muted");
    shell.click(cx, "header-mic");
    shell.wait(cx, "live", |s, cx| s.mic(cx) == "live");

    // Pause shuts a live mic, speaks nothing, and Resume opens it again.
    shell.click(cx, "header-pause");
    shell.wait(cx, "paused", |s, cx| {
        s.main.read_with(cx, |m, _| m.live().paused()) && s.mic(cx) == "muted"
    });
    stub.with(|s| s.turns.push(turn(1, "naru", "while paused")));
    cx.executor()
        .advance_clock(POLL + Duration::from_millis(100));
    cx.run_until_parked();
    assert!(audio_frames(&stub, "speak").is_empty());
    shell.click(cx, "header-pause");
    shell.wait(cx, "resumed", |s, cx| {
        !s.main.read_with(cx, |m, _| m.live().paused()) && s.mic(cx) == "live"
    });
    // The turn that came in while paused is now spoken.
    shell.wait(cx, "the speak", |_, _| {
        !audio_frames(&stub, "speak").is_empty()
    });

    // Muted speech: a new turn is neither spoken nor an obstacle after.
    idle(&shell, cx);
    let spoken = audio_frames(&stub, "speak").len();
    shell.click(cx, "header-speech");
    assert!(shell.main.read_with(cx, |m, _| m.live().speech_muted()));
    stub.with(|s| s.turns.push(turn(2, "naru", "while muted")));
    cx.executor()
        .advance_clock(POLL + Duration::from_millis(100));
    cx.run_until_parked();
    assert_eq!(audio_frames(&stub, "speak").len(), spoken);
    shell.click(cx, "header-speech");
    assert!(!shell.main.read_with(cx, |m, _| m.live().speech_muted()));
    stub.with(|s| s.turns.push(turn(3, "naru", "after unmuting")));
    cx.executor()
        .advance_clock(POLL + Duration::from_millis(100));
    shell.wait(cx, "the next turn to be spoken", |_, _| {
        audio_frames(&stub, "speak").len() == spoken + 1
    });

    // Ambient is the mic's mode, entered paused; Live ends both.
    shell.click(cx, "header-ambient");
    shell.wait(cx, "ambient", |s, cx| s.mic(cx) == "ambient");
    assert!(shell.main.read_with(cx, |m, _| m.live().paused()));
    assert!(frame_modes(&stub).contains(&"ambient".to_string()));
    shell.wait(cx, "no pause button in ambient", |s, cx| {
        s.find(cx, "header-pause").is_none()
    });
    shell.click(cx, "header-ambient");
    shell.wait(cx, "live again", |s, cx| {
        s.mic(cx) == "live" && !s.main.read_with(cx, |m, _| m.live().paused())
    });

    // Detach steps out and gives the voice back; the session stays.
    shell.click(cx, "header-end");
    shell.wait(cx, "detached", |s, cx| {
        !s.main.read_with(cx, |m, _| m.live().attached())
    });
    assert!(!stub.requests("POST", "/api/live/leave").is_empty());
    assert_eq!(shell.session(cx), Some(5));
    shell.wait(cx, "the primary to listen again", |s, cx| {
        s.find(cx, "header-live-primary").is_some() && s.find(cx, "header-pause").is_none()
    });
}

#[gpui::test]
fn a_pasted_picture_lands_on_the_board_and_x_removes_it(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let stub = Stub::start();
    let shell = md_board_open(cx, &stub, tmp.path());
    let label = |s: &Shell, cx: &mut TestAppContext| {
        s.main
            .read_with(cx, |m, _| m.live().ink_label().unwrap_or_default())
    };
    // A text paste places nothing; a picture paste on the focused board does,
    // and puts the pen up so it can be moved.
    shell.click(cx, "live-board-ink");
    cx.write_to_clipboard(gpui::ClipboardItem::new_string("just text".into()));
    cx.simulate_keystrokes(shell.window.into(), "cmd-v");
    cx.run_until_parked();
    assert_eq!(label(&shell, cx), "ink: 0 strokes, 0 pictures");
    // A 60x60 PNG (big enough that its x and resize handle do not overlap).
    let mut png = Vec::new();
    image::RgbaImage::from_pixel(60, 60, image::Rgba([0, 160, 90, 255]))
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    let image = gpui::Image::from_bytes(gpui::ImageFormat::Png, png);
    cx.write_to_clipboard(gpui::ClipboardItem::new_image(&image));
    cx.simulate_keystrokes(shell.window.into(), "cmd-v");
    shell.wait(cx, "the pasted picture", |s, cx| {
        label(s, cx) == "ink: 0 strokes, 1 pictures, unsent"
            && s.find(cx, "live-board-ink-image-1").is_some()
    });
    let body = saved(&shell, cx, &stub, 3, "the picture saved", |v| {
        v["images"].as_array().is_some_and(|a| a.len() == 1)
    });
    assert!(
        body["images"][0]["src"]
            .as_str()
            .unwrap()
            .starts_with("data:image/png;base64,")
    );
    shell.click(cx, "live-board-ink-image-remove-1");
    shell.wait(cx, "the picture removed", |s, cx| {
        label(s, cx) == "ink: 0 strokes, 0 pictures"
    });
}

// ---- the Chat dock panel (task 2987) ----

/// A shell with a Chat panel docked beside the live screen: the chat's ids
/// are the ones the docked panel draws (the route omits its own transcript
/// and composer while a Chat panel is shown).
fn open_chat(cx: &mut TestAppContext, stub: &Stub, dir: &Path) -> Shell {
    cx.executor().allow_parking();
    let db = dir.join("naru.db");
    Store::open(&db).unwrap();
    let layout = dir.join("layout.json");
    let mut dock = common::one_screen_dock();
    dock["center"]["children"] =
        json!([common::tabs(&["ScreenPanel"]), common::tabs(&["ChatPanel"])]);
    dock["center"]["info"]["stack"]["sizes"] = json!([300.0, 400.0]);
    let mut panels = std::collections::BTreeMap::new();
    panels.insert(naru_desktop::DOCK_KEY.to_string(), dock);
    Layout {
        screen: "live".into(),
        panels,
        ..Layout::default()
    }
    .save(&layout)
    .unwrap();
    let base = stub.base.clone();
    let (window, main) = cx.update(|cx| {
        gpui_component::init(cx);
        let (window, main) =
            common::open_main(cx, Data::open(db), layout).expect("open the main window");
        main.update(cx, |m, cx| m.attach_live(Serve::new(&base), cx));
        (window, main)
    });
    Shell { window, main }
}

fn many_turns(n: i64) -> Vec<Value> {
    (1..=n)
        .map(|i| {
            let role = if i % 2 == 0 { "naru" } else { "user" };
            turn(i, role, &format!("turn number {i} with some words to fill"))
        })
        .collect()
}

#[gpui::test]
fn the_chat_transcript_is_bounded_and_follows_the_newest_turn(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let stub = Stub::start();
    stub.with(|s| {
        s.session = Some(5);
        s.turns = many_turns(60);
    });
    let shell = open_chat(cx, &stub, tmp.path());
    shell.wait(cx, "the turns", |s, cx| s.find(cx, "live-turns").is_some());
    shell.wait(cx, "the last turn", |s, cx| {
        s.main.read_with(cx, |m, _| m.live().turns().len()) == 60
    });
    // Let the scroll settle on the bottom.
    shell.wait(cx, "the newest turn on screen", |s, cx| {
        match (s.find(cx, "live-turns"), s.find(cx, "live-turn-60")) {
            (Some(t), Some(l)) => l.bottom() <= t.bottom() + gpui::px(1.),
            _ => false,
        }
    });
    let transcript = shell.find(cx, "live-turns").unwrap();
    let panel = shell.find(cx, "dock-panel-chat").unwrap();
    assert!(
        transcript.size.height < panel.size.height,
        "the transcript is bounded by the panel, not its content: {transcript:?} in {panel:?}"
    );
    let last = shell.find(cx, "live-turn-60").unwrap();
    assert!(last.top() >= transcript.top(), "{last:?} in {transcript:?}");
}

impl Shell {
    fn mouse_to(&self, cx: &mut TestAppContext, at: gpui::Point<Pixels>) {
        self.visual(cx)
            .simulate_mouse_move(at, None, Modifiers::none());
    }

    fn wheel(&self, cx: &mut TestAppContext, at: gpui::Point<Pixels>, dy: f32) {
        self.visual(cx).simulate_event(gpui::ScrollEvent {
            position: at,
            delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(dy))),
            modifiers: Modifiers::none(),
            touch_phase: gpui::TouchPhase::Moved,
            source: gpui::ScrollSource::Pointer,
        });
    }

    fn redraw(&self, cx: &mut TestAppContext) {
        cx.run_until_parked();
        cx.update_window(self.window.into(), |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        })
        .unwrap();
    }
}

fn pill(shell: &Shell, cx: &mut TestAppContext) -> Option<String> {
    shell.main.read_with(cx, |m, _| m.live().jump_pill())
}

fn chat_turn_on_screen(shell: &Shell, cx: &mut TestAppContext, id: i64) -> bool {
    match (
        shell.find(cx, "live-turns"),
        shell.find(cx, &format!("live-turn-{id}")),
    ) {
        (Some(t), Some(l)) => {
            l.top() >= t.top() - gpui::px(1.) && l.bottom() <= t.bottom() + gpui::px(1.)
        }
        _ => false,
    }
}

#[gpui::test]
fn scrolled_away_the_chat_stops_following_and_offers_a_pill_that_counts_new_turns(
    cx: &mut TestAppContext,
) {
    let tmp = tempfile::tempdir().unwrap();
    let stub = Stub::start();
    stub.with(|s| {
        s.session = Some(5);
        s.turns = many_turns(40);
    });
    let shell = open_chat(cx, &stub, tmp.path());
    shell.wait(cx, "the newest turn on screen", |s, cx| {
        chat_turn_on_screen(s, cx, 40)
    });
    assert!(
        shell.find(cx, "live-jump-latest").is_none(),
        "at the bottom"
    );
    // A new turn at the bottom keeps following.
    stub.with(|s| s.turns.push(turn(41, "naru", "one more at the bottom")));
    cx.executor()
        .advance_clock(POLL + Duration::from_millis(100));
    shell.wait(cx, "turn 41 on screen", |s, cx| {
        chat_turn_on_screen(s, cx, 41)
    });

    // Wheel up: following stops, the pill shows without a count.
    let transcript = shell.find(cx, "live-turns").unwrap();
    shell.wheel(cx, transcript.center(), 600.);
    shell.wait(cx, "the pill", |s, cx| {
        s.find(cx, "live-jump-latest").is_some()
    });
    assert_eq!(pill(&shell, cx).as_deref(), Some("Jump to latest"));
    assert!(!chat_turn_on_screen(&shell, cx, 41));
    // A naru turn arriving while away neither scrolls nor hides the pill.
    stub.with(|s| s.turns.push(turn(42, "naru", "while you were away")));
    cx.executor()
        .advance_clock(POLL + Duration::from_millis(100));
    shell.wait(cx, "(1 new)", |s, cx| {
        pill(s, cx).as_deref() == Some("Jump to latest (1 new)")
    });
    assert!(!chat_turn_on_screen(&shell, cx, 42));
    // Clicking it goes to the newest turn and follows again.
    shell.click(cx, "live-jump-latest");
    shell.wait(cx, "the newest turn", |s, cx| {
        chat_turn_on_screen(s, cx, 42)
    });
    shell.wait(cx, "no pill", |s, cx| {
        s.find(cx, "live-jump-latest").is_none()
    });

    // The person's own new turn brings a scrolled-away chat back down.
    let transcript = shell.find(cx, "live-turns").unwrap();
    shell.wheel(cx, transcript.center(), 600.);
    shell.wait(cx, "the pill again", |s, cx| {
        s.find(cx, "live-jump-latest").is_some()
    });
    stub.with(|s| s.turns.push(turn(43, "user", "my own words")));
    cx.executor()
        .advance_clock(POLL + Duration::from_millis(100));
    shell.wait(cx, "own turn on screen", |s, cx| {
        chat_turn_on_screen(s, cx, 43)
    });
    assert!(shell.find(cx, "live-jump-latest").is_none());
}

#[gpui::test]
fn the_composer_hides_until_the_pointer_is_near_the_bottom_or_it_is_needed(
    cx: &mut TestAppContext,
) {
    let tmp = tempfile::tempdir().unwrap();
    let stub = Stub::start();
    stub.with(|s| {
        s.session = Some(5);
        s.turns = many_turns(4);
    });
    let shell = open_chat(cx, &stub, tmp.path());
    shell.wait(cx, "the turns", |s, cx| s.find(cx, "live-turn-4").is_some());
    assert!(shell.find(cx, "live-input").is_none(), "hidden by default");
    assert!(shell.find(cx, "live-send").is_none());
    let panel = shell.find(cx, "dock-panel-chat").unwrap();
    let away = gpui::point(panel.center().x, panel.top() + gpui::px(60.));
    let strip = gpui::point(panel.center().x, panel.bottom() - gpui::px(20.));

    // The pointer in the bottom strip reveals it.
    shell.mouse_to(cx, strip);
    shell.wait(cx, "the composer", |s, cx| {
        s.find(cx, "live-input").is_some()
    });
    let transcript_with = shell.find(cx, "live-turns").unwrap().size.height;
    // A point over the shown box but above the bottom strip: once hidden,
    // the old box no longer counts as the zone.
    let old_box = {
        let input = shell.find(cx, "live-input").unwrap();
        gpui::point(panel.center().x, input.top() + gpui::px(2.))
    };
    assert!(old_box.y < panel.bottom() - gpui::px(80.), "{old_box:?}");
    // Leaving does not hide it at once, only after the delay.
    shell.mouse_to(cx, away);
    shell.redraw(cx);
    assert!(
        shell.find(cx, "live-input").is_some(),
        "still there at once"
    );
    cx.executor().advance_clock(Duration::from_millis(500));
    shell.redraw(cx);
    assert!(
        shell.find(cx, "live-input").is_some(),
        "still there at 0.5s"
    );
    cx.executor().advance_clock(Duration::from_millis(600));
    shell.wait(cx, "it hides", |s, cx| s.find(cx, "live-input").is_none());
    // Hidden, it takes no height: the transcript has the room.
    assert!(shell.find(cx, "live-turns").unwrap().size.height > transcript_with);
    // Where the box was is not the zone while it is hidden.
    shell.mouse_to(cx, old_box);
    shell.redraw(cx);
    assert!(
        shell.find(cx, "live-input").is_none(),
        "the hidden box's old place revealed it"
    );
    shell.mouse_to(cx, away);
    cx.executor().advance_clock(Duration::from_millis(1100));
    shell.redraw(cx);

    // Back within the delay cancels the hide.
    shell.mouse_to(cx, strip);
    shell.wait(cx, "shown again", |s, cx| {
        s.find(cx, "live-input").is_some()
    });
    shell.mouse_to(cx, away);
    cx.executor().advance_clock(Duration::from_millis(600));
    shell.mouse_to(cx, strip);
    cx.executor().advance_clock(Duration::from_millis(600));
    shell.redraw(cx);
    assert!(
        shell.find(cx, "live-input").is_some(),
        "the timer was cancelled"
    );

    // A draft keeps it, even with the pointer away past the delay.
    shell.click(cx, "live-input");
    cx.simulate_input(shell.window.into(), "half a thought");
    shell.mouse_to(cx, away);
    cx.executor().advance_clock(Duration::from_millis(1500));
    shell.redraw(cx);
    assert!(shell.find(cx, "live-input").is_some(), "a draft keeps it");
    assert_eq!(
        shell.main.read_with(cx, |m, cx| m.live().draft(cx)),
        "half a thought"
    );
}

#[gpui::test]
fn a_blur_with_the_pointer_away_waits_the_hide_delay(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let stub = Stub::start();
    stub.with(|s| {
        s.session = Some(5);
        s.turns = many_turns(2);
    });
    let shell = open_chat(cx, &stub, tmp.path());
    shell.wait(cx, "the turns", |s, cx| s.find(cx, "live-turn-2").is_some());
    let panel = shell.find(cx, "dock-panel-chat").unwrap();
    let away = gpui::point(panel.center().x, panel.top() + gpui::px(60.));
    let strip = gpui::point(panel.center().x, panel.bottom() - gpui::px(20.));
    shell.mouse_to(cx, strip);
    shell.wait(cx, "the composer", |s, cx| {
        s.find(cx, "live-input").is_some()
    });
    shell.click(cx, "live-input");
    shell.mouse_to(cx, away);
    cx.executor().advance_clock(Duration::from_millis(1500));
    shell.redraw(cx);
    assert!(shell.find(cx, "live-input").is_some(), "focus keeps it");
    // Focus moves to the transcript: the box lingers a delay, then folds.
    shell.click(cx, "live-turns");
    shell.redraw(cx);
    assert!(
        shell.find(cx, "live-input").is_some(),
        "lingers after the blur"
    );
    cx.executor().advance_clock(Duration::from_millis(1100));
    shell.wait(cx, "it folds", |s, cx| s.find(cx, "live-input").is_none());
}

#[gpui::test]
fn draft_mode_appends_what_is_heard_and_send_it_sends_the_box(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let stub = Stub::start();
    stub.with(|s| {
        s.session = Some(5);
        s.turns = many_turns(2);
    });
    let shell = open_chat(cx, &stub, tmp.path());
    shell.main.update(cx, |m, _| m.set_audio_io(mem_io()));
    shell.wait(cx, "the mic state", |s, cx| s.mic(cx) == "live");
    let panel = shell.find(cx, "dock-panel-chat").unwrap();
    shell.mouse_to(
        cx,
        gpui::point(panel.center().x, panel.bottom() - gpui::px(20.)),
    );
    shell.wait(cx, "the composer", |s, cx| {
        s.find(cx, "live-auto-send").is_some()
    });
    assert!(shell.main.read_with(cx, |m, _| m.auto_send()));
    shell.click(cx, "live-auto-send");
    shell.wait(cx, "Draft", |s, cx| {
        !s.main.read_with(cx, |m, _| m.auto_send())
    });
    // Remembered in the layout file.
    let saved = Layout::load(&tmp.path().join("layout.json"));
    assert_eq!(saved.panels.get("liveAutoSend"), Some(&json!(false)));

    shell.click(cx, "live-join");
    shell.wait(cx, "joined", |s, cx| {
        s.main.read_with(cx, |m, _| m.live().joined())
    });
    stub.with(|s| s.utterance_out = Some("fix the build".into()));
    shell.wait(cx, "the heard words in the box", |s, cx| {
        s.main.read_with(cx, |m, cx| m.live().draft(cx)) == "fix the build"
    });
    assert!(stub.requests("POST", "/api/live/utterance").is_empty());
    stub.with(|s| s.utterance_out = Some("and the tests, send it".into()));
    shell.wait(cx, "the box sent", |_, _| {
        !stub.requests("POST", "/api/live/utterance").is_empty()
    });
    assert_eq!(
        serde_json::from_str::<Value>(&stub.requests("POST", "/api/live/utterance")[0]).unwrap(),
        json!({"text": "fix the build and the tests"})
    );
    shell.wait(cx, "the box cleared", |s, cx| {
        s.main.read_with(cx, |m, cx| m.live().draft(cx)).is_empty()
    });

    // Back to Auto: a heard utterance posts at once.
    shell.click(cx, "live-auto-send");
    shell.wait(cx, "Auto", |s, cx| {
        s.main.read_with(cx, |m, _| m.auto_send())
    });
    assert!(
        !Layout::load(&tmp.path().join("layout.json"))
            .panels
            .contains_key("liveAutoSend")
    );
}

fn a_png(rgb: u8) -> Vec<u8> {
    let mut png = Vec::new();
    image::RgbaImage::from_pixel(8, 8, image::Rgba([rgb, 120, 40, 255]))
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    png
}

fn reveal(shell: &Shell, cx: &mut TestAppContext) {
    let panel = shell.find(cx, "dock-panel-chat").unwrap();
    shell.mouse_to(
        cx,
        gpui::point(panel.center().x, panel.bottom() - gpui::px(20.)),
    );
    shell.wait(cx, "the composer", |s, cx| {
        s.find(cx, "live-input").is_some()
    });
}

#[gpui::test]
fn a_pasted_picture_is_staged_and_rides_the_next_turn_and_text_still_pastes(
    cx: &mut TestAppContext,
) {
    let tmp = tempfile::tempdir().unwrap();
    let stub = Stub::start();
    stub.with(|s| {
        s.session = Some(5);
        s.turns = many_turns(2);
    });
    let shell = open_chat(cx, &stub, tmp.path());
    shell.wait(cx, "the turns", |s, cx| s.find(cx, "live-turn-2").is_some());
    reveal(&shell, cx);
    shell.click(cx, "live-input");
    // A text paste still pastes text; no chip.
    cx.write_to_clipboard(gpui::ClipboardItem::new_string("see this".into()));
    cx.simulate_keystrokes(shell.window.into(), "cmd-v");
    shell.wait(cx, "the pasted text", |s, cx| {
        s.main.read_with(cx, |m, cx| m.live().draft(cx)) == "see this"
    });
    assert!(shell.find(cx, "live-staged-image").is_none());

    // An image on the clipboard stages as a chip and types nothing.
    let png = a_png(200);
    cx.write_to_clipboard(gpui::ClipboardItem::new_image(&gpui::Image::from_bytes(
        gpui::ImageFormat::Png,
        png.clone(),
    )));
    cx.simulate_keystrokes(shell.window.into(), "cmd-v");
    shell.wait(cx, "the chip", |s, cx| {
        s.find(cx, "live-staged-image").is_some()
            && s.find(cx, "live-staged-image-remove").is_some()
    });
    assert_eq!(
        shell.main.read_with(cx, |m, cx| m.live().draft(cx)),
        "see this"
    );

    // × takes it back; pasting again stages it once more.
    shell.click(cx, "live-staged-image-remove");
    shell.wait(cx, "no chip", |s, cx| {
        s.find(cx, "live-staged-image").is_none()
    });
    shell.click(cx, "live-input");
    cx.simulate_keystrokes(shell.window.into(), "cmd-v");
    shell.wait(cx, "the chip again", |s, cx| {
        s.find(cx, "live-staged-image").is_some()
    });

    // A refused send keeps the picture and the text.
    stub.with(|s| s.utterance_fail = true);
    shell.click(cx, "live-send");
    shell.wait(cx, "the refusal", |s, cx| {
        s.find(cx, "live-error").is_some() && !s.main.read_with(cx, |m, _| m.live().sending())
    });
    assert!(
        shell.find(cx, "live-staged-image").is_some(),
        "kept on failure"
    );
    assert_eq!(
        shell.main.read_with(cx, |m, cx| m.live().draft(cx)),
        "see this"
    );

    // The next send carries it, and clears the chip and the box.
    stub.with(|s| s.utterance_fail = false);
    shell.click(cx, "live-send");
    shell.wait(cx, "the chip gone", |s, cx| {
        s.find(cx, "live-staged-image").is_none()
    });
    let bodies = stub.requests("POST", "/api/live/utterance");
    let body: Value = serde_json::from_str(bodies.last().unwrap()).unwrap();
    assert_eq!(body["text"], "see this");
    assert_eq!(
        body["image"]["png_base64"],
        base64::engine::general_purpose::STANDARD.encode(&png)
    );
    assert!(body.get("ink").is_none());
    shell.wait(cx, "the box cleared", |s, cx| {
        s.main.read_with(cx, |m, cx| m.live().draft(cx)).is_empty()
    });
}

#[gpui::test]
fn a_picture_alone_may_be_sent_and_a_dropped_file_adds_its_path_or_stages(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let stub = Stub::start();
    stub.with(|s| {
        s.session = Some(5);
        s.turns = many_turns(2);
    });
    let shell = open_chat(cx, &stub, tmp.path());
    shell.wait(cx, "the turns", |s, cx| s.find(cx, "live-turn-2").is_some());
    let (pic, note) = (tmp.path().join("shot.png"), tmp.path().join("notes.txt"));
    std::fs::write(&pic, a_png(10)).unwrap();
    std::fs::write(&note, "hello").unwrap();
    let (main, paths) = (shell.main.clone(), vec![pic.clone(), note.clone()]);
    cx.update_window(shell.window.into(), |_, window, cx| {
        main.update(cx, |m, cx| m.stage_paths(paths, window, cx))
    })
    .unwrap();
    // The picture is staged, the other file's absolute path is in the draft,
    // and both keep the composer shown.
    shell.wait(cx, "the chip", |s, cx| {
        s.find(cx, "live-staged-image").is_some()
    });
    assert_eq!(
        shell.main.read_with(cx, |m, cx| m.live().draft(cx)),
        note.display().to_string()
    );
    shell.click(cx, "live-send");
    shell.wait(cx, "sent", |_, _| {
        !stub.requests("POST", "/api/live/utterance").is_empty()
    });
    let body: Value =
        serde_json::from_str(&stub.requests("POST", "/api/live/utterance")[0]).unwrap();
    assert_eq!(body["text"], note.display().to_string());
    assert!(body["image"]["png_base64"].is_string());

    // A picture with no words goes alone.
    let (main, paths) = (shell.main.clone(), vec![pic]);
    cx.update_window(shell.window.into(), |_, window, cx| {
        main.update(cx, |m, cx| m.stage_paths(paths, window, cx))
    })
    .unwrap();
    shell.wait(cx, "the chip", |s, cx| {
        s.find(cx, "live-staged-image").is_some()
    });
    shell.wait(cx, "the box emptied", |s, cx| {
        s.main.read_with(cx, |m, cx| m.live().draft(cx)).is_empty()
    });
    shell.click(cx, "live-send");
    shell.wait(cx, "the second send", |_, _| {
        stub.requests("POST", "/api/live/utterance").len() == 2
    });
    let body: Value =
        serde_json::from_str(&stub.requests("POST", "/api/live/utterance")[1]).unwrap();
    assert_eq!(body["text"], "");
}

#[gpui::test]
fn the_device_menus_remember_a_pick_and_a_joined_link_restarts_on_it(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let stub = Stub::start();
    stub.with(|s| {
        s.session = Some(5);
        s.turns = many_turns(2);
    });
    let shell = open_chat(cx, &stub, tmp.path());
    shell.main.update(cx, |m, _| {
        m.set_audio_io(mem_io());
        m.set_device_lister(Arc::new(|| {
            (
                vec!["Mic A".to_string(), "BlackHole 2ch".to_string()],
                vec!["Speakers B".to_string()],
            )
        }));
    });
    shell.wait(cx, "the mic state", |s, cx| s.mic(cx) == "live");
    reveal(&shell, cx);
    shell.click(cx, "live-join");
    shell.wait(cx, "joined", |s, cx| {
        s.main.read_with(cx, |m, _| m.live().joined())
    });
    let audio_starts =
        |stub: &Stub| stub.with(|s| s.frames.iter().filter(|f| f["role"] == "audio").count());
    assert_eq!(audio_starts(&stub), 1);

    shell.click(cx, "live-device-input");
    shell.wait(cx, "the options", |s, cx| {
        s.find(cx, "live-device-option-input-2").is_some()
    });
    assert!(shell.find(cx, "live-device-option-input-3").is_none());
    shell.click(cx, "live-device-option-input-2");
    shell.wait(cx, "the link restarted", |s, cx| {
        audio_starts(&stub) == 2 && s.main.read_with(cx, |m, _| m.live().joined())
    });
    let saved = Layout::load(&tmp.path().join("layout.json"));
    assert_eq!(
        saved.panels.get("liveInputDevice"),
        Some(&json!("BlackHole 2ch"))
    );
    assert!(!saved.panels.contains_key("liveOutputDevice"));

    // The output list is its own, and Default removes the pick.
    shell.click(cx, "live-device-output");
    shell.wait(cx, "the output options", |s, cx| {
        s.find(cx, "live-device-option-output-1").is_some()
    });
    shell.click(cx, "live-device-option-output-1");
    shell.wait(cx, "restarted again", |_, _| audio_starts(&stub) == 3);
    shell.click(cx, "live-device-input");
    shell.wait(cx, "the options", |s, cx| {
        s.find(cx, "live-device-option-input-0").is_some()
    });
    shell.click(cx, "live-device-option-input-0");
    shell.wait(cx, "restarted a third time", |_, _| {
        audio_starts(&stub) == 4
    });
    let saved = Layout::load(&tmp.path().join("layout.json"));
    assert!(!saved.panels.contains_key("liveInputDevice"));
    assert_eq!(
        saved.panels.get("liveOutputDevice"),
        Some(&json!("Speakers B"))
    );
}

#[gpui::test]
fn the_keyboard_scrolls_the_focused_transcript(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let stub = Stub::start();
    stub.with(|s| {
        s.session = Some(5);
        s.turns = many_turns(40);
    });
    let shell = open_chat(cx, &stub, tmp.path());
    shell.wait(cx, "the newest turn on screen", |s, cx| {
        chat_turn_on_screen(s, cx, 40)
    });
    shell.click(cx, "live-turns");
    cx.simulate_keystrokes(shell.window.into(), "pageup");
    shell.wait(cx, "the pill after PageUp", |s, cx| {
        pill(s, cx).is_some() && !chat_turn_on_screen(s, cx, 40)
    });
    cx.simulate_keystrokes(shell.window.into(), "home");
    shell.wait(cx, "the first turn", |s, cx| chat_turn_on_screen(s, cx, 1));
    cx.simulate_keystrokes(shell.window.into(), "end");
    shell.wait(cx, "the newest turn again", |s, cx| {
        chat_turn_on_screen(s, cx, 40) && pill(s, cx).is_none()
    });
}

#[gpui::test]
fn a_following_chat_stays_on_the_newest_turn_when_its_transcript_shrinks(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let stub = Stub::start();
    stub.with(|s| {
        s.session = Some(5);
        s.turns = many_turns(40);
    });
    let shell = open_chat(cx, &stub, tmp.path());
    shell.wait(cx, "the newest turn on screen", |s, cx| {
        chat_turn_on_screen(s, cx, 40)
    });
    // A refused send puts the error line above the transcript, which shrinks
    // it from the top; a following transcript keeps its end in view (the
    // web's ResizeObserver), as it must when the newest bubble grows.
    reveal(&shell, cx);
    stub.with(|s| s.utterance_fail = true);
    shell.click(cx, "live-input");
    cx.simulate_input(shell.window.into(), "hello");
    shell.click(cx, "live-send");
    shell.wait(cx, "the refusal", |s, cx| {
        s.find(cx, "live-error").is_some() && !s.main.read_with(cx, |m, _| m.live().sending())
    });
    for _ in 0..3 {
        shell.redraw(cx);
    }
    assert!(
        chat_turn_on_screen(&shell, cx, 40),
        "the newest turn slipped below the fold: {:?} in {:?}",
        shell.find(cx, "live-turn-40"),
        shell.find(cx, "live-turns")
    );
    assert!(shell.find(cx, "live-jump-latest").is_none());
}

#[gpui::test]
fn a_scrolled_away_chat_is_not_pulled_back_when_its_transcript_shrinks(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let stub = Stub::start();
    stub.with(|s| {
        s.session = Some(5);
        s.turns = many_turns(40);
    });
    let shell = open_chat(cx, &stub, tmp.path());
    shell.wait(cx, "the newest turn on screen", |s, cx| {
        chat_turn_on_screen(s, cx, 40)
    });
    reveal(&shell, cx);
    let transcript = shell.find(cx, "live-turns").unwrap();
    shell.wheel(cx, transcript.center(), 600.);
    shell.wait(cx, "the pill", |s, cx| {
        s.find(cx, "live-jump-latest").is_some()
    });
    stub.with(|s| s.utterance_fail = true);
    shell.click(cx, "live-input");
    cx.simulate_input(shell.window.into(), "hello");
    shell.click(cx, "live-send");
    shell.wait(cx, "the refusal", |s, cx| {
        s.find(cx, "live-error").is_some() && !s.main.read_with(cx, |m, _| m.live().sending())
    });
    for _ in 0..3 {
        shell.redraw(cx);
    }
    assert!(
        !chat_turn_on_screen(&shell, cx, 40),
        "pulled back to the end"
    );
    assert!(shell.find(cx, "live-jump-latest").is_some());
}
