//! Headless (GPUI TestPlatform) checks of the Voice tab's speech tools (task
//! 2963): the voice test, adding / exporting / importing a cloned voice and the
//! voice design panel. One loopback stub plays naru-audio (models, voices, the
//! multipart add, the export, speech), so nothing real is reached; the output
//! is a recorder injected with `Main::set_speech_output`, so nothing plays.
//! Elements are found by the ids the live check reads from the accessibility
//! tree.
//!
//! Alone in its binary: the config file and `NARU_DOWNLOADS_DIR` are
//! process-wide, so the tests take turns on them.

use gpui::{
    AppContext as _, Bounds, Entity, Modifiers, Pixels, TestAppContext, VisualTestContext,
    WindowHandle,
};
use gpui_component::Root;
use naru::core::Store;
use naru_desktop::Main;
use naru_desktop::data::Data;
use naru_desktop::layout::Layout;
use naru_desktop::prefs::voice_audio::{Out, OutFactory};
use naru_desktop::prefs::voice_tools::Slot;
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
    downloads: PathBuf,
    stub: Arc<Stub>,
}

/// One request the stub saw.
#[derive(Clone, Debug)]
struct Req {
    method: String,
    path: String,
    body: String,
}

/// A cloned voice the stub holds.
#[derive(Clone)]
struct Clone_ {
    name: String,
    text: String,
}

struct Stub {
    log: Mutex<Vec<Req>>,
    cloned: Mutex<Vec<Clone_>>,
    /// Whether the voice-design model is pulled.
    pulled: AtomicBool,
}

/// A mono 24 kHz WAV of `n` samples of 1000.
fn wav(n: usize) -> Vec<u8> {
    let data = (n * 2) as u32;
    let mut w = Vec::new();
    w.extend(b"RIFF");
    w.extend((36 + data).to_le_bytes());
    w.extend(b"WAVEfmt ");
    w.extend(16u32.to_le_bytes());
    w.extend(1u16.to_le_bytes());
    w.extend(1u16.to_le_bytes());
    w.extend(24_000u32.to_le_bytes());
    w.extend(48_000u32.to_le_bytes());
    w.extend(2u16.to_le_bytes());
    w.extend(16u16.to_le_bytes());
    w.extend(b"data");
    w.extend(data.to_le_bytes());
    for _ in 0..n {
        w.extend(1000i16.to_le_bytes());
    }
    w
}

fn b64(bytes: &[u8]) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// The text of the multipart field `name`.
fn field(body: &[u8], name: &str) -> Option<String> {
    let text = String::from_utf8_lossy(body);
    let key = format!("name=\"{name}\"\r\n\r\n");
    let start = text.find(&key)? + key.len();
    let end = text[start..].find("\r\n--")? + start;
    Some(text[start..end].to_string())
}

impl Stub {
    fn handle(&self, mut conn: TcpStream) {
        let mut buf = Vec::new();
        let mut chunk = [0u8; 8192];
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
        let body = &buf[head_end..];
        self.log.lock().unwrap().push(Req {
            method: method.to_string(),
            path: path.to_string(),
            body: String::from_utf8_lossy(body).to_string(),
        });
        let (status, kind, answer) = self.route(method, path, body);
        let _ = conn.write_all(
            format!(
                "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                answer.len()
            )
            .as_bytes(),
        );
        let _ = conn.write_all(&answer);
    }

    fn voices(&self, model: &str) -> Value {
        let mut v = vec![json!({"id": "af_heart", "cloned": false})];
        // Only the cloning model lists cloned voices.
        if model.is_empty() || model == "qwen" {
            for c in self.cloned.lock().unwrap().iter() {
                v.push(json!({"id": c.name, "cloned": true}));
            }
        }
        json!({"voices": v})
    }

