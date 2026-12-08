//! Server-side terminal sessions: a shell in a PTY that outlives the websocket
//! showing it (`docs/terminal.md`).
//!
//! A session owns the PTY master, a writer thread, a reader thread and a
//! `vt100::Parser` that mirrors the screen. The reader thread feeds each chunk
//! to the parser and broadcasts it under **one** lock; [`Registry::attach`]
//! builds its snapshot and subscribes under that same lock, so a reattaching
//! socket gets the screen as of now and then every later byte — no gap, no
//! duplicate. A socket closing is a detach; the shell ends only when it exits,
//! when it has been detached for the idle timeout, or on [`Registry::close`].
//!
//! Nothing here is Unix-only: it is portable-pty and vt100 throughout, so a
//! ConPTY target needs no change.

use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::num::NonZeroU16;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::sync::broadcast;

/// Rows of scrollback the parser keeps — matches xterm.js's `scrollback` in
/// `PtyTerminal.tsx`.
const SCROLLBACK: usize = 5000;
/// Output chunks a slow socket may fall behind before it is resynced.
const CHANNEL_CAP: usize = 256;
/// A detached session's default lifetime.
const DEFAULT_IDLE: Duration = Duration::from_secs(30 * 60);

/// `(project, session id)` — the global page's shells use `None`.
pub type Key = (Option<i64>, String);

/// One item on a session's broadcast channel.
#[derive(Clone, Debug)]
pub enum Event {
    /// Raw terminal output, in the order the shell wrote it.
    Out(Vec<u8>),
    /// The session is over (shell exited, idle reap, or explicit close).
    Exit,
}

/// A session id as the wire carries it: 1..=64 of `[A-Za-z0-9_-]`.
pub fn valid_session_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn nz(n: u16) -> NonZeroU16 {
    NonZeroU16::new(n).unwrap_or(NonZeroU16::MIN)
}

struct State {
    parser: vt100::Parser,
    /// Dropped once the session is over, so the PTY fds go with the shell.
    master: Option<Box<dyn MasterPty + Send>>,
    attached: usize,
    /// Bumped on every attach and detach so a stale idle timer never kills a
    /// session that was reattached (or reattached and detached again).
    epoch: u64,
    exited: bool,
}

struct Inner {
    sessions: Mutex<HashMap<Key, Arc<Session>>>,
    idle: Duration,
    /// Broadcast channel capacity per session (small only in tests).
    chan_cap: usize,
}

struct Session {
    key: Key,
    pid: Option<u32>,
    state: Mutex<State>,
    tx: broadcast::Sender<Event>,
    input: Sender<Vec<u8>>,
    child: Mutex<Option<Box<dyn Child + Send + Sync>>>,
    reg: Arc<Inner>,
}

/// The shared handle every server task holds.
#[derive(Clone)]
pub struct Registry {
    inner: Arc<Inner>,
}

impl Default for Registry {
    fn default() -> Self {
        Self::new()
    }
}

impl Registry {
    /// Idle timeout from `NARU_TERMINAL_IDLE_SECS` (or `MESA_…`), else 30 min.
    pub fn new() -> Self {
        let idle = crate::core::env::var("TERMINAL_IDLE_SECS")
            .and_then(|v| v.trim().parse::<u64>().ok())
            .map(Duration::from_secs)
            .unwrap_or(DEFAULT_IDLE);
        Self::with_idle(idle)
    }

    pub fn with_idle(idle: Duration) -> Self {
        Self::with_idle_and_cap(idle, CHANNEL_CAP)
    }

    fn with_idle_and_cap(idle: Duration, chan_cap: usize) -> Self {
        Registry {
            inner: Arc::new(Inner {
                sessions: Mutex::new(HashMap::new()),
                idle,
                chan_cap,
            }),
        }
    }

