//! The live hub (task 2896, part A): the `live` route. What stays in serve is
//! reached through `serve::Serve` off the main thread, as the web Live page
//! does: `GET /api/live` polled for the session and its turns, `POST
//! /api/live` to start, `DELETE /api/live` to end and `POST
//! /api/live/utterance` to send a typed line (no `client`, so serve never
//! refuses it for another browser holding the speaker claim).
//!
//! The mic mute is naru-audio's (`docs/live.md`, "The mic control client"): a
//! `role: "control"` socket on serve's `/v1/audio/live` proxy, `conversation`
//! = the live session id, on its own thread ([`MicLink`]). A press sends only
//! the intent (`{"type":"mode",..}`); what the switch shows is the server's
//! `state`, and a `state` whose `seq` is not above the last since `ready` is
//! ignored. The shell's global shortcut ([`crate::hotkey`]) toggles the same
//! intent. Nothing here touches a microphone or a speaker.

mod chat;
mod hold;
mod pen;

pub use chat::sync_focus;

use crate::Main;
use crate::audio::{AudioEvent, AudioLink, IoFactory};
use crate::caption;
use crate::icons::Glyph;
use crate::inbox::{button, icon_button};
use crate::panels::{tagged, tip};
use crate::panes::Pane;
use crate::serve::Serve;
use crate::theme::{self, tokens};
use crate::whiteboard::{self, Board, Surface, SurfaceFactory};
use futures::StreamExt as _;
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use futures::{FutureExt as _, select_biased};
use gpui::AppContext as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Context, Div, Entity, InteractiveElement, IntoElement, ParentElement, Role,
    ScrollHandle, StatefulInteractiveElement, Styled, Subscription, Task, WeakEntity, Window, div,
    img, px, relative,
};
use gpui_component::ActiveTheme;
use gpui_component::input::{InputEvent, InputState};
use gpui_component::text::TextView;
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::Duration;

pub const ROUTE: &str = "live";

/// Where the client id lives in `Layout::panels`.
const CLIENT_KEY: &str = "liveClient";

/// How often `GET /api/live` is polled (the web page polls every 2 s).
pub const POLL: Duration = Duration::from_millis(1500);

/// naru-audio's live socket on serve's proxy.
const AUDIO_PATH: &str = "/v1/audio/live";

/// First wait before a dropped control socket reconnects, doubled up to the cap.
const BACKOFF_FIRST: Duration = Duration::from_millis(500);
const BACKOFF_CAP: Duration = Duration::from_secs(5);

// ---- what serve answers -------------------------------------------------

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Session {
    pub id: i64,
    #[serde(default)]
    pub status: String,
    /// The job id (or `run:<job>` receipt) of the agent driving the
    /// conversation, which the Agents pane pins as its live card.
    #[serde(default)]
    pub agent_id: Option<String>,
    /// The client id holding the speaker claim, if any (serve nulls a stale one).
    #[serde(default)]
    pub speaker: Option<String>,
    /// The host's ambient verdict (`null` until a host has reported).
    #[serde(default)]
    pub ambient: Option<bool>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Turn {
    pub id: i64,
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub played_at: Option<String>,
    /// The person's pasted picture or board ink (a PNG serve hands out at
    /// `/api/live/turns/<id>/ink`), when the turn carries one.
    #[serde(default)]
    pub image_path: Option<String>,
}

/// The part of `GET /api/live` the screen uses.
#[derive(Debug, Deserialize)]
pub struct Snapshot {
    #[serde(default)]
    pub session: Option<Session>,
    #[serde(default)]
    pub turns: Vec<Turn>,
    /// The session's boards, bodiless, oldest first.
    #[serde(default)]
    pub boards: Vec<Board>,
    /// The driving agent's occupied context, for the header's readout.
    #[serde(default)]
    pub context_tokens: Option<i64>,
    /// Why the agent's run is over while the session is still live.
    #[serde(default)]
    pub agent_ended: Option<String>,
}

/// A header press in flight (the web's `LivePending`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pending {
    Start,
    Stop,
}

// ---- pure logic ---------------------------------------------------------

impl Session {
    pub fn is_live(&self) -> bool {
        self.status == "live"
    }
}

/// Who a turn is from, as the transcript labels it.
pub fn speaker(role: &str) -> &'static str {
    if role == "user" { "You" } else { "Naru" }
}

/// Adds `new` to `turns` and leaves them oldest first (by id) with no id
/// twice. Returns whether anything was added.
pub fn merge_turns(turns: &mut Vec<Turn>, new: Vec<Turn>) -> bool {
    let before = turns.len();
    for turn in new {
        if !turns.iter().any(|t| t.id == turn.id) {
            turns.push(turn);
        }
    }
    turns.sort_by_key(|t| t.id);
    turns.len() != before
}

/// The mic control socket's URL for a serve at `base`.
pub fn ws_url(base: &str) -> String {
    let base = base.trim_end_matches('/');
    let rest = base
        .strip_prefix("https://")
        .or_else(|| base.strip_prefix("http://"))
        .unwrap_or(base);
    let scheme = if base.starts_with("https://") {
        "wss"
    } else {
        "ws"
    };
    format!("{scheme}://{rest}{AUDIO_PATH}")
}

/// The conversation key naru-audio shares a mode across: the session id as a
/// decimal string (the same value the web page and naru-mac use).
pub fn conversation(session: i64) -> String {
    session.to_string()
}

/// The mode a press asks for: live mutes, anything else (muted, ambient,
/// idle) goes live.
pub fn toggle_target(mode: &str) -> &'static str {
    if mode == "live" { "muted" } else { "live" }
}

/// The first frame of a control socket. `mode` is what joining asks for: live
/// the first time (joining opens the microphone, as the page does), later the
/// last mode the server told. A conversation that already exists wins over it.
pub fn start_message(conversation: &str, mode: &str) -> String {
    json!({"type": "start", "role": "control", "conversation": conversation, "mode": mode})
        .to_string()
}

/// A mode intent frame.
pub fn mode_message(mode: &str) -> String {
    json!({"type": "mode", "mode": mode}).to_string()
}

/// What a control socket needs from naru-audio's events.
#[derive(Debug, PartialEq)]
pub enum Server {
    Ready,
    State {
        mode: String,
        seq: u64,
    },
    /// naru-audio's `error` event, as `code: message`.
    Error(String),
    Other,
}

pub fn parse_event(text: &str) -> Server {
    let Ok(v) = serde_json::from_str::<Value>(text) else {
        return Server::Other;
    };
    match v["type"].as_str() {
        Some("ready") => Server::Ready,
        Some("state") => match (v["mode"].as_str(), v["seq"].as_u64()) {
            (Some(mode), Some(seq)) => Server::State {
                mode: mode.to_string(),
                seq,
            },
            _ => Server::Other,
        },
        Some("error") => Server::Error(format!(
            "{}: {}",
            v["code"].as_str().unwrap_or("error"),
            v["message"].as_str().unwrap_or("no message")
        )),
        _ => Server::Other,
    }
}

/// The seq rule: a `state` counts only when its `seq` is above the last one
/// since `ready`.
#[derive(Default)]
pub struct SeqGate {
    last: u64,
}

impl SeqGate {
    /// A fresh `ready` forgets the last seq.
    pub fn ready(&mut self) {
        self.last = 0;
    }

    pub fn accept(&mut self, seq: u64) -> bool {
        if seq > self.last {
            self.last = seq;
            true
        } else {
            false
        }
    }
}

/// How old this client's claim may get before it is sent again (the web's
/// `SPEAKER_REFRESH_MS`).
pub const SPEAKER_REFRESH: Duration = Duration::from_secs(4);

/// Whether this client may say a turn: the conversation is unclaimed, or this
/// client holds the claim (`liveSpeaker.ts::maySpeak`).
pub fn may_speak(speaker: Option<&str>, client: &str) -> bool {
    speaker.is_none_or(|s| s == client)
}

/// Whether the claim is re-sent now: only while serve names this client as
/// the speaker, once its last claim is [`SPEAKER_REFRESH`] old.
pub fn needs_refresh(speaker: Option<&str>, client: &str, since_claim: Option<Duration>) -> bool {
    speaker == Some(client) && since_claim.is_none_or(|d| d >= SPEAKER_REFRESH)
}

/// Whether `turn` is one this client would speak now: Naru's, with words, not
/// yet played, newer than what was on the page when it joined (`cut`), and
/// while this client may speak.
pub fn speakable(turn: &Turn, speaker: Option<&str>, client: &str, cut: i64) -> bool {
    turn.role != "user"
        && !turn.text.trim().is_empty()
        && turn.played_at.is_none()
        && turn.id > cut
        && may_speak(speaker, client)
}

/// The next turn to speak: the oldest [`speakable`] one not already `handled`
/// (taken in hand, now or earlier).
pub fn next_speak<'a>(
    turns: &'a [Turn],
    speaker: Option<&str>,
    client: &str,
    cut: i64,
    handled: &std::collections::HashSet<i64>,
) -> Option<&'a Turn> {
    turns
        .iter()
        .find(|t| !handled.contains(&t.id) && speakable(t, speaker, client, cut))
}

/// A fresh client id: `desktop-` and 128 random bits (std's per-process random
/// hasher keys, so no extra crate).
pub fn new_client_id() -> String {
    use std::hash::{BuildHasher, Hasher};
    let part = || {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u128(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos()),
        );
        h.finish()
    };
    format!("desktop-{:016x}{:016x}", part(), part())
}

/// The mic as the app knows it.
#[derive(Clone, Debug, PartialEq)]
pub enum Mic {
    /// No `state` yet, or the socket is down.
    Connecting,
    Mode(String),
}

impl Mic {
    /// The accessibility label: `connecting`, or the mode (`live`, `muted`).
    pub fn label(&self) -> &str {
        match self {
            Mic::Connecting => "connecting",
            Mic::Mode(m) => m,
        }
    }
}

// ---- the control socket -------------------------------------------------

#[derive(Debug, PartialEq)]
pub enum MicEvent {
    /// The socket is down (or never came up); the mode is unknown.
    Down,
    /// naru-audio's current mode for the conversation.
    State(String),
    /// naru-audio refused or failed something (an `error` event).
    Error(String),
}

/// A control socket on its own thread, reconnecting with backoff; dropping it
/// closes the socket and ends the thread.
pub struct MicLink {
    intents: mpsc::Sender<String>,
    stop: Arc<AtomicBool>,
}

impl MicLink {
    /// Joins `conversation` through `url`; events arrive on `events`.
    pub fn open(url: String, conversation: String, events: UnboundedSender<MicEvent>) -> MicLink {
        let (intents, wanted) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        std::thread::spawn(move || run(&url, &conversation, &events, &wanted, &flag));
        MicLink { intents, stop }
    }

    /// Asks naru-audio for `mode`. The shown mode changes only on its `state`.
    pub fn send_mode(&self, mode: &str) {
        let _ = self.intents.send(mode.to_string());
    }
}