    fn route(
        &self,
        method: &str,
        path: &str,
        body: &[u8],
    ) -> (&'static str, &'static str, Vec<u8>) {
        const VOICES: &str = "/v1/audio/voices";
        let json_ok = |v: Value| ("200 OK", "application/json", v.to_string().into_bytes());
        let (route, query) = path.split_once('?').unwrap_or((path, ""));
        match (method, route) {
            ("GET", "/v1/models") => {
                let mut data = vec![
                    json!({"id": "kokoro", "x_kind": "tts", "x_default": false}),
                    json!({"id": "tiny", "x_kind": "stt"}),
                ];
                if query != "pulled=true" || self.pulled.load(Ordering::SeqCst) {
                    data.push(json!({
                        "id": "qwen", "x_kind": "tts", "x_default": true, "x_clone": true,
                        "x_clone_requires_transcript": true, "x_instruct": true
                    }));
                }
                json_ok(json!({"data": data}))
            }
            ("GET", VOICES) => json_ok(self.voices(query.strip_prefix("model=").unwrap_or(""))),
            ("POST", VOICES) => {
                let name = field(body, "name").unwrap_or_default();
                let mut cloned = self.cloned.lock().unwrap();
                if cloned.iter().any(|c| c.name == name) {
                    return (
                        "409 Conflict",
                        "application/json",
                        json!({"error": {"message": "voice exists"}})
                            .to_string()
                            .into_bytes(),
                    );
                }
                cloned.push(Clone_ {
                    name: name.clone(),
                    text: field(body, "text").unwrap_or_default(),
                });
                (
                    "201 Created",
                    "application/json",
                    json!({"id": name, "duration": 7.5})
                        .to_string()
                        .into_bytes(),
                )
            }
            ("GET", p) if p.starts_with("/v1/audio/voices/") => {
                let name = &p[VOICES.len() + 1..];
                match self.cloned.lock().unwrap().iter().find(|c| c.name == name) {
                    Some(c) => json_ok(json!({
                        "name": c.name, "text": c.text, "model": "qwen",
                        "wav_base64": b64(&wav(240)),
                    })),
                    None => (
                        "404 Not Found",
                        "application/json",
                        json!({"error": {"message": "no such voice"}})
                            .to_string()
                            .into_bytes(),
                    ),
                }
            }
            ("POST", "/v1/audio/speech") => ("200 OK", "audio/wav", wav(2400)),
            _ => (
                "404 Not Found",
                "application/json",
                json!({"error": {"message": "no such route"}})
                    .to_string()
                    .into_bytes(),
            ),
        }
    }
}

static ENV: OnceLock<Env> = OnceLock::new();
static TURN: Mutex<()> = Mutex::new(());

