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

use crate::Main;
use crate::inbox::button;
use crate::panels::tagged;
use crate::serve::Serve;
use futures::StreamExt as _;
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use futures::{FutureExt as _, select_biased};
use gpui::AppContext as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Context, Entity, InteractiveElement, IntoElement, ParentElement, Role,
    ScrollHandle, StatefulInteractiveElement, Styled, Subscription, Task, WeakEntity, Window, div,
    px,
};
use gpui_component::ActiveTheme;
use gpui_component::input::{Input, InputEvent, InputState};
use serde::Deserialize;
use serde_json::{Value, json};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::Duration;

pub const ROUTE: &str = "live";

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
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Turn {
    pub id: i64,
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub text: String,
}

/// The part of `GET /api/live` the screen uses.
#[derive(Debug, Deserialize)]
pub struct Snapshot {
    #[serde(default)]
    pub session: Option<Session>,
    #[serde(default)]
    pub turns: Vec<Turn>,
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
    let (mut ws, _) = tungstenite::client(url, stream).map_err(|e| e.to_string())?;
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

pub struct Live {
    /// Set by [`Main::attach_live`]; without it nothing polls (the headless
    /// tests of the other screens never reach serve).
    serve: Option<Serve>,
    /// `None` until the first poll answers.
    session: Option<Option<Session>>,
    turns: Vec<Turn>,
    /// The session `turns` belong to.
    turns_session: Option<i64>,
    mic: Mic,
    link: Option<Link>,
    /// The last poll's failure, cleared by the next good one.
    poll_error: Option<String>,
    /// naru-audio's last `error` event, cleared by its next `state`.
    mic_error: Option<String>,
    /// A typed line is on its way to serve; a second send waits for it.
    sending: bool,
    /// The last action's failure.
    action_error: Option<String>,
    input: Entity<InputState>,
    scroll: ScrollHandle,
    /// Wakes the poll loop early (after an action).
    poke: Option<UnboundedSender<()>>,
    _poll: Option<Task<()>>,
    _typed: Subscription,
}

impl Live {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Main>) -> Live {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Say something to Naru…"));
        let typed = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.send_live(window, cx);
            }
        });
        Live {
            serve: None,
            session: None,
            turns: Vec::new(),
            turns_session: None,
            mic: Mic::Connecting,
            link: None,
            poll_error: None,
            mic_error: None,
            sending: false,
            action_error: None,
            input,
            scroll: ScrollHandle::new(),
            poke: None,
            _poll: None,
            _typed: typed,
        }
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
    }
}