impl Drop for MicLink {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

/// Sleeps `total` in short steps, ending early when `stop` is set.
fn nap(total: Duration, stop: &AtomicBool) {
    let step = Duration::from_millis(50);
    let mut left = total;
    while !left.is_zero() && !stop.load(Ordering::SeqCst) {
        let this = step.min(left);
        std::thread::sleep(this);
        left -= this;
    }
}

fn run(
    url: &str,
    conversation: &str,
    events: &UnboundedSender<MicEvent>,
    wanted: &mpsc::Receiver<String>,
    stop: &AtomicBool,
) {
    let mut told: Option<String> = None;
    let mut backoff = BACKOFF_FIRST;
    let mut logged: Option<String> = None;
    while !stop.load(Ordering::SeqCst) {
        let why = connected(
            url,
            conversation,
            &mut told,
            &mut backoff,
            events,
            wanted,
            stop,
        );
        if stop.load(Ordering::SeqCst) {
            return;
        }
        // A server that stays down is said once, not at every retry.
        if let Err(why) = why
            && logged.as_ref() != Some(&why)
        {
            eprintln!("naru-desktop: mic socket: {why}");
            logged = Some(why);
        }
        if events.unbounded_send(MicEvent::Down).is_err() {
            return;
        }
        nap(backoff, stop);
        backoff = (backoff * 2).min(BACKOFF_CAP);
    }
}

/// One connection, until it drops (an `Err`) or `stop` is set (`Ok`).
fn connected(
    url: &str,
    conversation: &str,
    told: &mut Option<String>,
    backoff: &mut Duration,
    events: &UnboundedSender<MicEvent>,
    wanted: &mpsc::Receiver<String>,
    stop: &AtomicBool,
) -> Result<(), String> {
    use tungstenite::{Error, Message};
    let mut ws = crate::audio::dial(url)?;
    // Short reads, so intents and `stop` are noticed between frames.
    ws.get_ref()
        .set_read_timeout(Some(Duration::from_millis(100)))
        .map_err(|e| e.to_string())?;
    // An intent from before the drop is stale.
    while wanted.try_recv().is_ok() {}
    let start = start_message(conversation, told.as_deref().unwrap_or("live"));
    ws.send(Message::text(start)).map_err(|e| e.to_string())?;
    let mut gate = SeqGate::default();
    loop {
        if stop.load(Ordering::SeqCst) {
            let _ = ws.close(None);
            let _ = ws.flush();
            return Ok(());
        }
        while let Ok(mode) = wanted.try_recv() {
            ws.send(Message::text(mode_message(&mode)))
                .map_err(|e| e.to_string())?;
        }
        match ws.read() {
            Ok(Message::Text(text)) => match parse_event(text.as_str()) {
                Server::Ready => {
                    gate.ready();
                    *backoff = BACKOFF_FIRST;
                }
                Server::State { mode, seq } if gate.accept(seq) => {
                    *told = Some(mode.clone());
                    if events.unbounded_send(MicEvent::State(mode)).is_err() {
                        return Ok(());
                    }
                }
                Server::Error(why) => {
                    eprintln!("naru-desktop: naru-audio: {why}");
                    if events.unbounded_send(MicEvent::Error(why)).is_err() {
                        return Ok(());
                    }
                }
                _ => {}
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
    }
}

// ---- what `Main` holds --------------------------------------------------

/// The open control socket and what drains its events.
struct Link {
    session: i64,
    mic: MicLink,
    _events: Task<()>,
}

/// The open audio socket and what drains its events.
struct Audio {
    session: i64,
    link: AudioLink,
    _events: Task<()>,
}

/// The turn being spoken, as the playback clock reports it.
pub struct Speaking {
    pub turn: i64,
    pub elapsed: f64,
    pub duration: Option<f64>,
}

/// Lists the input and output devices a person may pick.
type DeviceLister = Arc<dyn Fn() -> (Vec<String>, Vec<String>) + Send + Sync>;

/// A turn's picture and its thumbnail size.
type TurnPicture = (Arc<gpui::Image>, (f32, f32));

pub struct Live {
    /// Set by [`Main::attach_live`]; without it nothing polls (the headless
    /// tests of the other screens never reach serve).
    pub(crate) serve: Option<Serve>,
    /// `None` until the first poll answers.
    session: Option<Option<Session>>,
    turns: Vec<Turn>,
    /// The session `turns` belong to.
    turns_session: Option<i64>,
    mic: Mic,
    link: Option<Link>,
    /// This client's id for the speaker claim (`desktop-<random>`), loaded or
    /// made on the first join and kept in the layout file.
    client: Option<String>,
    /// The last poll's failure, cleared by the next good one.
    poll_error: Option<String>,
    /// The whiteboard: the boards it steps through (the poll's, the loaded
    /// history pages and the pins, merged), which one shows, and the web
    /// view (made on the first render that needs it; none in headless tests).
    boards: Vec<Board>,
    /// The poll's boards (the session's newest twenty) and the global
    /// history (`GET /api/live/boards`), as the web panel merges them.
    poll_boards: Vec<Board>,
    history: whiteboard::History,
    /// What the history's first page was last fetched for: the poll's
    /// newest board and whether a session is live (the web refetches on
    /// either changing).
    history_key: Option<(Option<i64>, bool)>,
    /// Markdown boards' bodies by id (a body is fixed at push), drawn
    /// natively; `markdown_loading` is the one on its way.
    markdown: std::collections::HashMap<i64, Result<String, String>>,
    markdown_loading: Option<i64>,
    /// The zoom (1.0 = 100%), back to 100% whenever another board shows;
    /// `zoom_for` is the board it belongs to, `surface_zoom` what the web
    /// view was last told.
    board_zoom: f32,
    zoom_for: Option<i64>,
    surface_zoom: f32,
    /// The whiteboard fills the screen (the web's maximise).
    board_max: bool,
    board_view: whiteboard::View,
    surface: Option<Box<dyn Surface>>,
    surface_factory: Option<SurfaceFactory>,
    surface_url: Option<String>,
    surface_visible: bool,
    board_error: Option<String>,
    /// The whiteboard's pen (task 2984): ink per board, the stills, saves.
    pen: pen::Pen,
    /// naru-audio's last `error` event, cleared by its next `state`.
    mic_error: Option<String>,
    /// A typed line is on its way to serve; a second send waits for it.
    sending: bool,
    /// Joined: capturing and speaking through naru-audio (part B).
    audio: Option<Audio>,
    joined: bool,
    /// Turns up to this id were on the page at join: history, never spoken.
    join_cut: i64,
    /// Turns taken in hand to speak (now or earlier).
    handled: std::collections::HashSet<i64>,
    /// The turn sounding now, with the playback clock.
    speaking: Option<Speaking>,
    last_claim: Option<std::time::Instant>,
    io_factory: IoFactory,
    /// The last action's failure.
    action_error: Option<String>,
    /// The last poll's `context_tokens` and `agent_ended` (the header).
    context_tokens: Option<i64>,
    agent_ended: Option<String>,
    /// Paused: nothing is spoken and the mic is shut (the header's pause).
    paused: bool,
    /// The mic was live when the pause shut it, so resume opens it again.
    paused_mic: bool,
    /// Spoken replies are muted on this client (the header's speaker).
    speech_muted: bool,
    /// A Start or End press is on its way to serve.
    pending: Option<Pending>,
    /// The press that started this session also joins it, as the web's does
    /// (`startLive` then `claimVoice`): joining waits for the session and the
    /// control socket's mode, then happens once.
    join_on_ready: bool,
    /// Turn pictures by turn id: absent = not asked for yet, `None` = loading
    /// or gone (the bubble then shows no picture, as the web's broken `<img>`
    /// would show nothing useful either).
    images: std::collections::HashMap<i64, Option<TurnPicture>>,
    input: Entity<InputState>,
    scroll: ScrollHandle,
    /// The chat's follow, composer reveal, staged picture and device menu (task 2987).
    chat: chat::Chat,
    /// The main window, for the work that needs it off an async event.
    window: gpui::AnyWindowHandle,
    /// The person's device picks the audio factory opens, and what lists devices.
    devices: Arc<std::sync::Mutex<crate::devices::Choice>>,
    lister: DeviceLister,
    /// Wakes the poll loop early (after an action).
    poke: Option<UnboundedSender<()>>,
    _poll: Option<Task<()>>,
    /// Heard utterances waiting out the silence wait (see `hold`), and the
    /// timer that sends them.
    held: String,
    held_timer: Option<Task<()>>,
    /// naru-audio's VAD has a speech segment open: the person is still
    /// talking, so the silence wait does not run (the web's `segmentOpen`).
    segment_open: bool,
    /// Segments naru-audio has ended and not yet answered (an `utterance`
    /// or a drop): the web's `hearing`, which also holds the send.
    awaiting: u32,
    _typed: Subscription,
    _focus: [Subscription; 2],
}

impl Live {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Main>, auto_send: bool) -> Live {
        let placeholder = Main::placeholder(auto_send);
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        let typed = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.send_live(window, cx);
            }
        });
        // The input's own Focus/Blur events never reach a subscriber here, so
        // the composer follows the window's focus of its handle instead.
        let handle = gpui::Focusable::focus_handle(input.read(cx), cx);
        let focus = [
            cx.on_focus_in(&handle, window, |this, _, cx| this.chat_focus(true, cx)),
            cx.on_focus_out(&handle, window, |this, _, _, cx| this.chat_focus(false, cx)),
        ];
        let devices: Arc<std::sync::Mutex<crate::devices::Choice>> = Default::default();
        let chosen = devices.clone();
        Live {
            serve: None,
            session: None,
            turns: Vec::new(),
            turns_session: None,
            mic: Mic::Connecting,
            link: None,
            client: None,
            poll_error: None,
            mic_error: None,
            sending: false,
            boards: Vec::new(),
            poll_boards: Vec::new(),
            history: Default::default(),
            history_key: None,
            markdown: Default::default(),
            markdown_loading: None,
            board_zoom: 1.0,
            zoom_for: None,
            surface_zoom: 1.0,
            board_max: false,
            board_view: Default::default(),
            surface: None,
            surface_factory: None,
            surface_url: None,
            surface_visible: false,
            board_error: None,
            pen: pen::Pen::new(cx),
            audio: None,
            joined: false,
            join_cut: 0,
            handled: Default::default(),
            speaking: None,
            last_claim: None,
            io_factory: Arc::new(move || {
                let choice = chosen.lock().unwrap().clone();
                crate::devices::open_chosen(&choice)
            }),
            action_error: None,
            context_tokens: None,
            agent_ended: None,
            paused: false,
            paused_mic: false,
            speech_muted: false,
            pending: None,
            join_on_ready: false,
            images: Default::default(),
            input,
            scroll: ScrollHandle::new(),
            chat: chat::Chat::new(cx),
            window: window.window_handle(),
            devices,
            lister: Arc::new(crate::devices::list),
            poke: None,
            _poll: None,
            held: String::new(),
            held_timer: None,
            segment_open: false,
            awaiting: 0,
            _typed: typed,
            _focus: focus,
        }
    }

    /// The session's `ambient`, while serve reports a session.
    pub fn ambient(&self) -> Option<bool> {
        self.session.as_ref()?.as_ref()?.ambient
    }

    pub fn paused(&self) -> bool {
        self.paused
    }

    pub fn speech_muted(&self) -> bool {
        self.speech_muted
    }

    pub fn context_tokens(&self) -> Option<i64> {
        self.context_tokens
    }

    /// Why the live session's agent ended, when it has.
    pub fn agent_ended(&self) -> Option<&str> {
        self.agent_ended.as_deref()
    }

    pub fn pending(&self) -> Option<Pending> {
        self.pending
    }

    /// Whether this client has an audio socket (joining or joined): the
    /// web's `unlocked`.
    pub fn attached(&self) -> bool {
        self.audio.is_some()
    }

    /// The live session's id, while there is one.
    pub fn session_id(&self) -> Option<i64> {
        self.live_session().map(|s| s.id)
    }

    fn live_session(&self) -> Option<&Session> {
        self.session.as_ref()?.as_ref().filter(|s| s.is_live())
    }

    /// The turns shown, oldest first.
    pub fn turns(&self) -> &[Turn] {
        &self.turns
    }

    /// Whether this client has joined the conversation's audio.
    pub fn joined(&self) -> bool {
        self.joined
    }

    /// The whiteboard's label (`2/3: Plan`, or `No board`).
    pub fn board_label(&self) -> String {
        whiteboard::label(&self.boards, &self.board_view)
    }

    /// The board showing.
    pub fn shown_board(&self) -> Option<&Board> {
        whiteboard::shown(&self.boards, &self.board_view)
    }

    /// The whiteboard's zoom (1.0 = 100%).
    pub fn board_zoom(&self) -> f32 {
        self.board_zoom
    }

    /// Whether the whiteboard fills the screen.
    pub fn board_maximized(&self) -> bool {
        self.board_max
    }

    /// The ink overlay's label for the board showing (`ink: 1 strokes, 0
    /// pictures, unsent`), `None` with no board.
    pub fn ink_label(&self) -> Option<String> {
        self.shown_board().map(|b| self.pen.ink_label(b.id))
    }

    /// The showing markdown board's body, once read.
    fn shown_markdown(&self) -> Option<(i64, Option<&Result<String, String>>)> {
        let board = self.shown_board().filter(|b| whiteboard::is_markdown(b))?;
        Some((board.id, self.markdown.get(&board.id)))
    }

    /// Whether the web view is up and showing.
    pub fn board_web_visible(&self) -> bool {
        self.surface.is_some() && self.surface_visible
    }

    /// This client's id for the speaker claim, once joined or tried.
    pub fn client(&self) -> Option<&str> {
        self.client.as_deref()
    }

    /// The turn sounding now.
    pub fn speaking(&self) -> Option<&Speaking> {
        self.speaking.as_ref()
    }

    /// The text of `turn` as the transcript shows it: the words the voice has
    /// reached while it is sounding, nothing while it waits to be taken in
    /// hand, all of it otherwise.
    pub fn shown(&self, turn: &Turn) -> String {
        if let Some(s) = self.speaking.as_ref().filter(|s| s.turn == turn.id) {
            let f = caption::fraction(Some(s.elapsed), s.duration, &turn.text);
            return caption::prefix(&turn.text, caption::length(&turn.text, f));
        }
        let speaker = self.live_session().and_then(|s| s.speaker.as_deref());
        let will_speak = self
            .client
            .as_deref()
            .is_some_and(|c| speakable(turn, speaker, c, self.join_cut));
        if caption::held(
            will_speak,
            self.joined,
            false,
            self.handled.contains(&turn.id),
            false,
        ) {
            return String::new();
        }
        turn.text.clone()
    }

    /// The caption line: the newest Naru turn with words, as shown.
    pub fn caption(&self) -> Option<String> {
        let turn = self
            .turns
            .iter()
            .rev()
            .find(|t| t.role != "user" && !t.text.trim().is_empty())?;
        Some(self.shown(turn))
    }

    /// Whether a typed line is awaiting serve's answer.
    pub fn sending(&self) -> bool {
        self.sending
    }

    pub fn mic(&self) -> &Mic {
        &self.mic
    }

    /// Whether a control socket is open for the session.
    pub fn has_link(&self) -> bool {
        self.link.is_some()
    }

    /// What the `live-error` element shows.
    pub fn error(&self) -> Option<&str> {
        self.action_error
            .as_deref()
            .or(self.poll_error.as_deref())
            .or(self.mic_error.as_deref())
            .or(self.board_error.as_deref())
    }
}

