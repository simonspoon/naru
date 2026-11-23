//! The live audio socket (task 2896, part B): `role: "audio"` on serve's
//! `/v1/audio/live` proxy (naru-audio `docs/live-protocol.md`), in the same
//! conversation as the mic control socket, on its own thread.
//!
//! It streams what the [`Io`] captured as 16 kHz s16le (typed frames: a type
//! byte `0x00`, then samples), turns `utterance` events into [`AudioEvent::Utterance`], and
//! speaks on request: a `speak` frame, the `speak_audio` chunks played through
//! the [`Io`] while `agent_speaking` is true, the played audio streamed back as
//! the `0x01` speaker reference, then [`AudioEvent::Played`]. One speak runs at
//! a time; a cancel stops the playback and sends `agent_speaking: false`.
//! The devices are the [`Io`]'s (see `devices.rs` for the safety rule), made
//! on this thread before anything is dialled.

use base64::Engine as _;
use futures::channel::mpsc::UnboundedSender;
use serde_json::{Value, json};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};
use tungstenite::{Error, Message, WebSocket};

/// The capture / playback device pair, as the socket thread uses it.
pub trait Io {
    /// Mono 16 kHz s16 captured since the last call.
    fn captured(&mut self) -> Vec<i16>;
    /// Queues mono `pcm` at `rate` for playing.
    fn play(&mut self, pcm: &[i16], rate: u32);
    /// What was played since the last call, mono 16 kHz: the echo reference.
    fn played_reference(&mut self) -> Vec<i16>;
    /// Frames queued and not yet played.
    fn queued(&self) -> usize;
    /// Seconds of audio actually played since the last [`Io::reset`].
    fn played_secs(&self) -> f64;
    /// Drops what is queued and restarts the played clock.
    fn reset(&mut self);
}

/// Makes the [`Io`], on the socket thread. `devices::open_default` in the app.
pub type IoFactory = Arc<dyn Fn() -> Result<Box<dyn Io>, String> + Send + Sync>;

#[derive(Debug, PartialEq)]
pub enum AudioEvent {
    /// Devices open and naru-audio answered `ready`: audio is flowing.
    Ready,
    /// The devices or the socket failed; the link is over.
    Failed(String),
    /// naru-audio heard the person say this.
    Utterance(String),
    /// naru-audio's VAD opened (`true`) or closed (`false`) a speech segment.
    Speech(bool),
    /// naru-audio dropped an ended segment (no `utterance` will come for it).
    Dropped,
    /// A speak is sounding: seconds played so far and, once the last chunk is
    /// in, the total.
    Progress {
        turn: i64,
        elapsed: f64,
        duration: Option<f64>,
    },
    /// The speak finished sounding.
    Played(i64),
    /// naru-audio cut the speak (a newer one, or it gave up): nothing was
    /// said to the end, so the turn is not marked played.
    Cancelled(i64),
    /// naru-audio refused or failed something that leaves the socket open.
    Error(String),
}

enum Cmd {
    Speak { turn: i64, text: String },
    Cancel,
}

/// A running audio socket; dropping it cancels any speak and closes it.
pub struct AudioLink {
    cmds: mpsc::Sender<Cmd>,
    stop: Arc<AtomicBool>,
}

impl AudioLink {
    pub fn open(
        url: String,
        conversation: String,
        mode: String,
        factory: IoFactory,
        events: UnboundedSender<AudioEvent>,
    ) -> AudioLink {
        let (cmds, wanted) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        std::thread::spawn(move || {
            if let Err(why) = run(
                &url,
                &conversation,
                &mode,
                &factory,
                &events,
                &wanted,
                &flag,
            ) && !flag.load(Ordering::SeqCst)
            {
                let _ = events.unbounded_send(AudioEvent::Failed(why));
            }
        });
        AudioLink { cmds, stop }
    }

    /// Speaks `text` as turn `turn` (a newer one replaces a running one).
    pub fn speak(&self, turn: i64, text: &str) {
        let _ = self.cmds.send(Cmd::Speak {
            turn,
            text: text.to_string(),
        });
    }

    pub fn cancel(&self) {
        let _ = self.cmds.send(Cmd::Cancel);
    }
}