    /// Attaches to the session under `key`, spawning `make_cmd()` in a PTY of
    /// `size` when there is none. An existing session is resized to `size`
    /// first; either way the returned [`Attachment`] carries the snapshot to
    /// send before any live output.
    pub fn attach(
        &self,
        key: Key,
        size: PtySize,
        make_cmd: impl FnOnce() -> CommandBuilder,
    ) -> Result<Attachment, String> {
        let mut map = lock(&self.inner.sessions);
        if let Some(s) = map.get(&key)
            && lock(&s.state).exited
        {
            map.remove(&key);
        }
        let session = match map.get(&key) {
            Some(s) => s.clone(),
            None => {
                let s = Session::spawn(&self.inner, key.clone(), size, make_cmd())?;
                map.insert(key, s.clone());
                s
            }
        };
        let (snapshot, rx, _) = session.snapshot_and_subscribe(Some(size), true);
        drop(map);
        Ok(Attachment {
            session,
            rx,
            snapshot,
        })
    }

    /// Ends the session under `key`; `false` when there is none.
    pub fn close(&self, key: &Key) -> bool {
        let removed = lock(&self.inner.sessions).remove(key);
        match removed {
            Some(s) => {
                s.shutdown();
                true
            }
            None => false,
        }
    }

    /// How many sessions are registered (tests and diagnostics).
    pub fn len(&self) -> usize {
        lock(&self.inner.sessions).len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl Inner {
    fn remove_if_same(&self, s: &Arc<Session>) {
        let mut map = lock(&self.sessions);
        if map.get(&s.key).is_some_and(|cur| Arc::ptr_eq(cur, s)) {
            map.remove(&s.key);
        }
    }

    /// The idle timer's body: ends `s` only if it is still the registered
    /// session, still detached, and not reattached since generation `epoch`.
    fn close_if_idle(&self, s: &Arc<Session>, epoch: u64) {
        let mut map = lock(&self.sessions);
        let idle = {
            let st = lock(&s.state);
            st.attached == 0 && st.epoch == epoch && !st.exited
        };
        if idle && map.get(&s.key).is_some_and(|cur| Arc::ptr_eq(cur, s)) {
            map.remove(&s.key);
            drop(map);
            s.shutdown();
        }
    }
}

impl Session {
    fn spawn(
        reg: &Arc<Inner>,
        key: Key,
        size: PtySize,
        cmd: CommandBuilder,
    ) -> Result<Arc<Session>, String> {
        let pair = native_pty_system()
            .openpty(size)
            .map_err(|e| format!("openpty: {e}"))?;
        let mut child = pair
            .slave
            .spawn_command(cmd)
            .map_err(|e| format!("spawn pty command: {e}"))?;
        drop(pair.slave);
        let master = pair.master;
        // Past this point every error path must reap the child, as `pump_pty`
        // does — dropping the master SIGHUPs it but nothing else waits.
        let reader = master.try_clone_reader();
        let writer = master.take_writer();
        let (mut reader, mut writer) = match (reader, writer) {
            (Ok(r), Ok(w)) => (r, w),
            (r, w) => {
                let _ = child.kill();
                let _ = child.wait();
                let e = r.err().map(|e| e.to_string());
                return Err(format!(
                    "pty io: {}",
                    e.or_else(|| w.err().map(|e| e.to_string()))
                        .unwrap_or_default()
                ));
            }
        };
        let (tx, _) = broadcast::channel(reg.chan_cap);
        let (input, in_rx) = std::sync::mpsc::channel::<Vec<u8>>();
        // Keystroke pump: blocking PTY writes on their own thread.
        std::thread::spawn(move || {
            while let Ok(bytes) = in_rx.recv() {
                if writer
                    .write_all(&bytes)
                    .and_then(|_| writer.flush())
                    .is_err()
                {
                    break;
                }
            }
        });
        let session = Arc::new(Session {
            key,
            pid: child.process_id(),
            state: Mutex::new(State {
                parser: vt100::Parser::new(nz(size.rows), nz(size.cols), SCROLLBACK),
                master: Some(master),
                attached: 0,
                epoch: 0,
                exited: false,
            }),
            tx,
            input,
            child: Mutex::new(Some(child)),
            reg: reg.clone(),
        });
        let s = session.clone();
        std::thread::spawn(move || {
            let mut buf = [0u8; 8192];
            while let Ok(n) = reader.read(&mut buf) {
                if n == 0 {
                    break;
                }
                // One lock for process + broadcast: see the module doc.
                let mut st = lock(&s.state);
                st.parser.process(&buf[..n]);
                let _ = s.tx.send(Event::Out(buf[..n].to_vec()));
            }
            s.finish();
        });
        Ok(session)
    }

    /// Resizes (when `size`), snapshots and subscribes under one lock. The
    /// last item is whether the session is already over.
    fn snapshot_and_subscribe(
        &self,
        size: Option<PtySize>,
        attach: bool,
    ) -> (Vec<u8>, broadcast::Receiver<Event>, bool) {
        let mut st = lock(&self.state);
        if let Some(size) = size {
            resize_locked(&mut st, size);
        }
        if attach {
            st.attached += 1;
            st.epoch += 1;
        }
        let snap = snapshot(&mut st.parser);
        (snap, self.tx.subscribe(), st.exited)
    }

    fn detach(self: &Arc<Self>) {
        let epoch = {
            let mut st = lock(&self.state);
            st.attached = st.attached.saturating_sub(1);
            if st.attached > 0 || st.exited {
                return;
            }
            st.epoch += 1;
            st.epoch
        };
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            return;
        };
        // The sleeper must not keep a closed or exited session (its fds,
        // threads and parser) alive for the whole timeout.
        let reg = self.reg.clone();
        let weak = Arc::downgrade(self);
        handle.spawn(async move {
            tokio::time::sleep(reg.idle).await;
            if let Some(me) = weak.upgrade() {
                reg.close_if_idle(&me, epoch);
            }
        });
    }

    /// The reader thread's exit: the shell is gone.
    fn finish(self: &Arc<Self>) {
        {
            let mut st = lock(&self.state);
            st.exited = true;
            st.master = None;
        }
        self.reg.remove_if_same(self);
        let _ = self.tx.send(Event::Exit);
        self.reap();
    }

    /// Explicit close / idle reap: end the shell, tell the sockets, and wait
    /// for the child off the caller's thread.
    fn shutdown(self: &Arc<Self>) {
        {
            let mut st = lock(&self.state);
            st.exited = true;
            st.master = None;
        }
        let _ = self.tx.send(Event::Exit);
        let me = self.clone();
        std::thread::spawn(move || me.reap());
    }

    /// Kill then wait, so no zombie is left; whoever gets here first does it.
    fn reap(&self) {
        let child = lock(&self.child).take();
        if let Some(mut child) = child {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn resize_locked(st: &mut State, size: PtySize) {
    if let Some(master) = &st.master {
        let _ = master.resize(size);
    }
    st.parser.set_size(nz(size.rows), nz(size.cols));
}

/// One socket's hold on a session. Dropping it is the detach.
pub struct Attachment {
    session: Arc<Session>,
    rx: broadcast::Receiver<Event>,
    snapshot: Vec<u8>,
}

impl Attachment {
    /// The screen as of the attach — send it before anything from [`recv`].
    pub fn take_snapshot(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.snapshot)
    }

    pub fn pid(&self) -> Option<u32> {
        self.session.pid
    }

    /// The next event. A lagged receiver is resynced here: the returned
    /// `Out` is a fresh snapshot (it starts with a reset) and the receiver is
    /// replaced under the same lock, so nothing is repeated or skipped.
    /// `Exit` when the session is over.
    pub async fn recv(&mut self) -> Event {
        match self.rx.recv().await {
            Ok(ev) => ev,
            Err(broadcast::error::RecvError::Lagged(_)) => {
                let (snap, rx, exited) = self.session.snapshot_and_subscribe(None, false);
                if exited {
                    return Event::Exit;
                }
                self.rx = rx;
                Event::Out(snap)
            }
            Err(broadcast::error::RecvError::Closed) => Event::Exit,
        }
    }

    /// Keystrokes for the shell; `false` once the session is gone.
    pub fn write(&self, bytes: Vec<u8>) -> bool {
        self.session.input.send(bytes).is_ok()
    }

    pub fn resize(&self, size: PtySize) {
        resize_locked(&mut lock(&self.session.state), size);
    }
}

impl Drop for Attachment {
    fn drop(&mut self) {
        self.session.detach();
    }
}

/// Bytes that rebuild `parser`'s screen in a fresh xterm.js: a reset, the main
/// screen's scrollback, the visible screen with colours and the cursor, the
/// input modes, and — when a full-screen program is up — the alternate screen
/// on top (`ESC [ ? 1049 h`). Because it starts with a reset it also works as
/// a resync on a terminal that already shows something.
///
/// vt100 cannot be cloned and has no view of the main grid while the alternate
/// one is active, so for that case the parser is briefly taken out of the
/// alternate screen (`?1049l`), the main screen dumped, and the alternate
/// screen put back by re-feeding its own formatted dump after `?1049h`. The
/// caller holds the session lock throughout, so no output interleaves.
///
/// Limit: vt100 clears the alternate grid's scroll region (DECSTBM), saved
/// cursor and origin mode on that `?1049l`/`?1049h` round trip, and the
/// formatted dump never carried them to the client anyway. After a reattach a
/// full-screen program that had set a scroll region or saved the cursor does
/// not get those back until it redraws (a window resize or Ctrl-L does it).
pub fn snapshot(parser: &mut vt100::Parser) -> Vec<u8> {
    let mut out = String::from("\x1bc\x1b[3J");
    let alt = parser.screen().alternate_screen().then(|| {
        let dump = parser.screen().contents_formatted();
        parser.process(b"\x1b[?1049l");
        dump
    });

    let screen = parser.screen_mut();
    let (rows, cols) = screen.size();
    let scrollback = screen.scrollback_len();
    // Scrollback, oldest first: the top visible row at each scroll offset.
    // The rows go to xterm as lines; the screen-height of newlines after them
    // pushes every one of them out of the viewport into xterm's scrollback,
    // and the visible screen is then drawn over a clean viewport.
    for off in (1..=scrollback).rev() {
        screen.set_scrollback(off);
        if let Some(row) = screen.rows_formatted(0, cols.get()).next() {
            out.push_str("\x1b[m");
            out.push_str(&row);
            out.push_str("\x1b[m\r\n");
        }
    }
    screen.set_scrollback(0);
    if scrollback > 0 {
        for _ in 1..rows.get() {
            out.push_str("\r\n");
        }
    }
    out.push_str(&screen.contents_formatted());

    if let Some(dump) = alt {
        out.push_str("\x1b[?1049h");
        out.push_str(&dump);
        parser.process(b"\x1b[?1049h");
        parser.process(dump.as_bytes());
    }
    out.push_str(&parser.screen().input_mode_formatted());
    out.into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn size(rows: u16, cols: u16) -> PtySize {
        PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        }
    }

    fn parser(rows: u16, cols: u16) -> vt100::Parser {
        vt100::Parser::new(nz(rows), nz(cols), SCROLLBACK)
    }

    /// Replays `snap` into a fresh parser of the same size.
    fn replay(src: &mut vt100::Parser, rows: u16, cols: u16) -> vt100::Parser {
        let mut dst = parser(rows, cols);
        dst.process(&snapshot(src));
        dst
    }

    #[test]
    fn snapshot_roundtrips_colours_and_cursor() {
        let mut p = parser(10, 40);
        p.process(b"plain \x1b[1;31mbold red\x1b[0m \x1b[48;5;21mblue bg\x1b[0m\r\n");
        p.process(b"\x1b[4;7Hmid\x1b[2;3H\x1b[?25l");
        let dst = replay(&mut p, 10, 40);
        assert_eq!(
            dst.screen().contents_formatted(),
            p.screen().contents_formatted()
        );
        assert_eq!(dst.screen().cursor_position(), p.screen().cursor_position());
        assert!(dst.screen().hide_cursor());
    }

    #[test]
    fn snapshot_carries_input_modes() {
        let mut p = parser(5, 20);
        p.process(b"\x1b[?2004h\x1b[?1h\x1b[?1000h\x1b[?1006h\x1b=");
        let dst = replay(&mut p, 5, 20);
        let s = dst.screen();
        assert!(s.bracketed_paste());
        assert!(s.application_cursor());
        assert!(s.application_keypad());
        assert_eq!(
            s.mouse_protocol_mode(),
            vt100::MouseProtocolMode::PressRelease
        );
        assert_eq!(
            s.mouse_protocol_encoding(),
            vt100::MouseProtocolEncoding::Sgr
        );
    }

    #[test]
    fn snapshot_roundtrips_scrollback() {
        let mut p = parser(5, 30);
        for i in 0..40 {
            p.process(format!("\x1b[3{}mline {i}\x1b[0m\r\n", i % 8).as_bytes());
        }
        assert!(p.screen().scrollback_len() > 30);
        let mut dst = replay(&mut p, 5, 30);
        assert_eq!(dst.screen().scrollback_len(), p.screen().scrollback_len());
        assert_eq!(
            dst.screen().contents_formatted(),
            p.screen().contents_formatted()
        );
        // Every scrollback row, in order and with its colour.
        let n = p.screen().scrollback_len();
        for off in 1..=n {
            p.screen_mut().set_scrollback(off);
            dst.screen_mut().set_scrollback(off);
            assert_eq!(
                dst.screen().rows_formatted(0, 30).next(),
                p.screen().rows_formatted(0, 30).next(),
                "scrollback offset {off}"
            );
        }
    }

    #[test]
    fn snapshot_roundtrips_alternate_screen() {
        // The expectation is an independent parser fed the raw program
        // output, never the source parser's own dump.
        let feed = |p: &mut vt100::Parser| {
            for i in 0..12 {
                p.process(format!("main {i}\r\n").as_bytes());
            }
            p.process(b"\x1b[?1049h\x1b[2J\x1b[1;1H\x1b[7mVIM\x1b[0m\x1b[3;5Halt body\x1b[?1000h");
        };
        let mut p = parser(6, 30);
        feed(&mut p);
        let mut exp = parser(6, 30);
        feed(&mut exp);
        assert!(p.screen().alternate_screen());
        let mut dst = replay(&mut p, 6, 30);
        // The source parser is left exactly as it was.
        assert!(p.screen().alternate_screen());
        assert_eq!(
            p.screen().contents_formatted(),
            exp.screen().contents_formatted()
        );
        assert!(dst.screen().alternate_screen());
        assert_eq!(
            dst.screen().contents_formatted(),
            exp.screen().contents_formatted()
        );
        assert_eq!(
            dst.screen().mouse_protocol_mode(),
            vt100::MouseProtocolMode::PressRelease
        );
        // Leaving vim brings back the main screen and its scrollback.
        dst.process(b"\x1b[?1049l");
        p.process(b"\x1b[?1049l");
        exp.process(b"\x1b[?1049l");
        assert!(!dst.screen().alternate_screen());
        assert!(exp.screen().scrollback_len() > 0);
        assert_eq!(dst.screen().scrollback_len(), exp.screen().scrollback_len());
        assert_eq!(
            dst.screen().contents_formatted(),
            exp.screen().contents_formatted()
        );
        assert_eq!(
            p.screen().contents_formatted(),
            exp.screen().contents_formatted()
        );
    }

    #[test]
    fn session_ids_are_validated() {
        assert!(valid_session_id("0a1b2c3d-1111-2222-3333-444455556666"));
        assert!(valid_session_id("a_B-9"));
        assert!(!valid_session_id(""));
        assert!(!valid_session_id(&"x".repeat(65)));
        assert!(valid_session_id(&"x".repeat(64)));
        assert!(!valid_session_id("a/b"));
        assert!(!valid_session_id("a b"));
        assert!(!valid_session_id("é"));
    }

    #[cfg(unix)]
    mod pty {
        use super::*;
        use std::time::Instant;

        fn sh() -> CommandBuilder {
            let mut cmd = CommandBuilder::new("/bin/sh");
            cmd.env("TERM", "xterm-256color");
            cmd
        }

        fn key(id: &str) -> Key {
            (None, id.to_string())
        }

        /// Reads events until `needle` shows up in the concatenated output.
        async fn read_until(att: &mut Attachment, needle: &str) -> String {
            let mut seen = String::new();
            let deadline = Instant::now() + Duration::from_secs(10);
            while !seen.contains(needle) {
                let left = deadline.saturating_duration_since(Instant::now());
                match tokio::time::timeout(left, att.recv()).await {
                    Ok(Event::Out(b)) => seen.push_str(&String::from_utf8_lossy(&b)),
                    Ok(Event::Exit) => panic!("session ended; saw {seen:?}"),
                    Err(_) => panic!("timed out waiting for {needle:?}; saw {seen:?}"),
                }
            }
            seen
        }

        fn alive(pid: u32) -> bool {
            std::process::Command::new("ps")
                .args(["-p", &pid.to_string()])
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false)
        }

        async fn gone(pid: u32) -> bool {
            let deadline = Instant::now() + Duration::from_secs(10);
            while Instant::now() < deadline {
                if !alive(pid) {
                    return true;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            false
        }

        #[tokio::test]
        async fn reattach_replays_screen_and_continues_live() {
            let reg = Registry::with_idle(Duration::from_secs(60));
            let mut a = reg.attach(key("s1"), size(24, 80), sh).unwrap();
            let pid = a.pid().unwrap();
            let _ = a.take_snapshot();
            a.write(b"printf 'MARK%s \\033[31mcoloured\\033[0m\\n' ONE; echo PIDIS$$\n".to_vec());
            read_until(&mut a, &format!("PIDIS{pid}")).await;
            drop(a);
            assert_eq!(reg.len(), 1, "a detach must not end the session");

            let mut b = reg.attach(key("s1"), size(24, 80), sh).unwrap();
            assert_eq!(b.pid(), Some(pid), "reattach must be the same shell");
            let snap = String::from_utf8_lossy(&b.take_snapshot()).into_owned();
            assert!(snap.starts_with("\x1bc"), "{snap:?}");
            assert!(snap.contains("MARKONE"), "{snap:?}");
            assert!(snap.contains("\x1b[31m"), "colour lost: {snap:?}");
            b.write(b"echo AFTER$$\n".to_vec());
            read_until(&mut b, &format!("AFTER{pid}")).await;
            assert!(reg.close(&key("s1")));
            assert!(gone(pid).await);
        }

        /// Lines that scrolled off a short screen before the detach come back
        /// in the reattach snapshot as scrollback, oldest first.
        #[tokio::test]
        async fn reattach_replays_scrollback() {
            let reg = Registry::with_idle(Duration::from_secs(60));
            let mut a = reg.attach(key("sb"), size(5, 80), sh).unwrap();
            let pid = a.pid().unwrap();
            let _ = a.take_snapshot();
            a.write(
                b"printf 'MARK%s\\n' START; i=0; while [ $i -lt 30 ]; do echo n$i; i=$((i+1)); done; echo END$$\n"
                    .to_vec(),
            );
            read_until(&mut a, &format!("END{pid}")).await;
            drop(a);

            let mut b = reg.attach(key("sb"), size(5, 80), sh).unwrap();
            let mut dst = parser(5, 80);
            dst.process(&b.take_snapshot());
            assert!(!dst.screen().contents().contains("MARKSTART"));
            let n = dst.screen().scrollback_len();
            let mut rows = Vec::new();
            for off in (1..=n).rev() {
                dst.screen_mut().set_scrollback(off);
                rows.push(dst.screen().rows(0, 80).next().unwrap());
            }
            let at = |want: &str| rows.iter().position(|r| r == want);
            let (mark, first, later) = (at("MARKSTART"), at("n0"), at("n20"));
            assert!(mark.is_some() && mark < first && first < later, "{rows:?}");
            reg.close(&key("sb"));
        }

        #[tokio::test]
        async fn two_sockets_share_one_session() {
            let reg = Registry::with_idle(Duration::from_secs(60));
            let mut a = reg.attach(key("s2"), size(24, 80), sh).unwrap();
            let mut b = reg.attach(key("s2"), size(24, 80), sh).unwrap();
            assert_eq!(a.pid(), b.pid());
            a.write(b"echo TWO$((20+22))\n".to_vec());
            read_until(&mut a, "TWO42").await;
            read_until(&mut b, "TWO42").await;
            reg.close(&key("s2"));
        }

        #[tokio::test]
        async fn explicit_close_ends_the_process() {
            let reg = Registry::with_idle(Duration::from_secs(60));
            let mut a = reg.attach(key("s3"), size(24, 80), sh).unwrap();
            let pid = a.pid().unwrap();
            assert!(alive(pid));
            assert!(reg.close(&key("s3")));
            assert!(matches!(a.recv().await, Event::Exit | Event::Out(_)));
            assert!(gone(pid).await, "shell {pid} survived close");
            assert!(reg.is_empty());
            assert!(!reg.close(&key("s3")), "second close has nothing to close");
        }

        #[tokio::test]
        async fn shell_exit_removes_the_session_and_ends_sockets() {
            let reg = Registry::with_idle(Duration::from_secs(60));
            let mut a = reg.attach(key("s4"), size(24, 80), sh).unwrap();
            let pid = a.pid().unwrap();
            a.write(b"exit\n".to_vec());
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                match tokio::time::timeout(
                    deadline.saturating_duration_since(Instant::now()),
                    a.recv(),
                )
                .await
                {
                    Ok(Event::Exit) => break,
                    Ok(Event::Out(_)) => {}
                    Err(_) => panic!("no Exit after the shell quit"),
                }
            }
            assert!(gone(pid).await);
            assert!(reg.is_empty());
            // The same id now starts a fresh shell.
            let b = reg.attach(key("s4"), size(24, 80), sh).unwrap();
            assert_ne!(b.pid(), Some(pid));
            reg.close(&key("s4"));
        }

        #[tokio::test]
        async fn idle_timeout_ends_a_detached_session_only() {
            let reg = Registry::with_idle(Duration::from_millis(400));
            let a = reg.attach(key("idle"), size(24, 80), sh).unwrap();
            let kept = reg.attach(key("kept"), size(24, 80), sh).unwrap();
            let idle_pid = a.pid().unwrap();
            let kept_pid = kept.pid().unwrap();
            drop(a);
            // Detach `kept` too, then reattach before its timer fires.
            drop(kept);
            tokio::time::sleep(Duration::from_millis(150)).await;
            let kept = reg.attach(key("kept"), size(24, 80), sh).unwrap();
            assert_eq!(kept.pid(), Some(kept_pid));
            assert!(gone(idle_pid).await, "detached shell outlived its timeout");
            assert_eq!(reg.len(), 1);
            // The stale timer for `kept` has fired by now and must not have
            // killed it.
            tokio::time::sleep(Duration::from_millis(600)).await;
            assert!(alive(kept_pid), "a reattached session was reaped");
            assert_eq!(reg.len(), 1);
            reg.close(&key("kept"));
        }

        #[tokio::test]
        async fn a_stale_idle_timer_does_not_cut_short_a_later_detach() {
            // detach (timer 1 due at 3s), reattach, detach again (timer 2
            // due ~4.7s): timer 1 fires while detached and must do nothing.
            // The check at ~3.7s has a second of slack on both sides.
            let reg = Registry::with_idle(Duration::from_secs(3));
            let a = reg.attach(key("epoch"), size(24, 80), sh).unwrap();
            let pid = a.pid().unwrap();
            drop(a);
            tokio::time::sleep(Duration::from_millis(1500)).await;
            let a = reg.attach(key("epoch"), size(24, 80), sh).unwrap();
            tokio::time::sleep(Duration::from_millis(200)).await;
            drop(a);
            tokio::time::sleep(Duration::from_millis(2000)).await;
            assert!(alive(pid), "timer 1 reaped a session timer 2 still owned");
            assert_eq!(reg.len(), 1);
            assert!(gone(pid).await, "timer 2 never reaped it");
            assert!(reg.is_empty());
        }

        #[tokio::test]
        async fn a_closed_session_is_dropped_despite_a_pending_idle_timer() {
            let reg = Registry::with_idle(Duration::from_secs(3600));
            let a = reg.attach(key("drop"), size(24, 80), sh).unwrap();
            let weak = Arc::downgrade(&a.session);
            drop(a); // arms the hour-long timer
            assert!(reg.close(&key("drop")));
            let deadline = Instant::now() + Duration::from_secs(10);
            while weak.upgrade().is_some() {
                assert!(Instant::now() < deadline, "session still referenced");
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        }

        #[tokio::test]
        async fn a_lagged_receiver_of_an_ended_session_gets_exit_not_a_snapshot() {
            let reg = Registry::with_idle_and_cap(Duration::from_secs(60), 1);
            let mut a = reg.attach(key("lag"), size(24, 80), sh).unwrap();
            a.write(b"echo A; echo B; exit\n".to_vec());
            let deadline = Instant::now() + Duration::from_secs(10);
            while !reg.is_empty() {
                assert!(Instant::now() < deadline, "shell did not exit");
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            // Never received: the one-slot channel overflowed, so this recv
            // lags — and the session is over.
            assert!(matches!(a.recv().await, Event::Exit));
        }
    }
}