impl Main {
    /// `liveAgentId`: the live conversation's agent, `None` when nothing is
    /// live (or nothing has polled yet).
    pub(crate) fn live_agent_id(&self) -> Option<String> {
        let s = self.live.session.as_ref()?.as_ref()?;
        crate::agent_cards::live_agent_id(&s.status, s.agent_id.as_deref())
    }

    /// Starts polling `serve` for the live session (and holds the mic socket
    /// while one is live). `main.rs` calls it with `Serve::from_env()`.
    pub fn attach_live(&mut self, serve: Serve, cx: &mut Context<Self>) {
        let (poke, mut poked) = unbounded::<()>();
        self.live.serve = Some(serve);
        self.live.poke = Some(poke);
        self.live._poll = Some(cx.spawn(async move |this, cx| {
            loop {
                let Ok(Some((serve, session, after))) = this.update(cx, |m, _| m.live_request())
                else {
                    break;
                };
                let path = match after {
                    Some(after) => format!("/api/live?after={after}"),
                    None => "/api/live".to_string(),
                };
                let got = cx
                    .background_executor()
                    .spawn(async move { serve.get(&path) })
                    .await;
                if this
                    .update(cx, |m, cx| m.live_polled(session, after, got, cx))
                    .is_err()
                {
                    break;
                }
                let wait = cx.background_executor().timer(POLL).fuse();
                futures::pin_mut!(wait);
                select_biased! {
                    _ = poked.next() => {}
                    _ = wait => {}
                }
            }
        }));
        self.load_ambient(cx);
    }

    /// What the next poll asks: the client, the session `turns` belong to and
    /// the turn cursor.
    fn live_request(&self) -> Option<(Serve, Option<i64>, Option<i64>)> {
        let after = self.live.turns.last().map(|t| t.id);
        Some((self.live.serve.clone()?, self.live.turns_session, after))
    }

    fn live_poll_now(&self) {
        if let Some(poke) = &self.live.poke {
            let _ = poke.unbounded_send(());
        }
    }

    fn live_polled(
        &mut self,
        asked_session: Option<i64>,
        asked_after: Option<i64>,
        got: Result<Value, String>,
        cx: &mut Context<Self>,
    ) {
        let snapshot = got.and_then(|v| {
            serde_json::from_value::<Snapshot>(v).map_err(|e| format!("not a live state: {e}"))
        });
        let live = &mut self.live;
        match snapshot {
            Err(e) => live.poll_error = Some(e),
            Ok(snapshot) => {
                live.poll_error = None;
                let id = snapshot.session.as_ref().map(|s| s.id);
                if id != live.turns_session {
                    live.turns.clear();
                    live.images.clear();
                    live.turns_session = id;
                    live.chat.reset();
                }
                // A cursor taken for another session skipped this one's
                // first turns: drop the answer and ask again from the start.
                let stale = id != asked_session && asked_after.is_some();
                if !stale && merge_turns(&mut live.turns, snapshot.turns) {
                    live.chat.merged(&live.turns, &live.scroll);
                }
                self.fetch_turn_images(cx);
                let live = &mut self.live;
                live.poll_boards = snapshot.boards;
                let key = (
                    whiteboard::newest_id(&live.poll_boards),
                    snapshot.session.as_ref().is_some_and(Session::is_live),
                );
                live.context_tokens = snapshot.context_tokens;
                live.agent_ended = snapshot.agent_ended;
                live.session = Some(snapshot.session);
                self.remerge_boards();
                if self.live.history_key != Some(key) {
                    self.live.history_key = Some(key);
                    self.load_board_history(None, cx);
                }
                self.sync_mic_link(cx);
                self.sync_audio(cx);
                self.refresh_voice_guard(cx);
                if stale {
                    self.live_poll_now();
                }
            }
        }
        cx.notify();
    }

