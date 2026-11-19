//! Prints the mic mode naru-audio holds for the current live session, as
//! `{"session":N,"mode":"muted"}`, then exits (task 2896; the live check
//! `scripts/desktop-live-hub-live.sh` reads the mode through it). It joins
//! the session's conversation as a second `role: "control"` socket on
//! `$NARU_SERVE_URL/v1/audio/live` and takes the first `state`. Exit 1 when
//! there is no live session or no `state` within 5 s.
//!
//! `NARU_SERVE_URL` is the dev serve (`scripts/dev-env.sh`); the real
//! install's port is refused.

use futures::channel::mpsc::{TryRecvError, unbounded};
use naru_desktop::live::{MicEvent, MicLink, Snapshot, conversation, ws_url};
use naru_desktop::serve::{Serve, base_url};
use std::time::{Duration, Instant};

fn main() {
    let base = base_url();
    if base.ends_with(&format!(":{}", naru_desktop::guard::REAL_SERVE_PORT)) {
        eprintln!("live-mode: refusing the real install's serve ({base})");
        std::process::exit(1);
    }
    let serve = Serve::new(&base);
    let snapshot = serve
        .get("/api/live")
        .and_then(|v| serde_json::from_value::<Snapshot>(v).map_err(|e| e.to_string()));
    let session = match snapshot {
        Ok(Snapshot {
            session: Some(s), ..
        }) if s.is_live() => s.id,
        Ok(_) => {
            eprintln!("live-mode: no live session on {base}");
            std::process::exit(1);
        }
        Err(e) => {
            eprintln!("live-mode: {e}");
            std::process::exit(1);
        }
    };
    let (tx, mut events) = unbounded();
    let _link = MicLink::open(ws_url(&base), conversation(session), tx);
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        match events.try_recv() {
            Ok(MicEvent::State(mode)) => {
                println!("{}", serde_json::json!({"session": session, "mode": mode}));
                return;
            }
            Ok(MicEvent::Down) | Err(TryRecvError::Empty) => {
                std::thread::sleep(Duration::from_millis(50))
            }
            Ok(MicEvent::Error(why)) => {
                eprintln!("live-mode: naru-audio: {why}");
                std::process::exit(1);
            }
            Err(TryRecvError::Closed) => break,
        }
    }
    eprintln!("live-mode: no state from naru-audio within 5 s");
    std::process::exit(1);
}