impl Main {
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
                    live.turns_session = id;
                }
                // A cursor taken for another session skipped this one's
                // first turns: drop the answer and ask again from the start.
                let stale = id != asked_session && asked_after.is_some();
                if !stale && merge_turns(&mut live.turns, snapshot.turns) {
                    live.scroll.scroll_to_bottom();
                }
                live.session = Some(snapshot.session);
                self.sync_mic_link(cx);
                if stale {
                    self.live_poll_now();
                }
            }
        }
        cx.notify();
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
                self.live.mic = Mic::Mode(mode);
            }
            MicEvent::Error(why) => self.live.mic_error = Some(why),
        }
        cx.notify();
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
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(serve) = self.live.serve.clone() else {
            return;
        };
        self.live.action_error = None;
        let answer = cx.background_executor().spawn(async move { call(&serve) });
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            this.update_in(cx, |this, window, cx| {
                this.live.sending = false;
                match answer {
                    Ok(_) if clear_input => {
                        let input = this.live.input.clone();
                        input.update(cx, |s, cx| s.set_value("", window, cx));
                    }
                    Ok(_) => {}
                    Err(e) => this.live.action_error = Some(e),
                }
                this.live_poll_now();
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn start_live(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.live_call(|s| s.post("/api/live", &json!({})), false, window, cx);
    }

    fn end_live(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.live_call(|s| s.delete("/api/live"), false, window, cx);
    }

    fn send_live(&mut self, window: &Window, cx: &mut Context<Self>) {
        let text = self.live.input.read(cx).value().trim().to_string();
        if text.is_empty() || self.live.live_session().is_none() || self.live.sending {
            return;
        }
        self.live.sending = true;
        self.live_call(
            move |s| s.post("/api/live/utterance", &json!({"text": text})),
            true,
            window,
            cx,
        );
    }

    /// The live screen's state.
    pub fn live(&self) -> &Live {
        &self.live
    }
}

// ---- drawing ------------------------------------------------------------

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

/// The live screen, or `None` on any other screen.
pub fn render(main: &WeakEntity<Main>, state: &Main, cx: &App) -> Option<AnyElement> {
    if state.screen() != ROUTE {
        return None;
    }
    let live = &state.live;
    let theme = cx.theme();
    let (border, muted) = (theme.border, theme.muted_foreground);
    let session = live.live_session();
    let summary = match (&live.session, session) {
        (_, Some(s)) => format!("Session #{} · live", s.id),
        (Some(Some(s)), None) => format!("Session #{} · {}", s.id, s.status),
        (Some(None), None) => "No live conversation".to_string(),
        (None, None) => "Loading…".to_string(),
    };
    let (start, end, send) = (main.clone(), main.clone(), main.clone());
    let controls = div()
        .flex()
        .items_center()
        .gap_2()
        .child(
            tagged("live-session".to_string(), summary.clone())
                .role(Role::Label)
                .child(summary),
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
                button("live-end".to_string(), "End", cx).on_click(move |_, window, cx| {
                    end.update(cx, |m, cx| m.end_live(window, cx)).ok();
                }),
            )
            .child(mic_switch(main, &live.mic, cx))
        });
    let turns = live.turns.iter().map(|turn| {
        let who = speaker(&turn.role);
        let label = format!("{who}: {}", turn.text);
        tagged(format!("live-turn-{}", turn.id), label)
            .role(Role::Label)
            .flex()
            .gap_2()
            .child(
                div()
                    .w(px(48.))
                    .flex_none()
                    .text_color(muted)
                    .child(who.to_string()),
            )
            .child(div().flex_1().min_w(px(0.)).child(turn.text.clone()))
    });
    Some(
        tagged("live".to_string(), "Live")
            .role(Role::Group)
            .flex_1()
            .min_h(px(0.))
            .flex()
            .flex_col()
            .gap_3()
            .child(controls)
            .when_some(live.error().map(str::to_string), |d, error| {
                d.child(
                    tagged("live-error".to_string(), error.clone())
                        .role(Role::Label)
                        .text_color(theme.danger)
                        .child(error),
                )
            })
            .child(
                div()
                    .id("live-turns")
                    .track_scroll(&live.scroll)
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_2()
                    .rounded(theme.radius)
                    .border_1()
                    .border_color(border)
                    .children(turns),
            )
            .when(session.is_some(), |d| {
                d.child(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .debug_selector(|| "live-input".to_string())
                                .child(
                                    Input::new(&live.input)
                                        .accessibility_id("live-input")
                                        .aria_label("Message to Naru"),
                                ),
                        )
                        .child(button("live-send".to_string(), "Send", cx).on_click(
                            move |_, window, cx| {
                                send.update(cx, |m, cx| m.send_live(window, cx)).ok();
                            },
                        )),
                )
            })
            .into_any_element(),
    )
}

/// The mic switch: disabled until naru-audio's first `state`.
fn mic_switch(main: &WeakEntity<Main>, mic: &Mic, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let (hot, border) = (theme.list_active, theme.border);
    let connecting = *mic == Mic::Connecting;
    let main = main.clone();
    let switch = tagged("live-mic".to_string(), mic.label().to_string())
        .role(Role::Switch)
        .px_2()
        .h(px(24.))
        .flex()
        .items_center()
        .rounded(theme.radius)
        .border_1()
        .border_color(border)
        .child(mic_text(mic));
    if connecting {
        return switch.opacity(0.5).into_any_element();
    }
    switch
        .hover(move |s| s.bg(hot))
        .on_click(move |_, _, cx| {
            main.update(cx, |m, _| m.toggle_mic()).ok();
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn turn(id: i64) -> Turn {
        Turn {
            id,
            role: "user".into(),
            text: format!("t{id}"),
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
}