    /// Fetches each turn's picture once, off the main thread, from serve's
    /// ink route (the bytes the web page's `<img>` loads).
    fn fetch_turn_images(&mut self, cx: &mut Context<Self>) {
        let Some(serve) = self.live.serve.clone() else {
            return;
        };
        let wanted: Vec<i64> = self
            .live
            .turns
            .iter()
            .filter(|t| t.image_path.is_some() && !self.live.images.contains_key(&t.id))
            .map(|t| t.id)
            .collect();
        for id in wanted {
            self.live.images.insert(id, None);
            let serve = serve.clone();
            let got = cx.background_executor().spawn(async move {
                serve
                    .get_bytes(&format!("/api/live/turns/{id}/ink"))
                    .map(|bytes| {
                        let size = thumb_size(&bytes);
                        (
                            Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Png, bytes)),
                            size,
                        )
                    })
            });
            cx.spawn(async move |this, cx| {
                let got = got.await;
                this.update(cx, |m, cx| {
                    match got {
                        // Only while the turn is still held (a session change
                        // cleared the map).
                        Ok(image) if m.live.images.contains_key(&id) => {
                            m.live.images.insert(id, Some(image));
                            m.live.chat.pin(&m.live.scroll);
                            cx.notify();
                        }
                        Ok(_) => {}
                        Err(e) => eprintln!("naru-desktop: live turn {id} picture: {e}"),
                    }
                })
                .ok();
            })
            .detach();
        }
    }

    /// Holds a control socket exactly while a session is live.
    fn sync_mic_link(&mut self, cx: &mut Context<Self>) {
        let wanted = self.live.session_id();
        let have = self.live.link.as_ref().map(|l| l.session);
        if wanted == have {
            return;
        }
        self.live.link = None;
        self.live.mic = Mic::Connecting;
        self.live.mic_error = None;
        let (Some(session), Some(serve)) = (wanted, self.live.serve.clone()) else {
            return;
        };
        let (tx, mut events): (_, UnboundedReceiver<MicEvent>) = unbounded();
        let mic = MicLink::open(ws_url(serve.base()), conversation(session), tx);
        let drain = cx.spawn(async move |this, cx| {
            while let Some(event) = events.next().await {
                if this
                    .update(cx, |m, cx| m.mic_event(session, event, cx))
                    .is_err()
                {
                    break;
                }
            }
        });
        self.live.link = Some(Link {
            session,
            mic,
            _events: drain,
        });
    }

    fn mic_event(&mut self, session: i64, event: MicEvent, cx: &mut Context<Self>) {
        if self.live.link.as_ref().map(|l| l.session) != Some(session) {
            return;
        }
        match event {
            MicEvent::Down => self.live.mic = Mic::Connecting,
            MicEvent::State(mode) => {
                self.live.mic_error = None;
                // Un-muting is a press that means "talk to me here".
                let live = mode == "live";
                self.live.mic = Mic::Mode(mode);
                if live && self.live.joined {
                    self.claim_speaker(cx);
                }
                self.join_if_started(cx);
            }
            MicEvent::Error(why) => self.live.mic_error = Some(why),
        }
        cx.notify();
    }

    /// Turns the whiteboard's web view on: `factory` makes it on the first
    /// render that shows a board (`main.rs` passes `whiteboard::web_factory()`;
    /// without one the board area stays an empty box).
    pub fn set_board_surface(&mut self, factory: SurfaceFactory) {
        self.live.surface_factory = Some(factory);
    }

    /// Re-merges the poll and the history into what the panel steps through,
    /// keeping the board showing unless a new one arrived (`retarget`, then
    /// `view_for`, as the web panel does).
    fn remerge_boards(&mut self) {
        let live = &mut self.live;
        let merged = whiteboard::merge(&live.history, &live.poll_boards);
        let view = whiteboard::retarget(&live.board_view, &live.boards, &merged);
        // A board frozen for unsent ink keeps the view (the web's
        // `heldBoardView`); ink goes with a board that left the history, once
        // the poll has answered.
        live.board_view = crate::ink::held_view(&view, &merged, live.pen.frozen());
        if live.session.is_some() {
            let ids: Vec<i64> = merged.iter().map(|b| b.id).collect();
            crate::ink::prune(&mut live.pen.book, &ids);
        }
        live.boards = merged;
    }

    /// Fetches a page of the global board history: the first (`None`, which
    /// replaces it) or the one below `before` ("more"). A failure keeps what
    /// was loaded, as the web panel does.
    fn load_board_history(&mut self, before: Option<i64>, cx: &mut Context<Self>) {
        let Some(serve) = self.live.serve.clone() else {
            return;
        };
        let path = whiteboard::history_path(before);
        let got = cx
            .background_executor()
            .spawn(async move { serve.get(&path) });
        cx.spawn(async move |this, cx| {
            let Ok(page) = got.await.and_then(|v| {
                serde_json::from_value::<whiteboard::Page>(v).map_err(|e| e.to_string())
            }) else {
                return;
            };
            this.update(cx, |m, cx| {
                let history = &m.live.history;
                m.live.history = match before {
                    None => whiteboard::fold_first_page(history, page),
                    Some(_) => whiteboard::fold_older_page(history, page),
                };
                m.remerge_boards();
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// "more": the next page of older boards.
    pub fn more_boards(&mut self, cx: &mut Context<Self>) {
        let live = &self.live;
        if let Some(before) = whiteboard::older_cursor(&live.history, &live.poll_boards) {
            self.load_board_history(Some(before), cx);
        }
    }

    /// Pins or unpins board `id`, then refetches the first page (the pins)
    /// and polls.
    pub fn pin_board(&mut self, id: i64, pinned: bool, cx: &mut Context<Self>) {
        let Some(serve) = self.live.serve.clone() else {
            return;
        };
        let path = format!("/api/live/boards/{id}/pin");
        let call = cx
            .background_executor()
            .spawn(async move { serve.post(&path, &json!({ "pinned": pinned })) });
        cx.spawn(async move |this, cx| {
            let answer = call.await;
            this.update(cx, |m, cx| {
                if let Err(e) = answer {
                    m.live.action_error = Some(e);
                }
                m.load_board_history(None, cx);
                m.live_poll_now();
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// A new blank board in the live conversation (`POST /api/live/boards`);
    /// the poll that follows shows it, as a push.
    pub fn new_board(&mut self, cx: &mut Context<Self>) {
        if self.live.pen.frozen().is_some() {
            return;
        }
        let Some(serve) = self.live.serve.clone() else {
            return;
        };
        let call = cx
            .background_executor()
            .spawn(async move { serve.post("/api/live/boards", &json!({})) });
        cx.spawn(async move |this, cx| {
            let answer = call.await;
            this.update(cx, |m, cx| {
                match answer {
                    // The pen opens on it once it shows (the web's openPenFor).
                    Ok(board) => {
                        if let Some(id) = board["id"].as_i64() {
                            m.open_pen_for(id);
                        }
                    }
                    Err(e) => m.live.action_error = Some(e),
                }
                m.live_poll_now();
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Whether the zoom may change: not while unsent ink freezes the board,
    /// nor while the board showing is a still (it would not follow).
    fn board_zoomable(&self) -> bool {
        self.live.pen.frozen().is_none()
            && !self
                .live
                .shown_board()
                .is_some_and(|b| self.live.pen.still_showing(b.id))
    }

    /// Zooms the whiteboard one step in (1) or out (-1), or back to 100% (0).
    pub fn zoom_board(&mut self, dir: i32, cx: &mut Context<Self>) {
        if !self.board_zoomable() {
            return;
        }
        let live = &mut self.live;
        live.board_zoom = match dir {
            0 => 1.0,
            d => whiteboard::step_zoom(live.board_zoom, d),
        };
        cx.notify();
    }

    /// Fills the screen with the whiteboard, or restores it.
    pub fn toggle_board_max(&mut self, cx: &mut Context<Self>) {
        if self.live.pen.frozen().is_some() {
            return;
        }
        self.live.board_max = !self.live.board_max;
        cx.notify();
    }

    /// Reads the showing markdown board's body once, off the main thread.
    fn sync_markdown(&mut self, cx: &mut Context<Self>) {
        let live = &mut self.live;
        let Some((id, None)) = live.shown_markdown() else {
            return;
        };
        if live.markdown_loading == Some(id) {
            return;
        }
        let Some(serve) = live.serve.clone() else {
            return;
        };
        live.markdown_loading = Some(id);
        let got = cx.background_executor().spawn(async move {
            serve
                .get_bytes(&format!("/api/live/boards/{id}/render"))
                .map(|b| String::from_utf8_lossy(&b).into_owned())
        });
        cx.spawn(async move |this, cx| {
            let body = got.await;
            this.update(cx, |m, cx| {
                m.live.markdown.insert(id, body);
                if m.live.markdown_loading == Some(id) {
                    m.live.markdown_loading = None;
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Steps the whiteboard back (-1) or forward (1).
    pub fn step_board(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.live.pen.frozen().is_some() {
            return;
        }
        let live = &mut self.live;
        live.board_view.index = whiteboard::step(live.board_view.index, delta, live.boards.len());
        cx.notify();
    }

    /// Makes the web view when it is first needed, points it at the board
    /// showing and shows or hides it. Called from `Main`'s render, which has
    /// the window: a native view stays where it was put unless it is hidden,
    /// so it is hidden the moment the Live screen is left, there is no board,
    /// or an overlay (the project switcher) is open.
    pub(crate) fn sync_whiteboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The live route, or a Whiteboard panel that is shown (its tab the
        // active one, its dock open: `pane_visible`), shows the board.
        let panel = self.pane_visible(Pane::Board);
        let on_live = self.screen() == ROUTE || panel;
        let overlay = self.switcher.is_some() || self.panels_menu;
        let shown = self.live.shown_board().map(|b| b.id);
        // Another board on screen: back to 100%, as the web panel does.
        if self.live.zoom_for != shown {
            self.live.zoom_for = shown;
            self.live.board_zoom = 1.0;
            // A markdown body that failed to load is asked for again the
            // next time its board shows.
            self.live.markdown.retain(|_, body| body.is_ok());
        }
        if on_live {
            self.sync_markdown(cx);
        }
        self.sync_pen(on_live, window, cx);
        pen::decode_pictures(&mut self.live);
        // A markdown board is drawn natively; the web view is for the rest.
        let board = self
            .live
            .shown_board()
            .filter(|b| !whiteboard::is_markdown(b))
            .map(|b| b.id);
        // A board showing its still (the pen) hides the live view.
        let still = board.is_some_and(|id| self.live.pen.still_showing(id));
        let want = whiteboard::web_visible(on_live, board.is_some(), overlay) && !still;
        if want
            && self.live.surface.is_none()
            && let Some(factory) = self.live.surface_factory.clone()
        {
            match factory(window, cx) {
                Ok(surface) => self.live.surface = Some(surface),
                Err(why) => {
                    eprintln!("naru-desktop: whiteboard: {why}");
                    self.live.board_error = Some(format!("The whiteboard is unavailable: {why}"));
                    self.live.surface_factory = None;
                }
            }
        }
        let url = board
            .zip(self.live.serve.as_ref())
            .map(|(id, s)| whiteboard::render_url(s.base(), id));
        let live = &mut self.live;
        if let Some(surface) = live.surface.as_mut() {
            if want && live.surface_url != url {
                // Recorded only once the view took it, so a refusal retries.
                match url.as_deref().map_or(Ok(()), |u| surface.load(u, cx)) {
                    Ok(()) => {
                        live.surface_url = url;
                        live.board_error = None;
                    }
                    Err(why) => {
                        live.board_error = Some(format!("The whiteboard could not load: {why}"))
                    }
                }
            }
            if want && live.surface_zoom != live.board_zoom {
                surface.zoom(live.board_zoom as f64, cx);
                live.surface_zoom = live.board_zoom;
            }
            if live.surface_visible != want {
                surface.set_visible(want, cx);
                live.surface_visible = want;
            }
        }
    }

    /// Replaces how the devices are opened (the tests': no real audio).
    pub fn set_audio_io(&mut self, factory: IoFactory) {
        self.live.io_factory = factory;
    }

    /// This client's id, from the layout file or made now and saved there.
    fn client_id(&mut self) -> String {
        if let Some(id) = &self.live.client {
            return id.clone();
        }
        let saved = self
            .layout
            .panels
            .get(CLIENT_KEY)
            .and_then(Value::as_str)
            .map(str::to_string);
        let id = saved.unwrap_or_else(|| {
            let id = new_client_id();
            self.layout
                .panels
                .insert(CLIENT_KEY.to_string(), Value::String(id.clone()));
            self.save();
            id
        });
        self.live.client = Some(id.clone());
        id
    }

    /// Posts `body` to `path` in the background; a failure shows in
    /// `live-error`, and a poll follows.
    fn live_fire(&mut self, path: String, body: Value, cx: &mut Context<Self>) {
        let Some(serve) = self.live.serve.clone() else {
            return;
        };
        let call = cx
            .background_executor()
            .spawn(async move { serve.post(&path, &body) });
        cx.spawn(async move |this, cx| {
            let answer = call.await;
            this.update(cx, |m, cx| {
                if let Err(e) = answer {
                    m.live.action_error = Some(e);
                }
                m.live_poll_now();
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Claims the speaker for this client (`POST /api/live/speaker`).
    fn claim_speaker(&mut self, cx: &mut Context<Self>) {
        let client = self.client_id();
        self.live.last_claim = Some(std::time::Instant::now());
        self.live_fire("/api/live/speaker".into(), json!({"client": client}), cx);
    }

    /// Joins the conversation's audio: opens the devices and an audio socket.
    /// `joined` turns true on naru-audio's `ready`; a device or socket failure
    /// shows in `live-error` and opens nothing further.
    pub fn join_live(&mut self, cx: &mut Context<Self>) {
        let (Some(session), Some(serve)) = (self.live.session_id(), self.live.serve.clone()) else {
            return;
        };
        if self.live.audio.is_some() {
            return;
        }
        self.live.action_error = None;
        self.client_id();
        self.sync_device_choice();
        self.live.join_cut = self.live.turns.last().map_or(0, |t| t.id);
        self.live.handled.clear();
        // The audio socket's `start` carries a mode, and joining an existing
        // conversation takes its mode whatever that says. A first socket
        // without one is `invalid_request`, so with the mode unknown (the
        // control socket has not reported yet, so the conversation may not
        // exist) joining waits rather than guess "live" and risk opening a
        // muted microphone.
        let Mic::Mode(mode) = self.live.mic.clone() else {
            self.live.action_error =
                Some("Not connected to naru-audio yet: try Join again in a moment".to_string());
            cx.notify();
            return;
        };
        let (tx, mut events) = unbounded::<AudioEvent>();
        let link = AudioLink::open(
            ws_url(serve.base()),
            conversation(session),
            mode,
            self.live.io_factory.clone(),
            tx,
        );
        let drain = cx.spawn(async move |this, cx| {
            while let Some(event) = events.next().await {
                if this
                    .update(cx, |m, cx| m.audio_event(session, event, cx))
                    .is_err()
                {
                    break;
                }
            }
        });
        self.live.audio = Some(Audio {
            session,
            link,
            _events: drain,
        });
        cx.notify();
    }

    /// Joins the session this client just started, once its mode is known.
    fn join_if_started(&mut self, cx: &mut Context<Self>) {
        if self.live.join_on_ready
            && self.live.session_id().is_some()
            && matches!(self.live.mic, Mic::Mode(_))
        {
            self.live.join_on_ready = false;
            self.join_live(cx);
        }
    }

    /// Stops the audio and gives the voice back (`POST /api/live/leave`).
    pub fn leave_live(&mut self, cx: &mut Context<Self>) {
        if self.live.audio.is_none() {
            return;
        }
        // What was heard before stepping out still goes, as the web's switch-off does.
        self.send_held(cx);
        self.stop_audio();
        self.release_speaker(cx);
        cx.notify();
    }

    /// Gives the voice back (`POST /api/live/leave`); harmless when this
    /// client holds no claim or the session is gone.
    fn release_speaker(&mut self, cx: &mut Context<Self>) {
        let client = self.client_id();
        self.live_fire("/api/live/leave".into(), json!({"client": client}), cx);
    }

    fn toggle_join(&mut self, cx: &mut Context<Self>) {
        if self.live.audio.is_some() {
            self.leave_live(cx);
        } else {
            self.join_live(cx);
        }
    }

    /// Drops the socket (which cancels any speak and frees the devices).
    fn stop_audio(&mut self) {
        // Stepping out ends a pause, and gives back the mic it shut.
        if self.live.paused
            && self.live.paused_mic
            && let Some(link) = &self.live.link
        {
            link.mic.send_mode("live");
        }
        self.live.paused = false;
        self.live.paused_mic = false;
        self.live.audio = None;
        self.live.joined = false;
        self.live.speaking = None;
        self.live.segment_open = false;
        self.live.awaiting = 0;
    }

    /// Ends the audio when its session is over; while joined keeps the claim
    /// fresh and speaks what is due.
    fn sync_audio(&mut self, cx: &mut Context<Self>) {
        let current = self.live.session_id();
        self.join_if_started(cx);
        // A conversation that ends takes a muted voice with it (LiveHub's
        // `wasLive && !live`); a detach keeps it.
        if current.is_none() {
            self.live.speech_muted = false;
        }
        if self
            .live
            .audio
            .as_ref()
            .is_some_and(|a| Some(a.session) != current)
        {
            // The session the held speech belonged to is gone.
            self.live.held.clear();
            self.live.held_timer = None;
            self.stop_audio();
            // A session that is still there (another one) holds our claim.
            if current.is_some() {
                self.release_speaker(cx);
            }
        }
        if !self.live.joined {
            return;
        }
        // A pause lets the claim go stale, which is what frees the voice.
        if self.live.paused {
            return;
        }
        let client = self.client_id();
        let speaker = self.live.live_session().and_then(|s| s.speaker.clone());
        let since = self.live.last_claim.map(|t| t.elapsed());
        if needs_refresh(speaker.as_deref(), &client, since) {
            self.claim_speaker(cx);
        }
        self.maybe_speak();
    }

    /// Hands the next due turn to the audio socket, one at a time.
    fn maybe_speak(&mut self) {
        let live = &mut self.live;
        if !live.joined || live.paused || live.speaking.is_some() {
            return;
        }
        let (Some(audio), Some(client)) = (&live.audio, live.client.clone()) else {
            return;
        };
        let speaker = live
            .session
            .as_ref()
            .and_then(Option::as_ref)
            .and_then(|s| s.speaker.clone());
        loop {
            let Some(turn) = next_speak(
                &live.turns,
                speaker.as_deref(),
                &client,
                live.join_cut,
                &live.handled,
            )
            .cloned() else {
                return;
            };
            live.handled.insert(turn.id);
            // Muted, a due turn counts as heard and is not spoken.
            if live.speech_muted {
                continue;
            }
            live.speaking = Some(Speaking {
                turn: turn.id,
                elapsed: 0.0,
                duration: None,
            });
            audio.link.speak(turn.id, &turn.text);
            return;
        }
    }

    fn audio_event(&mut self, session: i64, event: AudioEvent, cx: &mut Context<Self>) {
        if self.live.audio.as_ref().map(|a| a.session) != Some(session) {
            return;
        }
        match event {
            AudioEvent::Ready => {
                self.live.joined = true;
                self.claim_speaker(cx);
                self.maybe_speak();
            }
            AudioEvent::Failed(why) => {
                self.live.action_error = Some(why);
                self.send_held(cx);
                self.stop_audio();
                self.release_speaker(cx);
            }
            AudioEvent::Cancelled(_) => {
                // Cut short: not marked played; the next due turn goes on.
                self.live.speaking = None;
                self.maybe_speak();
            }
            AudioEvent::Utterance(text) => {
                self.live.awaiting = self.live.awaiting.saturating_sub(1);
                if self.auto_send() {
                    self.hold_heard(text, cx);
                } else {
                    self.draft_heard(text, cx);
                }
            }
            AudioEvent::Speech(active) => {
                // Talking again stops the wait; the segment's end is waited
                // on until its utterance (or drop) lands. A `max_segment` cut
                // is answered with no edge of its own, so the count can be
                // off by one there; `FINAL_WAIT_MS` bounds it, as on the web.
                self.live.segment_open = active;
                if !active {
                    self.live.awaiting += 1;
                }
                self.arm_held(cx);
            }
            AudioEvent::Dropped => {
                self.live.awaiting = self.live.awaiting.saturating_sub(1);
                self.arm_held(cx);
            }
            AudioEvent::Progress {
                turn,
                elapsed,
                duration,
            } => {
                if self.live.speaking.as_ref().is_some_and(|s| s.turn == turn) {
                    self.live.speaking = Some(Speaking {
                        turn,
                        elapsed,
                        duration,
                    });
                }
            }
            AudioEvent::Played(turn) => {
                self.live.speaking = None;
                self.live_fire(format!("/api/live/turns/{turn}/played"), json!({}), cx);
                self.maybe_speak();
            }
            AudioEvent::Error(why) => {
                self.live.action_error = Some(why);
                self.live.speaking = None;
            }
        }
        cx.notify();
    }

    /// Holds a heard utterance and restarts the silence wait, so a pause
    /// inside one thought stays one turn (the web's `silenceWaitMs`); the
    /// joined text is sent when the person has been quiet that long.
    fn hold_heard(&mut self, text: String, cx: &mut Context<Self>) {
        if text.trim().is_empty() {
            return;
        }
        self.live.held = hold::append(&self.live.held, &text);
        self.arm_held(cx);
    }

    /// (Re)starts the silence wait on what is held, unless nothing is or
    /// the person is mid-segment.
    fn arm_held(&mut self, cx: &mut Context<Self>) {
        if self.live.segment_open || self.live.held.trim().is_empty() {
            self.live.held_timer = None;
            return;
        }
        // Read fresh each time, as the web does; an unreadable file is the built-ins.
        let (auto, grace) = naru::core::config::live()
            .map(|l| {
                (
                    l.auto_send_ms.unwrap_or(l.auto_send_ms_default),
                    l.fragment_grace_ms.unwrap_or(l.fragment_grace_ms_default),
                )
            })
            .unwrap_or((
                naru::core::config::DEFAULT_LIVE_AUTO_SEND_MS,
                naru::core::config::DEFAULT_LIVE_FRAGMENT_GRACE_MS,
            ));
        let mut wait = hold::silence_wait_ms(&self.live.held, auto, grace);
        // A segment still being transcribed holds it, but a daemon that never
        // answers cannot hold it for ever (the web's `FINAL_WAIT_MS`).
        if self.live.awaiting > 0 {
            wait = wait.max(hold::FINAL_WAIT_MS);
        }
        self.live.held_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(wait))
                .await;
            this.update(cx, |m, cx| m.send_held(cx)).ok();
        }));
    }

    /// Sends what the silence wait held, as one turn.
    fn send_held(&mut self, cx: &mut Context<Self>) {
        self.live.held_timer = None;
        self.live.awaiting = 0;
        let text = std::mem::take(&mut self.live.held);
        if text.trim().is_empty() {
            return;
        }
        // Switched to Draft while it waited: it goes to the box, not out.
        if !self.auto_send() {
            self.draft_heard(text, cx);
            return;
        }
        if self.turn_media() == chat::Media::Image {
            self.post_image_turn(text, false, cx);
        } else if !self.send_with_ink(&text, false, None, cx) {
            self.live_fire("/api/live/utterance".into(), json!({"text": text}), cx);
        }
    }

    /// Asks naru-audio to flip the mic (muted <-> live): what the switch and
    /// the global shortcut both do. Only the intent goes out; the shown mode
    /// follows the server's `state`. With no live session or no socket up it
    /// logs and does nothing. Returns whether an intent was sent.
    pub fn toggle_mic(&mut self) -> bool {
        let Some(link) = &self.live.link else {
            eprintln!("naru-desktop: mic toggle ignored: no live session");
            return false;
        };
        let Mic::Mode(mode) = &self.live.mic else {
            eprintln!("naru-desktop: mic toggle ignored: not connected to naru-audio");
            return false;
        };
        link.mic.send_mode(toggle_target(mode));
        true
    }

    /// Runs one serve call off the main thread, then `done` with its answer
    /// and a poll.
    fn live_call(
        &mut self,
        call: impl FnOnce(&Serve) -> Result<Value, String> + Send + 'static,
        clear_input: bool,
        pending: Option<Pending>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(serve) = self.live.serve.clone() else {
            return;
        };
        // Only a header press marks itself in flight, and only its own
        // answer clears that (a send finishing mid-attach must not).
        if pending.is_some() {
            self.live.pending = pending;
        }
        self.live.action_error = None;
        let answer = cx.background_executor().spawn(async move { call(&serve) });
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            this.update_in(cx, |this, window, cx| {
                this.live.sending = false;
                if pending.is_some() {
                    this.live.pending = None;
                }
                match answer {
                    Ok(_) if clear_input => {
                        let input = this.live.input.clone();
                        input.update(cx, |s, cx| s.set_value("", window, cx));
                    }
                    Ok(_) => {}
                    Err(e) => {
                        this.live.join_on_ready = false;
                        this.live.action_error = Some(e);
                    }
                }
                this.live_poll_now();
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn start_live(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.live.join_on_ready = true;
        self.live_call(
            |s| s.post("/api/live", &json!({})),
            false,
            Some(Pending::Start),
            window,
            cx,
        );
    }

    pub(crate) fn end_live(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.live.join_on_ready = false;
        self.live_call(
            |s| s.delete("/api/live"),
            false,
            Some(Pending::Stop),
            window,
            cx,
        );
    }

    /// Restarts the agent of a live session whose agent has ended.
    pub(crate) fn restart_live_agent(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.live_call(
            |s| s.post("/api/live/restart", &json!({})),
            false,
            Some(Pending::Start),
            window,
            cx,
        );
    }

    /// The header's pause and resume: while paused nothing is spoken (the
    /// sentence in flight is cut and handed back, so resume says it again)
    /// and the mic, if it was live, is shut; resume claims the voice again.
    pub fn toggle_pause(&mut self, cx: &mut Context<Self>) {
        if self.live.audio.is_none() {
            return;
        }
        if self.live.paused {
            self.live.paused = false;
            if std::mem::take(&mut self.live.paused_mic)
                && let Some(link) = &self.live.link
            {
                link.mic.send_mode("live");
            }
            self.claim_speaker(cx);
            self.maybe_speak();
        } else {
            self.live.paused = true;
            if let (Some(speaking), Some(audio)) = (&self.live.speaking, &self.live.audio) {
                self.live.handled.remove(&speaking.turn);
                audio.link.cancel();
            }
            self.live.paused_mic = matches!(&self.live.mic, Mic::Mode(m) if m == "live");
            if self.live.paused_mic
                && let Some(link) = &self.live.link
            {
                link.mic.send_mode("muted");
            }
        }
        cx.notify();
    }

    /// The header's speaker: muted, what is sounding stops (and counts as
    /// heard) and replies that arrive are not spoken.
    pub fn toggle_speech_mute(&mut self, cx: &mut Context<Self>) {
        self.live.speech_muted = !self.live.speech_muted;
        if self.live.speech_muted
            && let Some(speaking) = &self.live.speaking
        {
            let turn = speaking.turn;
            if let Some(audio) = &self.live.audio {
                audio.link.cancel();
            }
            self.live_fire(format!("/api/live/turns/{turn}/played"), json!({}), cx);
        }
        self.maybe_speak();
        cx.notify();
    }

    /// The header's Ambient / Live switch: the mic's mode on naru-audio.
    /// Entering ambient pauses this client's run (the host listens now) and
    /// going back to live ends that pause, as the web page does.
    pub fn toggle_ambient(&mut self, cx: &mut Context<Self>) {
        let Mic::Mode(mode) = self.live.mic.clone() else {
            return;
        };
        let entering = mode != "ambient";
        if entering && !self.live.paused {
            self.toggle_pause(cx);
        }
        if let Some(link) = &self.live.link {
            link.mic
                .send_mode(if entering { "ambient" } else { "live" });
        }
        if !entering && self.live.paused {
            self.toggle_pause(cx);
        }
        cx.notify();
    }

    fn send_live(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.live.input.read(cx).value().trim().to_string();
        let picture = self.live.staged_picture();
        if (text.is_empty() && !picture) || self.live.live_session().is_none() || self.live.sending
        {
            return;
        }
        self.live.sending = true;
        if self.turn_media() == chat::Media::Image {
            self.post_image_turn(text, true, cx);
            return;
        }
        // New ink on a board rides on this turn (task 2984).
        if self.send_with_ink(&text, true, Some(window), cx) {
            return;
        }
        self.live_call(
            move |s| s.post("/api/live/utterance", &json!({"text": text})),
            true,
            None,
            window,
            cx,
        );
    }

    /// What the next turn carries: a staged picture, else pending board ink.
    fn turn_media(&self) -> chat::Media {
        chat::media_for_turn(
            self.live.staged_picture(),
            crate::ink::pending(&self.live.pen.book).is_some(),
        )
    }

    /// The live screen's state.
    pub fn live(&self) -> &Live {
        &self.live
    }
}

// ---- drawing ------------------------------------------------------------

/// The thumbnail's size for a PNG: its own size scaled down (never up) to fit
/// 192x144, keeping its shape, as the web's `max-width: 12rem; max-height:
/// 9rem` does. Bytes that are not a PNG header get the whole box.
pub fn thumb_size(png: &[u8]) -> (f32, f32) {
    let (max_w, max_h) = (192.0_f32, 144.0_f32);
    let dim = |at: usize| {
        png.get(at..at + 4)
            .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as f32)
    };
    match (png.starts_with(b"\x89PNG"), dim(16), dim(20)) {
        (true, Some(w), Some(h)) if w > 0.0 && h > 0.0 => {
            let scale = (max_w / w).min(max_h / h).min(1.0);
            (w * scale, h * scale)
        }
        _ => (max_w, max_h),
    }
}

/// The switch's visible text.
fn mic_text(mic: &Mic) -> String {
    match mic {
        Mic::Connecting => "Connecting to naru-audio…".to_string(),
        Mic::Mode(m) if m == "live" => "Mic live (press to mute)".to_string(),
        Mic::Mode(m) if m == "muted" => "Mic muted (press to unmute)".to_string(),
        Mic::Mode(m) => format!("Mic {m} (press for live)"),
    }
}

/// The app-wide mic indicator, small, at the foot of the nav (which every
/// screen shows), only while a live conversation has a socket.
pub fn indicator(state: &Main, cx: &App) -> Option<AnyElement> {
    let live = &state.live;
    live.link.as_ref()?;
    let theme = cx.theme();
    let label = format!("mic {}", live.mic.label());
    Some(
        tagged(
            "live-mic-indicator".to_string(),
            live.mic.label().to_string(),
        )
        .role(Role::Label)
        .m_1()
        .px_2()
        .rounded(theme.radius)
        .border_1()
        .border_color(theme.border)
        .bg(theme.popover)
        .text_color(theme.muted_foreground)
        .text_xs()
        .child(label)
        .into_any_element(),
    )
}

/// The live screen's parts, drawn together by [`render`] and one by one by
/// the Chat and Whiteboard dock panels (task 2977).
struct Parts {
    controls: Div,
    left: Div,
    right: Div,
    session: bool,
}

/// The live screen, or `None` on any other screen.
pub fn render(main: &WeakEntity<Main>, state: &Main, cx: &App) -> Option<AnyElement> {
    if state.screen() != ROUTE {
        return None;
    }
    let live = &state.live;
    let theme = cx.theme();
    // The web view is one native surface: a docked Whiteboard panel has it.
    // The panels, when shown, hold the web view and the chat.
    let (chat, board) = (
        state.pane_visible(Pane::Chat),
        state.pane_visible(Pane::Board),
    );
    let parts = parts(main, state, !board, (!chat).then_some(false), cx);
    let (controls, left, right, session) = (parts.controls, parts.left, parts.right, parts.session);
    // Maximised, the whiteboard is all the screen shows (the web's
    // `.live-board-section.maximized`).
    if live.board_max && !live.boards.is_empty() {
        return Some(
            tagged("live".to_string(), "Live")
                .role(Role::Group)
                .flex_1()
                .min_h(px(0.))
                .flex()
                .flex_col()
                .child(right)
                .into_any_element(),
        );
    }
    Some(
        tagged("live".to_string(), "Live")
            .role(Role::Group)
            .flex_1()
            .min_h(px(0.))
            .flex()
            .flex_col()
            .gap_3()
            .when(!chat, |d| d.child(controls))
            .when_some(
                live.error().map(str::to_string).filter(|_| !chat),
                |d, error| {
                    d.child(
                        tagged("live-error".to_string(), error.clone())
                            .role(Role::Label)
                            .text_color(theme.danger)
                            .child(error),
                    )
                },
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h(px(0.))
                    .gap_3()
                    .when(!chat, |d| d.child(left))
                    // The history outlives a session, as on the web.
                    .when(session || chat || !live.boards.is_empty(), |d| {
                        d.child(right)
                    }),
            )
            .into_any_element(),
    )
}

/// The Chat dock panel: the live screen's controls, error, transcript and
/// composer.
pub fn chat_view(main: &WeakEntity<Main>, state: &Main, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let parts = parts(main, state, false, Some(true), cx);
    let body = tagged("live-chat".to_string(), "Chat")
        .role(Role::Group)
        .relative()
        .size_full()
        .flex()
        .flex_col()
        .gap_3()
        .child(parts.controls)
        .when_some(state.live.error().map(str::to_string), |d, error| {
            d.child(
                tagged("live-error".to_string(), error.clone())
                    .role(Role::Label)
                    .text_color(theme.danger)
                    .child(error),
            )
        })
        .child(parts.left);
    chat::body(body, main, &state.live).into_any_element()
}

/// The Whiteboard dock panel: the live screen's board stepper and web view,
/// or "No whiteboard yet".
pub fn board_view(main: &WeakEntity<Main>, state: &Main, cx: &App) -> AnyElement {
    let parts = parts(main, state, true, None, cx);
    let none = state.live.shown_board().is_none();
    div()
        .size_full()
        .flex()
        .flex_col()
        .gap_2()
        .child(parts.right)
        .when(none, |d| {
            d.child(
                tagged("live-board-empty".to_string(), "No whiteboard yet")
                    .role(Role::Label)
                    .text_color(cx.theme().muted_foreground)
                    .child("No whiteboard yet"),
            )
        })
        .into_any_element()
}

fn parts(
    main: &WeakEntity<Main>,
    state: &Main,
    claim_board: bool,
    chat: Option<bool>,
    cx: &App,
) -> Parts {
    let live = &state.live;
    let theme = cx.theme();
    let p = theme::palette(cx);
    let (border, muted) = (theme.border, p.muted);
    let session = live.live_session();
    let summary = match (&live.session, session) {
        (_, Some(s)) => format!("Session #{} · live", s.id),
        (Some(Some(s)), None) => format!("Session #{} · {}", s.id, s.status),
        (Some(None), None) => "No live conversation".to_string(),
        (None, None) => "Loading…".to_string(),
    };
    let (start, end) = (main.clone(), main.clone());
    let controls = div()
        .flex()
        .items_center()
        .gap_2()
        .child(
            // `.live-head-status`: one ellipsised .75rem line in `--muted`.
            tagged("live-session".to_string(), summary.clone())
                .role(Role::Label)
                .flex_1()
                .min_w(px(0.))
                .truncate()
                .text_size(tokens::TEXT_XS)
                .text_color(muted)
                // The web's sentence when not live; the label keeps the
                // session line's own words.
                .child(if live.session == Some(None) {
                    "Not live. Press Start to start a conversation.".to_string()
                } else {
                    summary
                }),
        )
        .when(live.session == Some(None), |d| {
            d.child(
                button("live-start".to_string(), "Start", cx).on_click(move |_, window, cx| {
                    start.update(cx, |m, cx| m.start_live(window, cx)).ok();
                }),
            )
        })
        .when(session.is_some(), |d| {
            d.child(
                icon_button("live-end", "End", "End the conversation", Glyph::End, cx).on_click(
                    move |_, window, cx| {
                        end.update(cx, |m, cx| m.end_live(window, cx)).ok();
                    },
                ),
            )
            .child(join_switch(main, live, cx))
            .child(mic_switch(main, &live.mic, cx))
        });
    let empty = live.turns.is_empty().then(|| {
        // `.live-transcript`'s empty line (LiveHub.tsx), in `.muted`.
        let text = if session.is_some() {
            "Nothing said yet."
        } else {
            "Nothing said yet. Press Start to begin."
        };
        div().text_color(muted).child(text)
    });
    // `.live-turn` bubbles (LiveHub.tsx): the person's on the right in a
    // violet tint, Naru's on the left in a cyan tint with a cyan left edge; no
    // speaker line (naru task 2310), the side and colour say who spoke.
    // `.live-group`s: a run of one side's turns sits .25rem apart, a change
    // of side .75rem.
    let turns = live.turns.iter().enumerate().map(|(i, turn)| {
        let gap = match i.checked_sub(1).map(|j| live.turns[j].role == "user") {
            None => px(0.),
            Some(prev) if prev == (turn.role == "user") => tokens::SPACE_0_25,
            Some(_) => tokens::SPACE_0_75,
        };
        let who = speaker(&turn.role);
        let shown = live.shown(turn);
        let label = format!("{who}: {shown}");
        let user = turn.role == "user";
        let image = live.images.get(&turn.id).cloned().flatten();
        let bubble = div()
            .max_w(relative(0.92))
            .px(px(15.))
            .py(px(10.))
            .text_size(px(14.))
            .line_height(relative(1.55))
            .text_color(p.text_h)
            .when(user, |d| {
                d.rounded_tl(px(16.))
                    .rounded_tr(px(16.))
                    .rounded_bl(px(16.))
                    .rounded_br(px(6.))
                    .bg(p.violet.opacity(0.22))
            })
            .when(!user, |d| {
                d.rounded_tl(px(16.))
                    .rounded_tr(px(16.))
                    .rounded_br(px(16.))
                    .rounded_bl(px(6.))
                    .bg(p.cyan.opacity(0.06))
                    .border_l_2()
                    .border_color(p.cyan.opacity(0.55))
            })
            .when(!shown.is_empty(), |d| d.child(div().child(shown)))
            // `.live-turn-image`: a thumbnail of the picture, 12rem x 9rem at most.
            .when_some(image, |d, (image, (w, h))| {
                d.child(
                    img(image)
                        .debug_selector(move || format!("live-turn-image-{}", turn.id))
                        .mt(px(5.6))
                        .w(px(w))
                        .h(px(h))
                        .border_1()
                        .border_color(border)
                        .rounded(theme.radius),
                )
            });
        tagged(format!("live-turn-{}", turn.id), label)
            .role(Role::Label)
            .flex()
            .w_full()
            .mt(gap)
            .when(user, |d| d.justify_end())
            .child(bubble)
            .into_any_element()
    });
    // A markdown board is drawn natively, every other kind is the web view; a
    // shown Whiteboard panel has the board instead.
    // A web board with a still (the pen) shows the still and its ink instead.
    let board_area = if claim_board {
        match live.shown_markdown() {
            Some((id, body)) => Some(board_markdown(main, live, id, body, cx)),
            None => pen::still_view(main, live, cx)
                .or_else(|| live.surface.as_ref().and_then(|s| s.element())),
        }
    } else {
        None
    };
    // The transcript scrolls inside a column that is itself bounded
    // (`min_h(0)`): as a flex item in the Chat panel's column `left` would
    // otherwise grow to its content and nothing would ever scroll.
    // `chat` is `Some(auto-hide)` when this call's transcript is drawn.
    let composer = chat.and_then(|autohide| chat::composer(main, state, autohide, cx));
    let left = div()
        .flex()
        .flex_col()
        .gap_3()
        .flex_1()
        .min_w(px(0.))
        .min_h(px(0.))
        .child(chat::transcript(
            main,
            live,
            chat.map(|_| composer.is_some()),
            empty
                .into_iter()
                .map(IntoElement::into_any_element)
                .chain(turns),
            cx,
        ))
        .children(composer);
    // The whiteboard: its tools strip (`.live-board-tools`) above the board
    // area, where a markdown board is drawn natively and every other kind is
    // the web view (a native overlay positioned over that area).
    let right = div()
        .flex()
        .flex_col()
        .gap_2()
        .flex_1()
        .min_w(px(0.))
        .child(board_tools(main, live, cx))
        .child({
            let area = div()
                .id("live-board-web")
                .debug_selector(|| "live-board-web".to_string())
                .relative()
                .flex()
                .flex_col()
                .flex_1()
                .min_h(px(0.))
                .rounded(theme.radius)
                .border_1()
                .border_color(border)
                .children(board_area);
            if claim_board {
                pen::area(area, main, live).into_any_element()
            } else {
                area.into_any_element()
            }
        });
    Parts {
        controls,
        left,
        right,
        session: session.is_some(),
    }
}

/// The whiteboard's tools strip, a port of `.live-board-tools`: `‹ n/N ›`
/// (two boards or more), `more` (older boards remain), pin, new board (a
/// live session), zoom out / the zoom (reset) / zoom in, and fill / restore.
/// Right-aligned, 4px apart, each 28px square with a `--border` outline.
fn board_tools(main: &WeakEntity<Main>, live: &Live, cx: &App) -> AnyElement {
    let p = theme::palette(cx).clone();
    let count = live.boards.len();
    let at = whiteboard::clamp(live.board_view.index, count);
    let shown = live.shown_board();
    let zoom = live.board_zoom;
    let on = |f: fn(&mut Main, &mut Context<Main>)| {
        let main = main.clone();
        move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
            main.update(cx, f).ok();
        }
    };
    let label = live.board_label();
    // Unsent ink freezes the board: no stepping, new board, zoom or fill
    // (the web's `frozen`); a still does not follow the zoom either.
    let frozen = live.pen.frozen().is_some();
    let zoomable = !frozen && !shown.is_some_and(|b| live.pen.still_showing(b.id));
    // The count is always in the tree (its label `2/3: Plan` names the board
    // for loki); like the web, it shows only beside the steps.
    let steps = count > 1;
    let mut strip = div()
        .flex()
        .flex_wrap()
        .justify_end()
        .items_center()
        .gap_1()
        .text_color(p.muted)
        .when(steps, |d| {
            d.child(
                board_tool(
                    "live-board-prev",
                    "the previous board",
                    !frozen && at != Some(0),
                    cx,
                )
                .on_click(on(|m, cx| m.step_board(-1, cx)))
                .child("‹"),
            )
        })
        .child(
            tagged("live-board".to_string(), label)
                .role(Role::Label)
                .text_size(tokens::TEXT_XS)
                .whitespace_nowrap()
                .when(steps, |d| {
                    d.child(whiteboard::count(&live.boards, &live.board_view))
                }),
        )
        .when(steps, |d| {
            d.child(
                board_tool(
                    "live-board-next",
                    "the next board",
                    !frozen && at.is_some_and(|i| i + 1 < count),
                    cx,
                )
                .on_click(on(|m, cx| m.step_board(1, cx)))
                .child("›"),
            )
        })
        .when(live.history.has_more, |d| {
            d.child(
                board_tool("live-board-more", "load older boards", true, cx)
                    .w_auto()
                    .px(px(9.6))
                    .text_size(tokens::TEXT_XS)
                    .on_click(on(|m, cx| m.more_boards(cx)))
                    .child("more"),
            )
        });
    if let Some(board) = shown {
        let (id, pinned) = (board.id, board.pinned_at.is_some());
        let pin = main.clone();
        strip = strip.child(
            tip(
                board_tool(
                    "live-board-pin",
                    if pinned {
                        "unpin this board"
                    } else {
                        "pin this board"
                    },
                    true,
                    cx,
                ),
                if pinned {
                    "Pinned — click to unpin"
                } else {
                    "Pin this board"
                },
            )
            .when(pinned, |d| d.text_color(p.amber))
            .on_click(move |_, _, cx| {
                pin.update(cx, |m, cx| m.pin_board(id, !pinned, cx)).ok();
            })
            .child(if pinned { Glyph::PinFilled } else { Glyph::Pin }.icon(14.)),
        );
    }
    if live.live_session().is_some() {
        strip = strip.child(
            tip(
                board_tool("live-board-new", "start a new blank board", !frozen, cx),
                "New board",
            )
            .on_click(on(|m, cx| m.new_board(cx)))
            .child(Glyph::Plus.icon(14.)),
        );
    }
    strip = strip.children(pen::pen_tools(main, live, cx));
    if shown.is_some() {
        strip = strip
            .child(
                board_tool(
                    "live-board-zoom-out",
                    "zoom out",
                    zoomable && zoom > whiteboard::MIN_ZOOM,
                    cx,
                )
                .on_click(on(|m, cx| m.zoom_board(-1, cx)))
                .child("−"),
            )
            .child(
                board_tool("live-board-zoom-reset", "reset the view", zoomable, cx)
                    .w_auto()
                    .min_w(px(52.))
                    .px(px(5.6))
                    .text_size(tokens::TEXT_XS)
                    .on_click(on(|m, cx| m.zoom_board(0, cx)))
                    .child(whiteboard::zoom_label(zoom)),
            )
            .child(
                board_tool(
                    "live-board-zoom-in",
                    "zoom in",
                    zoomable && zoom < whiteboard::MAX_ZOOM,
                    cx,
                )
                .on_click(on(|m, cx| m.zoom_board(1, cx)))
                .child("+"),
            );
    }
    let max = live.board_max;
    strip
        .child(
            tip(
                board_tool(
                    "live-board-maximize",
                    if max {
                        "restore the whiteboard"
                    } else {
                        "fill the page with the whiteboard"
                    },
                    !frozen,
                    cx,
                ),
                if max {
                    "Restore (Esc)"
                } else {
                    "Fill the page"
                },
            )
            .on_click(on(|m, cx| m.toggle_board_max(cx)))
            .child(if max { Glyph::Restore } else { Glyph::Maximize }.icon(14.)),
        )
        .into_any_element()
}

/// One of the strip's buttons (`.live-board-step` / `.live-icon`): 28px
/// square, transparent, a 1px `--border` outline, `--muted`; disabled at 0.4
/// opacity (its action already stops at the end it is disabled for).
fn board_tool(id: &str, label: &str, enabled: bool, cx: &App) -> gpui::Stateful<gpui::Div> {
    let p = theme::palette(cx);
    let (border, hover) = (p.border, p.border_bright);
    tagged(id.to_string(), label.to_string())
        .size(px(28.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(tokens::RADIUS_SM)
        .border_1()
        .border_color(border)
        .text_color(p.muted)
        .when(!enabled, |d| d.opacity(0.4))
        .when(enabled, move |d| {
            d.cursor_pointer().hover(move |s| s.border_color(hover))
        })
}

/// A markdown board drawn natively (`.live-board-markdown.markdown-doc`): a
/// `--panel` sheet in the area's `--border` edge, scrolled
/// inside the area, its text scaled by the zoom.
fn board_markdown(
    main: &WeakEntity<Main>,
    live: &Live,
    id: i64,
    body: Option<&Result<String, String>>,
    cx: &App,
) -> AnyElement {
    let zoom = live.board_zoom;
    let theme = cx.theme();
    let p = theme::palette(cx);
    let inner = match body {
        None => div()
            .text_color(p.muted)
            .child("Loading…")
            .into_any_element(),
        Some(Err(e)) => div()
            .text_color(theme.danger)
            .child(e.clone())
            .into_any_element(),
        Some(Ok(text)) => TextView::markdown(("live-board-md", id as u64), text.clone())
            .selectable(true)
            .into_any_element(),
    };
    // The pen's ink sits inside the scrolled content (task 2984), so it
    // scrolls with what it was drawn over; its points are content
    // coordinates, unzoomed.
    let (width, height) = live.pen.area_size();
    let frame = crate::ink::Frame {
        width,
        height,
        scroll_left: 0.0,
        scroll_top: 0.0,
        zoom,
    };
    tagged("live-board-markdown".to_string(), format!("board {id}"))
        .role(Role::Group)
        .flex_1()
        .min_h(px(0.))
        .overflow_y_scroll()
        .track_scroll(&live.pen.md_scroll)
        .bg(p.panel)
        // `.markdown-doc`'s 0.92rem (14.72px) and `1rem 1.25rem` padding.
        .text_size(px(14.72) * zoom)
        .child(
            div()
                .relative()
                .min_h_full()
                .px(tokens::SPACE_1 * 1.25 * zoom)
                .py(tokens::SPACE_1 * zoom)
                .child(inner)
                .child(pen::overlay(main, live, id, frame, cx)),
        )
        .into_any_element()
}

/// Join / Leave: label `joined` once audio is flowing, else `not joined`.
fn join_switch(main: &WeakEntity<Main>, live: &Live, cx: &App) -> AnyElement {
    let main = main.clone();
    let label = if live.joined { "joined" } else { "not joined" };
    let text = match (live.audio.is_some(), live.joined) {
        (false, _) => "Join",
        (true, false) => "Joining… (press to cancel)",
        (true, true) => "Leave",
    };
    // Joined, leaving is the web's Detach: its unplugged cord (`DetachMark`).
    let switch = theme::button(
        tip(
            tagged("live-join".to_string(), label.to_string()).role(Role::Switch),
            text,
        ),
        live.joined,
        true,
        cx,
    )
    .on_click(move |_, _, cx| {
        main.update(cx, |m, cx| m.toggle_join(cx)).ok();
    });
    if live.joined && live.audio.is_some() {
        switch.child(Glyph::Detach.icon(16.)).into_any_element()
    } else {
        switch.child(text).into_any_element()
    }
}

/// The mic switch: disabled until naru-audio's first `state`.
fn mic_switch(main: &WeakEntity<Main>, mic: &Mic, cx: &App) -> AnyElement {
    let connecting = *mic == Mic::Connecting;
    let main = main.clone();
    let on = matches!(mic, Mic::Mode(m) if m == "live");
    let switch = theme::button(
        tip(
            tagged("live-mic".to_string(), mic.label().to_string()).role(Role::Switch),
            mic_text(mic),
        ),
        on,
        !connecting,
        cx,
    )
    .child(
        // Slashed only when muted: ambient still hears.
        if matches!(mic, Mic::Mode(m) if m == "muted") {
            Glyph::MicSlashed
        } else {
            Glyph::Mic
        }
        .icon(16.),
    );
    if connecting {
        return switch.into_any_element();
    }
    switch
        .on_click(move |_, _, cx| {
            main.update(cx, |m, _| m.toggle_mic()).ok();
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_thumbnail_keeps_the_pictures_shape_and_never_grows() {
        let png = |w: u32, h: u32| {
            let mut b = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
            b.extend(w.to_be_bytes());
            b.extend(h.to_be_bytes());
            b
        };
        assert_eq!(thumb_size(&png(700, 293)), (192.0, 192.0 * 293.0 / 700.0));
        assert_eq!(thumb_size(&png(300, 600)), (72.0, 144.0));
        assert_eq!(thumb_size(&png(10, 20)), (10.0, 20.0));
        assert_eq!(thumb_size(b"nope"), (192.0, 144.0));
    }

    fn turn(id: i64) -> Turn {
        Turn {
            id,
            role: "user".into(),
            text: format!("t{id}"),
            played_at: None,
            image_path: None,
        }
    }

    #[test]
    fn turns_merge_oldest_first_without_duplicates() {
        let mut turns = vec![turn(3), turn(5)];
        assert!(merge_turns(&mut turns, vec![turn(4), turn(5), turn(2)]));
        assert_eq!(turns.iter().map(|t| t.id).collect::<Vec<_>>(), [2, 3, 4, 5]);
        assert!(!merge_turns(&mut turns, vec![turn(4)]));
    }

    #[test]
    fn the_socket_url_follows_the_serve_base() {
        assert_eq!(
            ws_url("http://127.0.0.1:7771"),
            "ws://127.0.0.1:7771/v1/audio/live"
        );
        assert_eq!(
            ws_url("http://127.0.0.1:7771/"),
            "ws://127.0.0.1:7771/v1/audio/live"
        );
        assert_eq!(ws_url("https://h:1"), "wss://h:1/v1/audio/live");
    }

    #[test]
    fn a_press_asks_for_the_other_mode() {
        assert_eq!(toggle_target("live"), "muted");
        assert_eq!(toggle_target("muted"), "live");
        assert_eq!(toggle_target("ambient"), "live");
        assert_eq!(toggle_target("idle"), "live");
    }

    #[test]
    fn a_state_counts_only_above_the_last_seq_since_ready() {
        let mut gate = SeqGate::default();
        assert!(gate.accept(1));
        assert!(gate.accept(4));
        assert!(!gate.accept(4));
        assert!(!gate.accept(2));
        gate.ready();
        assert!(gate.accept(1));
    }

    #[test]
    fn events_and_frames_parse_and_build() {
        assert_eq!(
            parse_event(r#"{"type":"state","mode":"muted","seq":3,"agent_speaking":false}"#),
            Server::State {
                mode: "muted".into(),
                seq: 3
            }
        );
        assert_eq!(
            parse_event(r#"{"type":"ready","role":"control"}"#),
            Server::Ready
        );
        assert_eq!(parse_event(r#"{"type":"level","rms":0.1}"#), Server::Other);
        assert_eq!(parse_event(r#"{"type":"state"}"#), Server::Other);
        assert_eq!(parse_event("nope"), Server::Other);
        assert_eq!(
            parse_event(
                r#"{"type":"error","code":"invalid_request","message":"bad","fatal":true}"#
            ),
            Server::Error("invalid_request: bad".into())
        );
        let start: Value = serde_json::from_str(&start_message("7", "live")).unwrap();
        assert_eq!(
            start,
            json!({"type":"start","role":"control","conversation":"7","mode":"live"})
        );
        let mode: Value = serde_json::from_str(&mode_message("muted")).unwrap();
        assert_eq!(mode, json!({"type": "mode", "mode": "muted"}));
        assert_eq!(conversation(12), "12");
    }

    #[test]
    fn the_mic_labels_are_the_modes_or_connecting() {
        assert_eq!(Mic::Connecting.label(), "connecting");
        assert_eq!(Mic::Mode("muted".into()).label(), "muted");
        assert_eq!(speaker("user"), "You");
        assert_eq!(speaker("naru"), "Naru");
    }

    fn said(id: i64, role: &str, text: &str, played: bool) -> Turn {
        Turn {
            id,
            role: role.into(),
            text: text.into(),
            played_at: played.then(|| "2026-01-01 00:00:00".into()),
            image_path: None,
        }
    }

    #[test]
    fn an_unclaimed_conversation_or_ours_may_be_spoken() {
        assert!(may_speak(None, "me"));
        assert!(may_speak(Some("me"), "me"));
        assert!(!may_speak(Some("other"), "me"));
    }

    #[test]
    fn the_claim_is_refreshed_only_while_serve_names_this_client_and_it_is_old() {
        let old = Some(SPEAKER_REFRESH);
        let fresh = Some(Duration::from_secs(1));
        assert!(needs_refresh(Some("me"), "me", old));
        assert!(needs_refresh(Some("me"), "me", None));
        assert!(!needs_refresh(Some("me"), "me", fresh));
        assert!(!needs_refresh(Some("other"), "me", old));
        assert!(!needs_refresh(None, "me", old));
    }

    #[test]
    fn speech_picks_the_oldest_due_naru_turn_in_order() {
        let turns = vec![
            said(1, "naru", "history", false), // on the page at join
            said(2, "user", "me talking", false),
            said(3, "naru", "", false), // a pure action
            said(4, "naru", "already heard", true),
            said(5, "naru", "first due", false),
            said(6, "naru", "second due", false),
        ];
        let mut handled = std::collections::HashSet::new();
        let next = |h: &std::collections::HashSet<i64>, speaker: Option<&str>| {
            next_speak(&turns, speaker, "me", 1, h).map(|t| t.id)
        };
        assert_eq!(next(&handled, None), Some(5));
        handled.insert(5);
        assert_eq!(next(&handled, Some("me")), Some(6));
        handled.insert(6);
        assert_eq!(next(&handled, None), None);
        // Another client holds the voice: nothing is due.
        assert_eq!(next(&Default::default(), Some("other")), None);
    }

    #[test]
    fn a_client_id_is_desktop_and_hex_and_differs_each_time() {
        let (a, b) = (new_client_id(), new_client_id());
        assert!(a.starts_with("desktop-") && a.len() == 8 + 32, "{a}");
        assert!(a[8..].chars().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(a, b);
    }
}
