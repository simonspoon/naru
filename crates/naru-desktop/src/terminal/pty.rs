//! The Terminal's shell: `$SHELL` (else `/bin/sh`) in a pty of portable-pty,
//! its output advanced into an alacritty `Term` on a reader thread. No GPUI
//! here: the screen above wakes on a channel and reads the grid under the
//! term's lock. See `docs/desktop.md`, "Terminal (phase 9)".
//!
//! Threads: one reader thread owns the read side of the pty, locks the term,
//! advances the VT parser and raises the dirty flag (one wake per frame, not
//! per byte: a wake is sent only when the flag was down, and the screen lowers
//! it when it draws). Writes (keys, the emulator's own replies such as the
//! device-attributes answer) go through one shared writer. Dropping the
//! session kills the child and reaps it; the reader ends on the pty's EOF.

use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::{Config, Term};
use alacritty_terminal::vte::ansi::Processor;
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The shell's first size, before the screen has measured itself (the web's
/// `terminal_attach` default).
pub const START_COLS: u16 = 120;
pub const START_ROWS: u16 = 40;

/// Lines of scrollback kept above the screen (the web's xterm `scrollback`).
pub const SCROLLBACK: usize = 5000;

/// A grid size, as the emulator wants it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Size {
    pub cols: u16,
    pub rows: u16,
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.rows as usize
    }
    fn screen_lines(&self) -> usize {
        self.rows as usize
    }
    fn columns(&self) -> usize {
        self.cols as usize
    }
}

/// Bytes for the pty. A dedicated thread owns the writer and drains this, so
/// a blocked write (a large paste into a program that is not reading) never
/// stalls the UI thread or the reader thread holding the term's lock.
type Writer = Sender<Vec<u8>>;

type SharedChild = Arc<Mutex<Box<dyn Child + Send + Sync>>>;

/// What the reader thread and the term's listener share with the session.
struct Shared {
    /// Up between a wake and the next draw.
    dirty: AtomicBool,
    /// The pty reached EOF (the shell exited) or the session was killed.
    closed: AtomicBool,
    wake: UnboundedSender<()>,
}

impl Shared {
    fn wake(&self) {
        if !self.dirty.swap(true, Ordering::AcqRel) {
            let _ = self.wake.unbounded_send(());
        }
    }
}

/// The emulator's event sink: its replies go back down the pty (a shell or a
/// TUI asking for the device attributes or the cursor position waits for
/// them), and a child exit closes the session.
#[derive(Clone)]
pub struct Listener {
    writer: Writer,
    shared: Arc<Shared>,
}

impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        match event {
            Event::PtyWrite(text) => {
                let _ = self.writer.send(text.into_bytes());
            }
            Event::ChildExit(_) | Event::Exit => {
                self.shared.closed.store(true, Ordering::Release);
                self.shared.wake();
            }
            _ => {}
        }
    }
}

/// What a session runs: the person's shell, or `claude attach <id>` for a
/// background agent (serve's `bridge_attach`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Launch {
    Shell,
    Attach(String),
}

/// The ids serve's `require_agent_job_id` accepts for `claude attach`:
/// non-empty, at most 64, no leading `-`, only `[A-Za-z0-9_-]`.
pub fn valid_agent_id(id: &str) -> bool {
    !(id.is_empty()
        || id.len() > 64
        || id.starts_with('-')
        || !id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'))
}

impl Launch {
    fn command(&self) -> Result<CommandBuilder, String> {
        Ok(match self {
            Launch::Shell => {
                CommandBuilder::new(std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into()))
            }
            Launch::Attach(id) => {
                if !valid_agent_id(id) {
                    return Err(format!("invalid agent id {id:?}"));
                }
                let mut cmd = CommandBuilder::new(naru::core::agents::claude_bin());
                cmd.args(["attach", id.as_str()]);
                cmd
            }
        })
    }
}

/// One shell and the terminal it draws into.
pub struct Session {
    pub term: Arc<FairMutex<Term<Listener>>>,
    writer: Writer,
    master: Mutex<Box<dyn MasterPty + Send>>,
    child: SharedChild,
    shared: Arc<Shared>,
    pid: Option<u32>,
    size: Mutex<Size>,
}