impl Drop for AudioLink {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

// ---- protocol, pure -----------------------------------------------------

/// The `start` frame of an audio socket.
pub fn start_message(conversation: &str, mode: &str) -> String {
    json!({
        "type": "start", "role": "audio", "conversation": conversation, "mode": mode,
        "rate": 16000, "format": "s16le", "typed_frames": true, "partials": false,
    })
    .to_string()
}

/// A typed binary frame: `0x00` microphone or `0x01` speaker reference, then
/// s16le samples.
pub fn typed_frame(kind: u8, pcm: &[i16]) -> Vec<u8> {
    let mut frame = Vec::with_capacity(1 + pcm.len() * 2);
    frame.push(kind);
    for s in pcm {
        frame.extend_from_slice(&s.to_le_bytes());
    }
    frame
}

pub const MIC: u8 = 0x00;
pub const REFERENCE: u8 = 0x01;

/// What an audio socket needs from naru-audio's events.
#[derive(Debug, PartialEq)]
pub enum Event {
    Ready,
    Utterance(String),
    Speech(bool),
    Dropped,
    Chunk {
        id: String,
        rate: u32,
        pcm: Vec<i16>,
        last: bool,
        cancelled: bool,
    },
    Error {
        /// The speak it is about, when it is about one.
        id: Option<String>,
        message: String,
        fatal: bool,
    },
    Other,
}

pub fn parse_event(text: &str) -> Event {
    let Ok(v) = serde_json::from_str::<Value>(text) else {
        return Event::Other;
    };
    match v["type"].as_str() {
        Some("ready") => Event::Ready,
        Some("utterance") => Event::Utterance(v["text"].as_str().unwrap_or_default().to_string()),
        Some("speech") => Event::Speech(v["active"].as_bool().unwrap_or(false)),
        // A clearing partial is how a dropped segment is answered.
        Some("partial") if v["text"].as_str() == Some("") => Event::Dropped,
        Some("speak_audio") => {
            let data = v["data"].as_str().unwrap_or_default();
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(data)
                .unwrap_or_default();
            Event::Chunk {
                id: v["id"].as_str().unwrap_or_default().to_string(),
                rate: v["rate"].as_u64().unwrap_or(16000) as u32,
                pcm: bytes
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|b| i16::from_le_bytes(*b))
                    .collect(),
                last: v["final"].as_bool().unwrap_or(false),
                cancelled: v["cancelled"].as_bool().unwrap_or(false),
            }
        }
        Some("error") => Event::Error {
            id: v["id"].as_str().map(str::to_string),
            message: format!(
                "{}: {}",
                v["code"].as_str().unwrap_or("error"),
                v["message"].as_str().unwrap_or("no message")
            ),
            fatal: v["fatal"].as_bool() == Some(true),
        },
        _ => Event::Other,
    }
}

// ---- the socket ---------------------------------------------------------

/// Connects a plain WebSocket to `url` (`ws://host:port/path`), with the
/// handshake timeout set; the caller sets its own read timeout after.
pub fn dial(url: &str) -> Result<WebSocket<TcpStream>, String> {
    let host = url
        .split_once("://")
        .map_or(url, |(_, rest)| rest)
        .split('/')
        .next()
        .unwrap_or_default();
    let addr = host
        .to_socket_addrs()
        .map_err(|e| format!("{host}: {e}"))?
        .next()
        .ok_or_else(|| format!("{host}: no address"))?;
    let stream = TcpStream::connect_timeout(&addr, Duration::from_secs(3))
        .map_err(|e| format!("{host}: {e}"))?;
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .and_then(|()| stream.set_write_timeout(Some(Duration::from_secs(5))))
        .map_err(|e| e.to_string())?;
    let (ws, _) = tungstenite::client(url, stream).map_err(|e| e.to_string())?;
    Ok(ws)
}

/// The speak being played.
struct Speaking {
    turn: i64,
    /// naru-audio's id for it: the turn id as a decimal string.
    id: String,
    started: bool,
    last_seen: bool,
    /// Samples queued so far, at `rate`.
    queued: u64,
    rate: u32,
}

const FRAME: usize = 1600; // 100 ms at 16 kHz
const PROGRESS_EVERY: Duration = Duration::from_millis(100);

fn send_json(ws: &mut WebSocket<TcpStream>, v: Value) -> Result<(), String> {
    ws.send(Message::text(v.to_string()))
        .map_err(|e| e.to_string())
}