/// Takes the turn on the process-wide config file and downloads folder and
/// resets them and the stub.
fn setup() -> (MutexGuard<'static, ()>, &'static Env) {
    let guard = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let env = ENV.get_or_init(|| {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config.json");
        let downloads = dir.path().join("downloads");
        let stub = Arc::new(Stub {
            log: Mutex::new(Vec::new()),
            cloned: Mutex::new(Vec::new()),
            pulled: AtomicBool::new(true),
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
            std::env::set_var("NARU_SERVE_URL", "http://127.0.0.1:9");
            std::env::set_var("NARU_AUDIO_URL", &url);
            std::env::set_var("NARU_CONFIG_FILE", &config);
            std::env::set_var("NARU_HOME", dir.path().join("home"));
            std::env::set_var("NARU_DOWNLOADS_DIR", &downloads);
        }
        Env {
            _dir: dir,
            config,
            downloads,
            stub,
        }
    });
    env.stub.log.lock().unwrap().clear();
    env.stub.pulled.store(true, Ordering::SeqCst);
    let _ = std::fs::remove_file(&env.config);
    let _ = std::fs::remove_dir_all(&env.downloads);
    (guard, env)
}

impl Env {
    fn requests(&self, method: &str, path: &str) -> Vec<Req> {
        self.stub
            .log
            .lock()
            .unwrap()
            .iter()
            .filter(|r| r.method == method && r.path.split('?').next() == Some(path))
            .cloned()
            .collect()
    }
}

/// A recording output: what was queued, and whether it stays "playing".
#[derive(Clone)]
struct Rec {
    heard: Arc<Mutex<Vec<f32>>>,
    /// While set, the queue never drains: the sample is still sounding.
    hold: Arc<AtomicBool>,
    opened: Arc<Mutex<u32>>,
}

impl Out for Rec {
    fn rate(&self) -> u32 {
        24_000
    }
    fn push(&mut self, samples: &[f32]) {
        self.heard.lock().unwrap().extend(samples);
    }
    fn queued(&self) -> usize {
        usize::from(self.hold.load(Ordering::SeqCst))
    }
}

impl Rec {
    fn new() -> Rec {
        Rec {
            heard: Arc::default(),
            hold: Arc::default(),
            opened: Arc::default(),
        }
    }
    fn factory(&self) -> OutFactory {
        let rec = self.clone();
        Arc::new(move || {
            *rec.opened.lock().unwrap() += 1;
            Ok(Box::new(rec.clone()) as Box<dyn Out>)
        })
    }
    fn samples(&self) -> usize {
        self.heard.lock().unwrap().len()
    }
}

struct Shell {
    window: WindowHandle<Root>,
    main: Entity<Main>,
}

fn open(cx: &mut TestAppContext, db: &Path, dir: &Path) -> Shell {
    cx.executor().allow_parking();
    let layout = dir.join("layout.json");
    Layout {
        screen: "settings/voice".into(),
        window: Some(naru_desktop::layout::Rect {
            x: 0.,
            y: 0.,
            w: 1400.,
            h: 6000.,
        }),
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

    fn has(&self, cx: &mut TestAppContext, id: &str) -> bool {
        self.find(cx, id).is_some()
    }

    fn click(&self, cx: &mut TestAppContext, id: &str) {
        self.wait(cx, id, |s, cx| s.find(cx, id).is_some());
        let at = self.find(cx, id).unwrap().center();
        self.visual(cx).simulate_click(at, Modifiers::none());
    }

    fn type_over(&self, cx: &mut TestAppContext, id: &str, text: &str) {
        self.click(cx, id);
        cx.simulate_keystrokes(self.window.into(), "cmd-a");
        if text.is_empty() {
            cx.simulate_keystrokes(self.window.into(), "backspace");
        } else {
            cx.simulate_input(self.window.into(), text);
        }
    }

    /// Reads from the tools' state.
    fn tools<T>(
        &self,
        cx: &mut TestAppContext,
        f: impl FnOnce(&naru_desktop::prefs::voice_tools::Tools) -> T,
    ) -> T {
        self.main.read_with(cx, |m, _| f(m.prefs().tools()))
    }

    /// Opens with the recorder as the output, and waits for the tools to have
    /// listed the saved model's voices.
    fn ready(&self, cx: &mut TestAppContext, rec: &Rec) {
        let factory = rec.factory();
        self.main.update(cx, |m, _| m.set_speech_output(factory));
        self.wait(cx, "the tools to load", |s, cx| {
            s.has(cx, "prefs-speech-test")
                && s.tools(cx, |t| t.ready() && t.listed_model().is_some())
        });
    }
}

fn fixture(cx: &mut TestAppContext) -> (tempfile::TempDir, Shell) {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("naru.db");
    Store::open(&db).unwrap();
    let shell = open(cx, &db, tmp.path());
    (tmp, shell)
}

#[gpui::test]
fn the_voice_test_plays_the_drafted_voice_stops_and_says_why_it_cannot(cx: &mut TestAppContext) {
    let (_turn, env) = setup();
    let (_tmp, shell) = fixture(cx);
    let rec = Rec::new();
    shell.ready(cx, &rec);

    // A name the save would refuse: nothing to audition, no request.
    shell.type_over(cx, "prefs-speech-voice", "no way");
    shell.wait(cx, "the voice error", |s, cx| {
        s.has(cx, "prefs-speech-voice-error")
    });
    shell.click(cx, "prefs-speech-test");
    cx.run_until_parked();
    assert!(env.requests("POST", "/v1/audio/speech").is_empty());
    assert_eq!(shell.tools(cx, |t| t.playing()), None);

    // The drafted voice, not the saved one: nothing was saved.
    shell.type_over(cx, "prefs-speech-voice", "af_heart");
    rec.hold.store(true, Ordering::SeqCst);
    shell.click(cx, "prefs-speech-test");
    shell.wait(cx, "the sample to sound", |s, cx| {
        s.tools(cx, |t| t.playing()) == Some((Slot::Test, true))
    });
    let said = env.requests("POST", "/v1/audio/speech");
    assert_eq!(said.len(), 1);
    let body: Value = serde_json::from_str(&said[0].body).unwrap();
    assert_eq!(body["voice"], "af_heart");
    assert_eq!(body["input"], naru::core::speech::SAMPLE);
    assert_eq!(body["model"], "default");
    // 2400 samples at 24 kHz into a 24 kHz output.
    assert!((2390..=2400).contains(&rec.samples()), "{}", rec.samples());
    assert!(!env.config.exists(), "the test saves nothing");

    // Pressing it again stops it: nothing is reported after.
    shell.click(cx, "prefs-speech-test");
    shell.wait(cx, "the sample to stop", |s, cx| {
        s.tools(cx, |t| t.playing()).is_none()
    });
    assert_eq!(shell.tools(cx, |t| t.play_error().map(String::from)), None);

    // Played to its end, it is over by itself.
    rec.hold.store(false, Ordering::SeqCst);
    shell.click(cx, "prefs-speech-test");
    shell.wait(cx, "the sample to end", |s, cx| {
        s.tools(cx, |t| t.playing()).is_none()
            && env.requests("POST", "/v1/audio/speech").len() == 2
    });
}

#[gpui::test]
fn leaving_the_voice_tab_or_settings_silences_the_voice_test(cx: &mut TestAppContext) {
    let (_turn, _env) = setup();
    let (_tmp, shell) = fixture(cx);
    let rec = Rec::new();
    shell.ready(cx, &rec);
    rec.hold.store(true, Ordering::SeqCst);
    for leave in ["settings-tab-hooks", "nav-kb"] {
        shell.click(cx, "prefs-speech-test");
        shell.wait(cx, "the sample to sound", |s, cx| {
            s.tools(cx, |t| t.playing()) == Some((Slot::Test, true))
        });
        shell.click(cx, leave);
        shell.wait(cx, "the sample to stop", |s, cx| {
            s.tools(cx, |t| t.playing()).is_none()
        });
        if leave == "settings-tab-hooks" {
            shell.click(cx, "settings-tab-voice");
            shell.wait(cx, "the voice tab", |s, cx| s.has(cx, "prefs-speech-test"));
        }
    }
}

#[gpui::test]
fn a_voice_test_that_cannot_open_the_device_says_so(cx: &mut TestAppContext) {
    let (_turn, env) = setup();
    let (_tmp, shell) = fixture(cx);
    let rec = Rec::new();
    shell.ready(cx, &rec);
    let refused: OutFactory = Arc::new(|| {
        Err("no output device named \"BlackHole 2ch\": nothing was opened".to_string())
    });
    shell.main.update(cx, |m, _| m.set_speech_output(refused));
    shell.click(cx, "prefs-speech-test");
    shell.wait(cx, "the failure", |s, cx| {
        s.has(cx, "prefs-speech-test-error")
    });
    assert_eq!(
        shell
            .tools(cx, |t| t.play_error().map(String::from))
            .as_deref(),
        Some("no output device named \"BlackHole 2ch\": nothing was opened")
    );
    assert_eq!(shell.tools(cx, |t| t.playing()), None);
    assert_eq!(rec.samples(), 0);
    let _ = env;
}

#[gpui::test]
fn a_cloned_voice_is_added_then_listed_exported_and_never_overwritten(cx: &mut TestAppContext) {
    let (_turn, env) = setup();
    let (tmp, shell) = fixture(cx);
    shell.ready(cx, &Rec::new());
    shell.wait(cx, "the clone form (the default model clones)", |s, cx| {
        s.has(cx, "prefs-clone-add")
    });
    let clip = tmp.path().join("amy.wav");
    std::fs::write(&clip, wav(480)).unwrap();

    // Not ready until a good name, a clip and a transcript are all there.
    shell.type_over(cx, "prefs-clone-name", "amy c");
    shell.wait(cx, "the name error", |s, cx| {
        s.has(cx, "prefs-clone-name-error")
    });
    shell.type_over(cx, "prefs-clone-name", "amy_c");
    shell.type_over(cx, "prefs-clone-path", &clip.display().to_string());
    shell.click(cx, "prefs-clone-add");
    cx.run_until_parked();
    assert!(
        env.requests("POST", "/v1/audio/voices").is_empty(),
        "no transcript yet"
    );
    shell.type_over(cx, "prefs-clone-text", "hello there");
    shell.click(cx, "prefs-clone-add");
    shell.wait(cx, "the added note", |s, cx| s.has(cx, "prefs-clone-note"));
    let added = env.requests("POST", "/v1/audio/voices");
    assert_eq!(added.len(), 1);
    assert!(added[0].body.contains("amy_c") && added[0].body.contains("hello there"));
    assert!(
        added[0].body.contains("name=\"model\"\r\n\r\nqwen"),
        "the model in force"
    );
    assert_eq!(
        shell
            .tools(cx, |t| t.clone_note().map(String::from))
            .as_deref(),
        Some("Added “amy_c” — pick it in the voice list above and save.")
    );
    // The voice list was refetched: it is offered, with its export.
    shell.wait(cx, "the voice offered", |s, cx| {
        s.has(cx, "prefs-speech-voice-choice-amy_c") && s.has(cx, "prefs-export-amy_c")
    });
    // Nothing was saved: the draft and the saved voice are as they were.
    assert!(!env.config.exists());

    // Export: a file in the downloads folder, never over one there.
    shell.click(cx, "prefs-export-amy_c");
    shell.wait(cx, "the export note", |s, cx| {
        s.has(cx, "prefs-export-note")
    });
    let file = env.downloads.join("amy_c.naru-voice.json");
    let saved: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(saved["format"], "naru-voice");
    assert_eq!(saved["name"], "amy_c");
    assert_eq!(saved["text"], "hello there");
    assert_eq!(saved["model"], "qwen");
    shell.click(cx, "prefs-export-amy_c");
    shell.wait(cx, "the second export", |_, _| {
        env.downloads.join("amy_c (1).naru-voice.json").exists()
    });
    assert!(std::fs::read(&file).unwrap().ends_with(b"}\n"));

    // A taken name is the daemon's refusal, shown; nothing is replaced.
    std::fs::write(&clip, wav(480)).unwrap();
    shell.type_over(cx, "prefs-clone-name", "amy_c");
    shell.type_over(cx, "prefs-clone-path", &clip.display().to_string());
    shell.type_over(cx, "prefs-clone-text", "again");
    shell.click(cx, "prefs-clone-add");
    shell.wait(cx, "the refusal", |s, cx| s.has(cx, "prefs-clone-error"));
    assert_eq!(
        shell
            .tools(cx, |t| t.clone_error().map(String::from))
            .as_deref(),
        Some("conflict: naru-audio refused the voice: voice exists")
    );
}

#[gpui::test]
fn a_voice_file_is_imported_under_a_new_name_and_one_for_another_model_is_refused(
    cx: &mut TestAppContext,
) {
    let (_turn, env) = setup();
    let (tmp, shell) = fixture(cx);
    shell.ready(cx, &Rec::new());
    let file = |name: &str, model: Value| {
        let path = tmp.path().join(format!("{name}.json"));
        std::fs::write(
            &path,
            json!({
                "format": "naru-voice", "version": 1, "name": name, "text": "good morning",
                "wav_base64": b64(&wav(240)), "model": model,
            })
            .to_string(),
        )
        .unwrap();
        path.display().to_string()
    };

    // A file that is not a voice file says so.
    let bad = tmp.path().join("bad.json");
    std::fs::write(&bad, "{\"format\": \"other\"}").unwrap();
    shell.type_over(cx, "prefs-import-path", &bad.display().to_string());
    shell.click(cx, "prefs-import-load");
    shell.wait(cx, "the parse error", |s, cx| {
        s.has(cx, "prefs-import-error")
    });
    assert!(
        shell
            .tools(cx, |t| t.import_error().map(String::from))
            .unwrap()
            .starts_with("That file is not a Naru voice file")
    );

    // One for another model: refused before any request.
    shell.type_over(cx, "prefs-import-path", &file("other_i", json!("kokoro")));
    shell.click(cx, "prefs-import-load");
    shell.wait(cx, "the model error", |s, cx| {
        s.has(cx, "prefs-import-model-error")
    });
    shell.click(cx, "prefs-import-go");
    cx.run_until_parked();
    assert!(env.requests("POST", "/v1/audio/voices").is_empty());

    // One for this model: its own name is offered, and may be changed.
    shell.type_over(cx, "prefs-import-path", &file("amy_i", json!("qwen")));
    shell.click(cx, "prefs-import-load");
    shell.wait(cx, "the file read", |s, cx| {
        s.tools(cx, |t| t.imported().map(|v| v.name.clone()))
            .as_deref()
            == Some("amy_i")
            && s.has(cx, "prefs-import-text")
    });
    assert!(!shell.has(cx, "prefs-import-model-error"));
    shell.type_over(cx, "prefs-import-name", "amy_i2");
    shell.click(cx, "prefs-import-go");
    shell.wait(cx, "the import note", |s, cx| {
        s.has(cx, "prefs-import-note")
    });
    let added = env.requests("POST", "/v1/audio/voices");
    assert_eq!(added.len(), 1);
    assert!(added[0].body.contains("amy_i2") && added[0].body.contains("good morning"));
    assert_eq!(
        shell
            .tools(cx, |t| t.import_note().map(String::from))
            .as_deref(),
        Some("Added “amy_i2” — pick it in the voice list above and save.")
    );
    assert!(
        shell.tools(cx, |t| t.imported().is_none()),
        "the form is cleared"
    );
    shell.wait(cx, "the new voice exportable", |s, cx| {
        s.has(cx, "prefs-export-amy_i2")
    });
}

#[gpui::test]
fn a_voice_is_designed_auditioned_kept_and_saved_as_a_clone(cx: &mut TestAppContext) {
    let (_turn, env) = setup();
    let (_tmp, shell) = fixture(cx);
    let rec = Rec::new();
    shell.ready(cx, &rec);
    shell.wait(cx, "the design panel", |s, cx| {
        s.has(cx, "prefs-design-description")
    });
    assert!(!shell.has(cx, "prefs-design-unavailable"));

    // Nothing to audition yet; a description enables it.
    shell.click(cx, "prefs-design-audition");
    cx.run_until_parked();
    assert!(env.requests("POST", "/v1/audio/speech").is_empty());
    shell.type_over(cx, "prefs-design-description", "a calm, warm voice");
    shell.click(cx, "prefs-design-audition");
    shell.wait(cx, "the audition", |s, cx| {
        s.has(cx, "prefs-design-keep") && s.has(cx, "prefs-design-play-sample")
    });
    let said = env.requests("POST", "/v1/audio/speech");
    let body: Value = serde_json::from_str(&said[0].body).unwrap();
    assert_eq!(body["instructions"], "a calm, warm voice");
    assert_eq!(body["input"], naru::core::speech::DESIGN_SAMPLE);
    assert_eq!(body["model"], "qwen");
    assert_eq!(body["stream"], false);
    // It sounded as it landed.
    shell.wait(cx, "the audition to sound", |_, _| rec.samples() >= 2390);

    // Keep: the reference script, in the same voice.
    shell.click(cx, "prefs-design-keep");
    shell.wait(cx, "the reference clip", |s, cx| {
        s.has(cx, "prefs-design-reference")
    });
    let said = env.requests("POST", "/v1/audio/speech");
    let body: Value = serde_json::from_str(&said.last().unwrap().body).unwrap();
    assert_eq!(body["input"], naru::core::speech::DESIGN_REFERENCE);
    assert_eq!(body["instructions"], "a calm, warm voice");
    // Re-roll is another take of the same.
    shell.click(cx, "prefs-design-reroll");
    shell.wait(cx, "the re-roll", |_, _| {
        env.requests("POST", "/v1/audio/speech").len() == 3
    });

    // Save it under a name, the reference script as its transcript.
    shell.type_over(cx, "prefs-design-name", "calm_d");
    shell.click(cx, "prefs-design-save");
    shell.wait(cx, "the saved note", |s, cx| s.has(cx, "prefs-design-note"));
    let added = env.requests("POST", "/v1/audio/voices");
    assert_eq!(added.len(), 1);
    assert!(added[0].body.contains("calm_d"));
    assert!(added[0].body.contains(naru::core::speech::DESIGN_REFERENCE));
    assert!(added[0].body.contains("name=\"model\"\r\n\r\nqwen"));
    assert_eq!(
        shell
            .tools(cx, |t| t.design_note().map(String::from))
            .as_deref(),
        Some("Added “calm_d” — pick it in the voice list above and save.")
    );
    shell.wait(cx, "the designed voice offered", |s, cx| {
        s.has(cx, "prefs-speech-voice-choice-calm_d") && s.has(cx, "prefs-export-calm_d")
    });
}

#[gpui::test]
fn the_panel_says_when_the_design_model_is_not_pulled_and_follows_the_drafted_model(
    cx: &mut TestAppContext,
) {
    let (_turn, env) = setup();
    env.stub.pulled.store(false, Ordering::SeqCst);
    let (_tmp, shell) = fixture(cx);
    shell.ready(cx, &Rec::new());
    shell.wait(cx, "the design panel", |s, cx| {
        s.has(cx, "prefs-design-description")
    });
    shell.wait(cx, "the unavailable note", |s, cx| {
        s.has(cx, "prefs-design-unavailable")
    });
    shell.type_over(cx, "prefs-design-description", "a voice");
    shell.click(cx, "prefs-design-audition");
    cx.run_until_parked();
    assert!(env.requests("POST", "/v1/audio/speech").is_empty());

    // A model that neither clones nor designs: neither is offered, and its
    // voice list is the one shown.
    shell.type_over(cx, "prefs-speech-model", "kokoro");
    shell.wait(cx, "the panels to go", |s, cx| {
        !s.has(cx, "prefs-clone-add")
            && !s.has(cx, "prefs-design-description")
            && s.tools(cx, |t| t.listed_model().map(String::from))
                .as_deref()
                == Some("kokoro")
    });
    assert!(shell.has(cx, "prefs-export-none"));
    assert!(shell.tools(cx, |t| t.cloned().is_empty()));
    // The test button follows it too: the list for "kokoro" is in.
    assert!(shell.has(cx, "prefs-speech-test"));
}