impl Session {
    /// Spawns `launch` in `cwd`, `TERM=xterm-256color` (as serve's
    /// `terminal_attach` and `bridge_attach` do). The receiver gets one `()`
    /// whenever the screen has changed since it last drew.
    pub fn spawn(cwd: &Path, launch: &Launch) -> Result<(Session, UnboundedReceiver<()>), String> {
        let mut cmd = launch.command()?;
        let size = Size {
            cols: START_COLS,
            rows: START_ROWS,
        };
        let pair = native_pty_system()
            .openpty(PtySize {
                rows: size.rows,
                cols: size.cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| format!("openpty: {e}"))?;
        cmd.env("TERM", "xterm-256color");
        cmd.cwd(cwd);
        let child = pair.slave.spawn_command(cmd).map_err(|e| match launch {
            Launch::Shell => format!("spawn the shell: {e}"),
            Launch::Attach(_) => format!("spawn claude attach: {e}"),
        })?;
        drop(pair.slave);
        let pid = child.process_id();
        let master = pair.master;
        let reader = master
            .try_clone_reader()
            .map_err(|e| format!("pty reader: {e}"));
        let writer = master.take_writer().map_err(|e| format!("pty writer: {e}"));
        let (reader, writer) = match (reader, writer) {
            (Ok(r), Ok(w)) => (r, w),
            (Err(e), _) | (_, Err(e)) => {
                let mut child = child;
                let _ = child.kill();
                let _ = child.wait();
                return Err(e);
            }
        };
        let child: SharedChild = Arc::new(Mutex::new(child));
        let kill = |child: &SharedChild| {
            if let Ok(mut c) = child.lock() {
                let _ = c.kill();
                let _ = c.wait();
            }
        };
        let (tx, queue) = channel::<Vec<u8>>();
        let (wake, rx) = unbounded();
        let shared = Arc::new(Shared {
            dirty: AtomicBool::new(false),
            closed: AtomicBool::new(false),
            wake,
        });
        let listener = Listener {
            writer: tx.clone(),
            shared: shared.clone(),
        };
        let term = Arc::new(FairMutex::new(Term::new(
            Config {
                scrolling_history: SCROLLBACK,
                ..Config::default()
            },
            &size,
            listener,
        )));
        if let Err(e) = std::thread::Builder::new()
            .name("naru-terminal-writer".into())
            .spawn(move || write_loop(writer, queue))
        {
            kill(&child);
            return Err(format!("writer thread: {e}"));
        }
        let (t, s, c) = (term.clone(), shared.clone(), child.clone());
        if let Err(e) = std::thread::Builder::new()
            .name("naru-terminal-reader".into())
            .spawn(move || read_loop(reader, t, s, c))
        {
            kill(&child);
            return Err(format!("reader thread: {e}"));
        }
        let session = Session {
            term,
            writer: tx,
            master: Mutex::new(master),
            child,
            shared,
            pid,
            size: Mutex::new(size),
        };
        Ok((session, rx))
    }

    /// The shell's process id.
    pub fn pid(&self) -> Option<u32> {
        self.pid
    }

    /// Sends keystrokes (or pasted or composed text) to the shell.
    pub fn write(&self, bytes: &[u8]) {
        let _ = self.writer.send(bytes.to_vec());
    }

    /// Whether the shell has exited.
    pub fn is_closed(&self) -> bool {
        self.shared.closed.load(Ordering::Acquire)
    }

    /// Lowers the dirty flag; call before reading the grid so a change that
    /// lands during the read raises it again.
    pub fn clear_dirty(&self) {
        self.shared.dirty.store(false, Ordering::Release);
    }

    /// The size the shell and the term hold now.
    pub fn size(&self) -> Size {
        *self.size.lock().unwrap()
    }

    /// Resizes the pty (SIGWINCH to the shell) and the term together.
    pub fn resize(&self, size: Size) {
        let mut held = self.size.lock().unwrap();
        if *held == size {
            return;
        }
        *held = size;
        let _ = self.master.lock().unwrap().resize(PtySize {
            rows: size.rows,
            cols: size.cols,
            pixel_width: 0,
            pixel_height: 0,
        });
        self.term.lock().resize(size);
    }

    /// Kills the shell and reaps it. Safe to call again.
    pub fn kill(&self) {
        if let Ok(mut child) = self.child.lock() {
            let _ = child.kill();
            let _ = child.wait();
        }
        self.shared.closed.store(true, Ordering::Release);
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.kill();
    }
}

/// Owns the pty's write side: writes what the queue hands it, in order, and
/// ends when every sender is gone or the pty refuses a write (the shell is
/// gone).
fn write_loop(mut writer: Box<dyn Write + Send>, queue: std::sync::mpsc::Receiver<Vec<u8>>) {
    while let Ok(bytes) = queue.recv() {
        if writer
            .write_all(&bytes)
            .and_then(|_| writer.flush())
            .is_err()
        {
            break;
        }
    }
}

fn read_loop(
    mut reader: Box<dyn Read + Send>,
    term: Arc<FairMutex<Term<Listener>>>,
    shared: Arc<Shared>,
    child: SharedChild,
) {
    let mut parser: Processor = Processor::default();
    let mut buf = [0u8; 8192];
    loop {
        match reader.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                parser.advance(&mut *term.lock(), &buf[..n]);
                shared.wake();
            }
        }
    }
    shared.closed.store(true, Ordering::Release);
    shared.wake();
    // Reap the exited shell now rather than leave a zombie until a reconnect
    // or the drop. Polled, never a blocking wait under the lock (a kill from
    // the UI thread takes it).
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        match child.lock() {
            Ok(mut c) => {
                if !matches!(c.try_wait(), Ok(None)) {
                    break;
                }
            }
            Err(_) => break,
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}