fn run(
    url: &str,
    conversation: &str,
    mode: &str,
    factory: &IoFactory,
    events: &UnboundedSender<AudioEvent>,
    wanted: &mpsc::Receiver<Cmd>,
    stop: &AtomicBool,
) -> Result<(), String> {
    // Devices first: if they cannot be opened (the safety rule, a missing
    // device) nothing is dialled and nothing was captured.
    let mut io = factory()?;
    let mut ws = dial(url)?;
    ws.get_ref()
        .set_read_timeout(Some(Duration::from_millis(15)))
        .map_err(|e| e.to_string())?;
    ws.send(Message::text(start_message(conversation, mode)))
        .map_err(|e| e.to_string())?;
    let (mut ready, mut speaking): (bool, Option<Speaking>) = (false, None);
    let mut pending: Vec<i16> = Vec::new();
    let mut last_progress = Instant::now();
    let cancel = |io: &mut Box<dyn Io>,
                  ws: &mut WebSocket<TcpStream>,
                  speaking: &mut Option<Speaking>|
     -> Result<(), String> {
        io.reset();
        // Any speak in flight, started or not: the mic must not stay shut.
        if speaking.take().is_some() {
            send_json(ws, json!({"type": "agent_speaking", "value": false}))?;
        }
        Ok(())
    };
    loop {
        if stop.load(Ordering::SeqCst) {
            let _ = cancel(&mut io, &mut ws, &mut speaking);
            let _ = ws.close(None);
            let _ = ws.flush();
            return Ok(());
        }
        while let Ok(cmd) = wanted.try_recv() {
            match cmd {
                Cmd::Cancel => cancel(&mut io, &mut ws, &mut speaking)?,
                Cmd::Speak { turn, text } if ready => {
                    cancel(&mut io, &mut ws, &mut speaking)?;
                    let id = turn.to_string();
                    send_json(&mut ws, json!({"type": "speak", "id": id, "text": text}))?;
                    speaking = Some(Speaking {
                        turn,
                        id,
                        started: false,
                        last_seen: false,
                        queued: 0,
                        rate: 16000,
                    });
                }
                Cmd::Speak { .. } => {}
            }
        }
        // Capture before ready is dropped: it is not part of any utterance.
        let heard = io.captured();
        if ready {
            pending.extend(heard);
            while pending.len() >= FRAME {
                let frame: Vec<i16> = pending.drain(..FRAME).collect();
                ws.send(Message::binary(typed_frame(MIC, &frame)))
                    .map_err(|e| e.to_string())?;
            }
            let reference = io.played_reference();
            for piece in reference.chunks(8000) {
                ws.send(Message::binary(typed_frame(REFERENCE, piece)))
                    .map_err(|e| e.to_string())?;
            }
        }
        match ws.read() {
            Ok(Message::Text(text)) => match parse_event(text.as_str()) {
                Event::Ready => {
                    ready = true;
                    let _ = events.unbounded_send(AudioEvent::Ready);
                }
                Event::Utterance(text) => {
                    let _ = events.unbounded_send(AudioEvent::Utterance(text));
                }
                Event::Speech(active) => {
                    let _ = events.unbounded_send(AudioEvent::Speech(active));
                }
                Event::Dropped => {
                    let _ = events.unbounded_send(AudioEvent::Dropped);
                }
                Event::Chunk {
                    id,
                    rate,
                    pcm,
                    last,
                    cancelled,
                } => {
                    if let Some(s) = speaking.as_mut().filter(|s| s.id == id) {
                        if cancelled {
                            let turn = s.turn;
                            cancel(&mut io, &mut ws, &mut speaking)?;
                            let _ = events.unbounded_send(AudioEvent::Cancelled(turn));
                        } else {
                            if !pcm.is_empty() {
                                if !s.started {
                                    io.reset();
                                    s.started = true;
                                    send_json(
                                        &mut ws,
                                        json!({"type": "agent_speaking", "value": true}),
                                    )?;
                                }
                                io.play(&pcm, rate);
                                s.queued += pcm.len() as u64;
                                s.rate = rate;
                            }
                            s.last_seen |= last;
                        }
                    }
                }
                Event::Error { id, message, fatal } => {
                    eprintln!("naru-desktop: naru-audio: {message}");
                    if fatal {
                        return Err(format!("naru-audio: {message}"));
                    }
                    let ours = speaking.as_ref().map(|s| s.id.as_str());
                    match id.as_deref() {
                        // About a speak that is not the current one: stale.
                        Some(id) if Some(id) != ours => {}
                        Some(_) => {
                            cancel(&mut io, &mut ws, &mut speaking)?;
                            let _ = events.unbounded_send(AudioEvent::Error(message));
                        }
                        None => {
                            let _ = events.unbounded_send(AudioEvent::Error(message));
                        }
                    }
                }
                Event::Other => {}
            },
            Ok(Message::Close(_)) => return Err("closed by naru-audio".to_string()),
            Ok(_) => {}
            Err(Error::Io(e))
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) => {}
            Err(e) => return Err(e.to_string()),
        }
        // A speak that ended with no audio at all has nothing to say: done,
        // and marked played (so it is not asked for again).
        if let Some(s) = &speaking
            && s.last_seen
            && !s.started
        {
            let turn = s.turn;
            speaking = None;
            let _ = events.unbounded_send(AudioEvent::Played(turn));
        }
        if let Some(s) = &speaking
            && s.started
        {
            let finished = s.last_seen && io.queued() == 0;
            if finished || last_progress.elapsed() >= PROGRESS_EVERY {
                last_progress = Instant::now();
                let duration = s
                    .last_seen
                    .then(|| s.queued as f64 / f64::from(s.rate.max(1)));
                let _ = events.unbounded_send(AudioEvent::Progress {
                    turn: s.turn,
                    elapsed: io.played_secs(),
                    duration,
                });
            }
            if finished {
                let turn = s.turn;
                speaking = None;
                send_json(&mut ws, json!({"type": "agent_speaking", "value": false}))?;
                let _ = events.unbounded_send(AudioEvent::Played(turn));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_start_frame_asks_for_typed_16k_audio_in_the_conversation() {
        let v: Value = serde_json::from_str(&start_message("5", "live")).unwrap();
        assert_eq!(
            v,
            json!({"type":"start","role":"audio","conversation":"5","mode":"live",
                   "rate":16000,"format":"s16le","typed_frames":true,"partials":false})
        );
    }

    #[test]
    fn typed_frames_lead_with_their_type_and_carry_s16le() {
        assert_eq!(typed_frame(MIC, &[1, -2]), [0x00, 1, 0, 0xfe, 0xff]);
        assert_eq!(typed_frame(REFERENCE, &[]), [0x01]);
    }

    #[test]
    fn events_parse() {
        assert_eq!(parse_event(r#"{"type":"ready"}"#), Event::Ready);
        assert_eq!(
            parse_event(r#"{"type":"utterance","id":0,"text":"hi there"}"#),
            Event::Utterance("hi there".into())
        );
        let data = base64::engine::general_purpose::STANDARD.encode([1u8, 0, 0xff, 0xff]);
        assert_eq!(
            parse_event(&format!(
                r#"{{"type":"speak_audio","id":"7","seq":0,"rate":24000,"final":false,"data":"{data}"}}"#
            )),
            Event::Chunk {
                id: "7".into(),
                rate: 24000,
                pcm: vec![1, -1],
                last: false,
                cancelled: false
            }
        );
        assert_eq!(
            parse_event(
                r#"{"type":"speak_audio","id":"7","final":true,"cancelled":true,"data":""}"#
            ),
            Event::Chunk {
                id: "7".into(),
                rate: 16000,
                pcm: vec![],
                last: true,
                cancelled: true
            }
        );
        assert_eq!(
            parse_event(r#"{"type":"error","code":"c","message":"m","fatal":false,"id":"7"}"#),
            Event::Error {
                id: Some("7".into()),
                message: "c: m".into(),
                fatal: false
            }
        );
        assert_eq!(
            parse_event(r#"{"type":"speech","active":true,"at":1.5}"#),
            Event::Speech(true)
        );
        assert_eq!(
            parse_event(r#"{"type":"partial","segment":3,"text":""}"#),
            Event::Dropped
        );
        assert_eq!(
            parse_event(r#"{"type":"partial","segment":3,"text":"so"}"#),
            Event::Other
        );
        assert_eq!(parse_event(r#"{"type":"level"}"#), Event::Other);
    }
}
