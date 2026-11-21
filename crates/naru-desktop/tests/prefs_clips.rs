//! Headless (GPUI TestPlatform) checks of the People section's clip recorder
//! and player (task 2963): "add clip" opens a recorder that captures through
//! the app's `Io` (a stand-in here, so no device is opened), stops by itself at
//! 12 s, refuses a near-silent take, and uploads a 16-bit 16 kHz WAV to the
//! daemon's clips route; a kept clip's "play" fetches its audio, decodes it and
//! plays it through the `Io`, and "stop" cuts it. One loopback stub plays
//! naru-audio and records what it was sent.
//!
//! Alone in its binary: the config file is process-wide (`NARU_CONFIG_FILE`).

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
use naru_desktop::prefs::people::{decode_wav, encode_wav};
use naru_desktop::prefs::voice_audio::{Out, OutFactory};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

/// naru-audio, as far as clips go.
struct Stub {
    /// `<METHOD> <path>` of every request.
    log: Mutex<Vec<String>>,
    /// The body of every clip POST.
    uploads: Mutex<Vec<Vec<u8>>>,
    /// Clips the person holds.
    clips: Mutex<Vec<Value>>,
}

/// The WAV the stub serves as a kept clip: 1 s at 8 kHz.
fn kept_clip() -> Vec<u8> {
    let pcm: Vec<i16> = (0..8000).map(|i| ((i % 40) * 100) as i16).collect();
    encode_wav(&pcm, 8_000)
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
        self.log.lock().unwrap().push(format!("{method} {path}"));
        const PEOPLE: &str = "/v1/audio/speaker/people";
        let (status, kind, body): (&str, &str, Vec<u8>) = match (method, path) {
            ("GET", PEOPLE) => (
                "200 OK",
                "application/json",
                json!({"model": "stub", "people": [{
                    "id": 5, "name": "Bob", "owner": false, "instance": null,
                    "clips": *self.clips.lock().unwrap(),
                }]})
                .to_string()
                .into_bytes(),
            ),
            ("POST", p) if p == format!("{PEOPLE}/5/clips") => {
                self.uploads.lock().unwrap().push(buf[head_end..].to_vec());
                self.clips.lock().unwrap().push(
                    json!({"id": 99, "created_at": 1_700_000_000, "seconds": 12.0, "has_audio": true}),
                );
                (
                    "201 Created",
                    "application/json",
                    json!({"id": 99}).to_string().into_bytes(),
                )
            }
            ("GET", p) if p == format!("{PEOPLE}/5/clips/51/audio") => {
                ("200 OK", "audio/wav", kept_clip())
            }
            _ => (
                "404 Not Found",
                "application/json",
                json!({"error": {"message": "no such route"}})
                    .to_string()
                    .into_bytes(),
            ),
        };
        let _ = write!(
            conn,
            "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        let _ = conn.write_all(&body);
    }
}

static ENV: OnceLock<Arc<Stub>> = OnceLock::new();
static TURN: Mutex<()> = Mutex::new(());

fn setup() -> (MutexGuard<'static, ()>, &'static Arc<Stub>) {
    let guard = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let stub = ENV.get_or_init(|| {
        let dir = Box::leak(Box::new(tempfile::tempdir().unwrap()));
        let stub = Arc::new(Stub {
            log: Mutex::new(Vec::new()),
            uploads: Mutex::new(Vec::new()),
            clips: Mutex::new(Vec::new()),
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
            std::env::set_var("NARU_CONFIG_FILE", dir.path().join("config.json"));
            std::env::set_var("NARU_HOME", dir.path().join("home"));
        }
        stub
    });
    stub.log.lock().unwrap().clear();
    stub.uploads.lock().unwrap().clear();
    stub.clips.lock().unwrap().clear();
    (guard, stub)
}

/// A microphone that hears a steady tone of `amp`, five times faster than real
/// time (4000 samples per 50 ms poll), and a speaker that keeps what it was
/// given.
struct Fake {
    amp: i16,
    played: Arc<Mutex<Vec<(usize, u32)>>>,
}

impl Io for Fake {
    fn captured(&mut self) -> Vec<i16> {
        (0..4000)
            .map(|i| if i % 2 == 0 { self.amp } else { -self.amp })
            .collect()
    }
    fn play(&mut self, pcm: &[i16], rate: u32) {
        self.played.lock().unwrap().push((pcm.len(), rate));
    }
    fn played_reference(&mut self) -> Vec<i16> {
        Vec::new()
    }
    fn queued(&self) -> usize {
        0
    }
    fn played_secs(&self) -> f64 {
        0.0
    }
    fn reset(&mut self) {}
}

type Played = Arc<Mutex<Vec<(usize, u32)>>>;

fn fake(amp: i16) -> (IoFactory, Played) {
    let played = Arc::new(Mutex::new(Vec::new()));
    let seen = played.clone();
    let factory: IoFactory = Arc::new(move || {
        Ok(Box::new(Fake {
            amp,
            played: seen.clone(),
        }) as Box<dyn Io>)
    });
    (factory, played)
}

/// A speaker at 16 kHz that keeps what it was given and, while `hold` is set,
/// never finishes playing it.
struct Speaker {
    pushed: Arc<Mutex<Vec<usize>>>,
    hold: Arc<AtomicBool>,
}

impl Out for Speaker {
    fn rate(&self) -> u32 {
        16_000
    }
    fn push(&mut self, samples: &[f32]) {
        self.pushed.lock().unwrap().push(samples.len());
    }
    fn queued(&self) -> usize {
        usize::from(self.hold.load(Ordering::SeqCst))
    }
}

/// An output over `Speaker` and an input factory that counts how often the
/// microphone is opened (clip playback must never).
type Rig = (
    OutFactory,
    Arc<Mutex<Vec<usize>>>,
    Arc<AtomicBool>,
    IoFactory,
    Arc<AtomicUsize>,
);

fn speaker() -> Rig {
    let pushed = Arc::new(Mutex::new(Vec::new()));
    let hold = Arc::new(AtomicBool::new(false));
    let (p, h) = (pushed.clone(), hold.clone());
    let out: OutFactory = Arc::new(move || {
        Ok(Box::new(Speaker {
            pushed: p.clone(),
            hold: h.clone(),
        }) as Box<dyn Out>)
    });
    let opened = Arc::new(AtomicUsize::new(0));
    let o = opened.clone();
    let io: IoFactory = Arc::new(move || {
        o.fetch_add(1, Ordering::SeqCst);
        Err("the microphone must not be opened to play a clip".to_string())
    });
    (out, pushed, hold, io, opened)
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
            h: 5000.,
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
            // The recorder's and player's ticks are timers on the test clock.
            cx.executor().advance_clock(Duration::from_millis(150));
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

    fn set_io(&self, cx: &mut TestAppContext, io: IoFactory) {
        self.main.update(cx, |m, _| m.set_clip_io(io));
    }

    fn recorder(&self, cx: &mut TestAppContext) -> Option<u64> {
        self.main
            .read_with(cx, |m, _| m.prefs().people().recorder_person())
    }

    fn playing(&self, cx: &mut TestAppContext) -> Option<(u64, u64)> {
        self.main.read_with(cx, |m, _| m.prefs().people().playing())
    }
}

fn start(cx: &mut TestAppContext, tmp: &tempfile::TempDir, stub: &Stub, kept: bool) -> Shell {
    if kept {
        stub.clips.lock().unwrap().push(
            json!({"id": 51, "created_at": 1_700_000_000, "seconds": 1.0, "has_audio": true}),
        );
    }
    let db = tmp.path().join("naru.db");
    Store::open(&db).unwrap();
    let shell = open(cx, &db, tmp.path());
    shell.wait(cx, "the library", |s, cx| s.has(cx, "prefs-person-5"));
    shell
}

#[gpui::test]
fn a_clip_is_recorded_stopped_by_itself_and_uploaded_as_a_16k_wav(cx: &mut TestAppContext) {
    let (_turn, stub) = setup();
    let tmp = tempfile::tempdir().unwrap();
    let shell = start(cx, &tmp, stub, false);
    let (io, _) = fake(8000);
    shell.set_io(cx, io);

    shell.click(cx, "prefs-person-5-add-clip");
    shell.wait(cx, "the recorder", |s, cx| {
        s.has(cx, "prefs-rec-start") && s.recorder(cx) == Some(5)
    });
    // Nothing is captured until "record".
    assert!(!shell.has(cx, "prefs-rec-clock"));
    // One recorder at a time.
    assert!(shell.has(cx, "prefs-person-5-add-clip"));
    shell.click(cx, "prefs-rec-start");
    shell.wait(cx, "the clock and the meter", |s, cx| {
        s.has(cx, "prefs-rec-clock")
            && s.has(cx, "prefs-rec-meter")
            && s.has(cx, "prefs-rec-script")
    });
    // Stops by itself at 12 s: a take of 12 s, loud enough.
    shell.wait(cx, "the take", |s, cx| s.has(cx, "prefs-rec-take"));
    assert!(!shell.has(cx, "prefs-rec-short") && !shell.has(cx, "prefs-rec-silent"));
    shell.click(cx, "prefs-rec-save");
    shell.wait(cx, "the upload and the clip listed", |s, cx| {
        !stub.uploads.lock().unwrap().is_empty()
            && s.has(cx, "prefs-clip-5-99")
            && s.recorder(cx).is_none()
    });
    let body = stub.uploads.lock().unwrap()[0].clone();
    let at = body
        .windows(4)
        .position(|w| w == b"RIFF")
        .expect("a WAV in the multipart body");
    let text = String::from_utf8_lossy(&body[..at]).to_string();
    assert!(
        text.contains("name=\"file\"") && text.contains("audio/wav"),
        "{text}"
    );
    let (pcm, rate) = decode_wav(&body[at..]).expect("a decodable WAV");
    assert_eq!(rate, 16_000);
    assert!(pcm.len() >= 12 * 16_000, "{} samples", pcm.len());
    assert!(pcm.contains(&8000));
    assert!(
        stub.log
            .lock()
            .unwrap()
            .iter()
            .any(|l| l == "POST /v1/audio/speaker/people/5/clips")
    );
}

#[gpui::test]
fn a_near_silent_take_cannot_be_saved_and_cancel_closes_the_recorder(cx: &mut TestAppContext) {
    let (_turn, stub) = setup();
    let tmp = tempfile::tempdir().unwrap();
    let shell = start(cx, &tmp, stub, false);
    let (io, _) = fake(0);
    shell.set_io(cx, io);

    shell.click(cx, "prefs-person-5-add-clip");
    shell.click(cx, "prefs-rec-start");
    shell.wait(cx, "the silent take", |s, cx| {
        s.has(cx, "prefs-rec-take") && s.has(cx, "prefs-rec-silent")
    });
    // Save is dimmed: a click uploads nothing.
    shell.click(cx, "prefs-rec-save");
    cx.run_until_parked();
    std::thread::sleep(Duration::from_millis(300));
    assert!(stub.uploads.lock().unwrap().is_empty());
    assert!(shell.has(cx, "prefs-rec-redo"));

    shell.click(cx, "prefs-rec-cancel");
    shell.wait(cx, "the recorder closed", |s, cx| {
        s.recorder(cx).is_none() && !s.has(cx, "prefs-rec-take")
    });
    assert!(stub.uploads.lock().unwrap().is_empty());
}

#[gpui::test]
fn a_device_that_will_not_open_is_reported_and_a_kept_clip_plays(cx: &mut TestAppContext) {
    let (_turn, stub) = setup();
    let tmp = tempfile::tempdir().unwrap();
    let shell = start(cx, &tmp, stub, true);

    // No device: the recorder says so and stays open for another try.
    let refuse: IoFactory = Arc::new(|| Err("no input device named BlackHole 2ch".to_string()));
    shell.set_io(cx, refuse);
    shell.click(cx, "prefs-person-5-add-clip");
    shell.click(cx, "prefs-rec-start");
    shell.wait(cx, "the microphone problem", |s, cx| {
        s.has(cx, "prefs-rec-problem") && s.has(cx, "prefs-rec-start")
    });
    shell.click(cx, "prefs-rec-cancel");
    shell.wait(cx, "closed", |s, cx| s.recorder(cx).is_none());

    // Play: the clip's audio is fetched, decoded at its own rate, resampled to
    // the speaker's and played, without opening the microphone.
    let (out, pushed, _hold, io, opened) = speaker();
    shell.set_io(cx, io);
    shell.main.update(cx, |m, _| m.set_clip_out(out));
    assert!(shell.has(cx, "prefs-clip-5-51-play"));
    shell.click(cx, "prefs-clip-5-51-play");
    shell.wait(cx, "the clip played", |_, _| {
        !pushed.lock().unwrap().is_empty()
    });
    // 8000 samples at 8 kHz into a 16 kHz speaker.
    assert!(
        (15_900..=16_100).contains(&pushed.lock().unwrap()[0]),
        "{:?}",
        pushed.lock().unwrap()
    );
    assert_eq!(opened.load(Ordering::SeqCst), 0, "playback opened capture");
    assert!(
        stub.log
            .lock()
            .unwrap()
            .iter()
            .any(|l| l == "GET /v1/audio/speaker/people/5/clips/51/audio")
    );
    // The fake finishes at once, so the button is "play" again.
    shell.wait(cx, "playing over", |s, cx| s.playing(cx).is_none());
}

#[gpui::test]
fn leaving_the_voice_tab_stops_a_playing_clip_and_closes_the_recorder(cx: &mut TestAppContext) {
    let (_turn, stub) = setup();
    let tmp = tempfile::tempdir().unwrap();
    let shell = start(cx, &tmp, stub, true);
    let (out, pushed, hold, _io, _opened) = speaker();
    let (io, _) = fake(8000);
    shell.set_io(cx, io);
    shell.main.update(cx, |m, _| m.set_clip_out(out));

    // A clip still sounding is silenced by leaving the tab.
    hold.store(true, Ordering::SeqCst);
    shell.click(cx, "prefs-clip-5-51-play");
    shell.wait(cx, "the clip sounding", |s, cx| {
        s.playing(cx) == Some((5, 51)) && !pushed.lock().unwrap().is_empty()
    });
    shell.click(cx, "settings-tab-hooks");
    shell.wait(cx, "it to stop", |s, cx| s.playing(cx).is_none());

    // So is a recorder that is capturing.
    shell.click(cx, "settings-tab-voice");
    shell.click(cx, "prefs-person-5-add-clip");
    shell.click(cx, "prefs-rec-start");
    shell.wait(cx, "the clock", |s, cx| s.has(cx, "prefs-rec-clock"));
    shell.click(cx, "nav-kb");
    shell.wait(cx, "the recorder to close", |s, cx| {
        s.recorder(cx).is_none()
    });
}
