//! The plugin host (`docs/plugins.md` sections 1, 3 and 7): one accept loop on
//! the local socket and one supervisor task per plugin that spawns the
//! process, hands it its token, waits for its `hello`, watches it (exit,
//! EOF, protocol errors, pings) and restarts it with backoff.
//!
//! It holds no business logic: the only plugin-to-core method is
//! `core.info`, answered by [`dispatch`].

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::File;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;

use super::codec::{self, CodecError, Decoded, ErrBody, Message};
use super::manifest::{PluginSpec, Verdict};
use super::transport::{Endpoint, Local, Transport};
use super::{CAPABILITIES, PROTOCOL_MAJORS};

/// In-flight requests allowed per plugin in each direction.
pub const MAX_IN_FLIGHT: usize = 64;

/// A log file is rotated to `<id>.log.1` when it would pass this.
const LOG_MAX: u64 = 5 * 1024 * 1024;

/// Every timing of the lifecycle (`docs/plugins.md` section 3). The default
/// is the design's; a test shortens the ones it must.
#[derive(Debug, Clone)]
pub struct Timing {
    /// A valid `hello` must arrive this long after spawn.
    pub hello: Duration,
    /// A `ping` goes out this often.
    pub ping_every: Duration,
    /// This many silent ping periods in a row kill the plugin.
    pub missed_pings: u32,
    /// Restart delays by crash count; the last one repeats.
    pub backoff: Vec<Duration>,
    /// Unbroken `running` for this long resets the backoff.
    pub stable_after: Duration,
    /// This many crashes within `give_up_window` end in `failed`.
    pub give_up_crashes: usize,
    pub give_up_window: Duration,
    /// Clean shutdown: after the `shutdown` frame, then after SIGTERM.
    pub shutdown_wait: Duration,
    pub term_wait: Duration,
    /// One frame write may take this long before the connection is dropped.
    pub write: Duration,
}

impl Default for Timing {
    fn default() -> Timing {
        let ms = Duration::from_millis;
        Timing {
            hello: Duration::from_secs(5),
            ping_every: Duration::from_secs(10),
            missed_pings: 2,
            backoff: vec![ms(500), ms(1000), ms(2000), ms(4000), ms(8000), ms(30_000)],
            stable_after: Duration::from_secs(60),
            give_up_crashes: 5,
            give_up_window: Duration::from_secs(300),
            shutdown_wait: Duration::from_secs(2),
            term_wait: Duration::from_secs(1),
            write: Duration::from_secs(5),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Invalid,
    Incompatible,
    /// The host is off on this serve (lock held elsewhere, sandbox guard,
    /// socket could not be bound).
    Unavailable,
    Starting,
    Running,
    Backoff,
    Failed,
    /// What the CLI reports when no serve is running.
    NotRunning,
}

/// One plugin as `GET /api/plugins` and `naru plugin list` report it.
#[derive(Debug, Clone, Serialize)]
pub struct PluginStatus {
    pub id: String,
    pub version: String,
    pub status: Status,
    pub pid: Option<u32>,
    pub retry_in_ms: Option<u64>,
    pub last_error: Option<String>,
}

impl PluginStatus {
    /// A manifest with no live state, as the CLI reports it without a serve.
    pub fn not_running(spec: &PluginSpec) -> PluginStatus {
        let (status, last_error) = verdict_status(&spec.verdict, Status::NotRunning);
        PluginStatus {
            id: spec.id.clone(),
            version: spec.version.clone(),
            status,
            pid: None,
            retry_in_ms: None,
            last_error,
        }
    }
}

fn verdict_status(v: &Verdict, ready: Status) -> (Status, Option<String>) {
    match v {
        Verdict::Ready => (ready, None),
        Verdict::Invalid(why) => (Status::Invalid, Some(why.clone())),
        Verdict::Incompatible(why) => (Status::Incompatible, Some(why.clone())),
    }
}

struct Live {
    status: Status,
    pid: Option<u32>,
    retry_at: Option<Instant>,
    last_error: Option<String>,
}

enum Ctl {
    Restart,
    Shutdown(String),
}

enum SessionCmd {
    Call {
        method: String,
        params: Value,
        timeout: Duration,
        reply: oneshot::Sender<Result<Value, ErrBody>>,
    },
    Shutdown {
        reason: String,
    },
}

struct Entry {
    spec: PluginSpec,
    live: Mutex<Live>,
    ctl: Option<mpsc::UnboundedSender<Ctl>>,
    session: Mutex<Option<mpsc::Sender<SessionCmd>>>,
    task: Mutex<Option<JoinHandle<()>>>,
}

impl Entry {
    fn set(
        &self,
        status: Status,
        pid: Option<u32>,
        retry_at: Option<Instant>,
        err: Option<String>,
    ) {
        let mut l = self.live.lock().unwrap();
        l.status = status;
        l.pid = pid;
        l.retry_at = retry_at;
        if err.is_some() || status == Status::Running {
            l.last_error = err;
        }
    }
}

/// What a supervisor needs from the host, shared by every task.
struct Shared {
    home: PathBuf,
    core_version: String,
    timing: Timing,
    endpoint: Endpoint,
    granted: Vec<String>,
    tokens: Tokens<Conn>,
}

type Conn = <Local as Transport>::Stream;

struct Slot<C> {
    plugin: String,
    /// Taken by the first `hello` that names the token.
    tx: Option<oneshot::Sender<Result<C, String>>>,
}

type Tokens<C> = Mutex<HashMap<String, Slot<C>>>;

/// What [`Host::restart`] did.
#[derive(Debug, PartialEq)]
pub enum Restart {
    NotFound,
    /// Invalid, incompatible or the host is off: there is no supervisor.
    NotRunnable(String),
    Restarting,
}

pub struct Host {
    inner: Arc<Inner>,
}

impl Clone for Host {
    fn clone(&self) -> Host {
        Host {
            inner: self.inner.clone(),
        }
    }
}

struct Inner {
    entries: Vec<Arc<Entry>>,
    accept: Mutex<Option<JoinHandle<()>>>,
    endpoint: Option<Endpoint>,
    /// The exclusive lock of `plugins.lock`; released at the end of
    /// `shutdown` so a re-exec'd serve can take it.
    lock: Mutex<Option<File>>,
}

impl Host {
    /// A host with nothing to run: no lock, no socket, no tasks.
    pub fn disabled() -> Host {
        Host::without_machinery(&[], None)
    }

    fn without_machinery(specs: &[PluginSpec], off: Option<&str>) -> Host {
        let entries = specs
            .iter()
            .map(|s| {
                let (status, err) = match off {
                    Some(why) => (Status::Unavailable, Some(why.to_string())),
                    None => verdict_status(&s.verdict, Status::NotRunning),
                };
                Arc::new(Entry {
                    spec: s.clone(),
                    live: Mutex::new(Live {
                        status,
                        pid: None,
                        retry_at: None,
                        last_error: err,
                    }),
                    ctl: None,
                    session: Mutex::new(None),
                    task: Mutex::new(None),
                })
            })
            .collect();
        Host {
            inner: Arc::new(Inner {
                entries,
                accept: Mutex::new(None),
                endpoint: None,
                lock: Mutex::new(None),
            }),
        }
    }

    /// The host of this process's environment: Naru's home, the dev
    /// manifests, never on a throwaway db against the real home.
    pub async fn from_env(http_port: u16, core_version: &str) -> Host {
        let specs = super::manifest::dev_specs();
        if specs.is_empty() {
            return Host::disabled();
        }
        // Matters once discovery (3023) can find real installed plugins; with
        // only dev manifests the home check in `dev_specs` already holds.
        if crate::core::runner::sandboxed_here(&crate::core::runner::runs_dir()) {
            let why = "plugin host off: a throwaway NARU_DB with the real NARU_HOME \
                       (set NARU_HOME too)";
            eprintln!("naru: {why}");
            return Host::without_machinery(&specs, Some(why));
        }
        Host::start(&super::naru_home(), http_port, core_version, specs).await
    }

    pub async fn start(
        home: &Path,
        http_port: u16,
        core_version: &str,
        plugins: Vec<PluginSpec>,
    ) -> Host {
        Host::start_with(home, http_port, core_version, plugins, Timing::default()).await
    }

    /// Takes the one-host-per-home lock, reaps the previous run's orphans,
    /// binds the socket and starts a supervisor for every valid plugin. When
    /// the host cannot come up every plugin reports `unavailable`.
    pub async fn start_with(
        home: &Path,
        http_port: u16,
        core_version: &str,
        plugins: Vec<PluginSpec>,
        timing: Timing,
    ) -> Host {
        if !plugins.iter().any(|p| p.verdict == Verdict::Ready) {
            return Host::without_machinery(&plugins, None);
        }
        let (lock, listener, endpoint) = match bring_up(home, http_port, &plugins) {
            Ok(x) => x,
            Err(why) => {
                let why = format!("plugin host off: {why}");
                eprintln!("naru: {why}");
                return Host::without_machinery(&plugins, Some(&why));
            }
        };
        let shared = Arc::new(Shared {
            home: home.to_path_buf(),
            core_version: core_version.to_string(),
            timing,
            endpoint: endpoint.clone(),
            granted: CAPABILITIES.iter().map(|c| c.to_string()).collect(),
            tokens: Mutex::new(HashMap::new()),
        });
        let mut entries = Vec::new();
        for spec in plugins {
            let ready = spec.verdict == Verdict::Ready;
            let (ctl_tx, ctl_rx) = mpsc::unbounded_channel();
            let (status, err) = verdict_status(&spec.verdict, Status::Starting);
            let entry = Arc::new(Entry {
                spec,
                live: Mutex::new(Live {
                    status,
                    pid: None,
                    retry_at: None,
                    last_error: err,
                }),
                ctl: ready.then_some(ctl_tx),
                session: Mutex::new(None),
                task: Mutex::new(None),
            });
            if ready {
                let task = tokio::spawn(supervise(shared.clone(), entry.clone(), ctl_rx));
                *entry.task.lock().unwrap() = Some(task);
            }
            entries.push(entry);
        }
        let accept = tokio::spawn(accept_loop(listener, shared));
        Host {
            inner: Arc::new(Inner {
                entries,
                accept: Mutex::new(Some(accept)),
                endpoint: Some(endpoint),
                lock: Mutex::new(Some(lock)),
            }),
        }
    }

    pub fn statuses(&self) -> Vec<PluginStatus> {
        self.inner
            .entries
            .iter()
            .map(|e| {
                let l = e.live.lock().unwrap();
                PluginStatus {
                    id: e.spec.id.clone(),
                    version: e.spec.version.clone(),
                    status: l.status,
                    pid: l.pid,
                    retry_in_ms: l
                        .retry_at
                        .map(|t| t.saturating_duration_since(Instant::now()).as_millis() as u64),
                    last_error: l.last_error.clone(),
                }
            })
            .collect()
    }

    /// Restarts plugin `id` now (backoff and give-up are reset).
    pub fn restart(&self, id: &str) -> Restart {
        let Some(e) = self.inner.entries.iter().find(|e| e.spec.id == id) else {
            return Restart::NotFound;
        };
        match &e.ctl {
            Some(ctl) => {
                let _ = ctl.send(Ctl::Restart);
                Restart::Restarting
            }
            None => {
                let l = e.live.lock().unwrap();
                let status = serde_json::to_value(l.status)
                    .ok()
                    .and_then(|v| v.as_str().map(str::to_string))
                    .unwrap_or_default();
                Restart::NotRunnable(match &l.last_error {
                    Some(why) => format!("plugin {id:?} cannot run ({status}): {why}"),
                    None => format!("plugin {id:?} cannot run ({status})"),
                })
            }
        }
    }

    /// Core to plugin request. Answered `unavailable` when the plugin is not
    /// running, has [`MAX_IN_FLIGHT`] calls open, or does not answer within
    /// `timeout` (a `cancel` is sent then).
    pub async fn call(
        &self,
        id: &str,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, ErrBody> {
        let Some(e) = self.inner.entries.iter().find(|e| e.spec.id == id) else {
            return Err(ErrBody::new("not_found", format!("no plugin {id:?}")));
        };
        let down = || ErrBody::new("unavailable", format!("plugin {id} is not running"));
        let tx = e.session.lock().unwrap().clone().ok_or_else(down)?;
        let (reply, rx) = oneshot::channel();
        tx.send(SessionCmd::Call {
            method: method.to_string(),
            params,
            timeout,
            reply,
        })
        .await
        .map_err(|_| down())?;
        rx.await.map_err(|_| down())?
    }

    /// The clean sequence for every plugin (`shutdown` frame, wait, TERM,
    /// wait, KILL), then the socket goes. Safe to call twice.
    pub async fn shutdown(&self) {
        for e in &self.inner.entries {
            if let Some(ctl) = &e.ctl {
                let _ = ctl.send(Ctl::Shutdown("serve_exit".into()));
            }
        }
        for e in &self.inner.entries {
            let task = e.task.lock().unwrap().take();
            if let Some(t) = task {
                let _ = t.await;
            }
        }
        if let Some(a) = self.inner.accept.lock().unwrap().take() {
            a.abort();
        }
        if let Some(ep) = &self.inner.endpoint {
            let _ = std::fs::remove_file(&ep.0);
        }
        self.inner.lock.lock().unwrap().take();
    }
}

/// Lock, reap, bind: everything that must happen in that order before the
/// first plugin starts.
fn bring_up(
    home: &Path,
    http_port: u16,
    plugins: &[PluginSpec],
) -> Result<(File, Local, Endpoint), String> {
    let run = home.join("run");
    std::fs::create_dir_all(run.join("plugins")).map_err(|e| format!("{}: {e}", run.display()))?;
    std::fs::create_dir_all(home.join("logs").join("plugins"))
        .map_err(|e| format!("{}: {e}", home.display()))?;
    let lock_path = super::lock_path(home);
    let mut lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&lock_path)
        .map_err(|e| format!("{}: {e}", lock_path.display()))?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(std::fs::TryLockError::WouldBlock) => {
            return Err(format!(
                "another serve holds {} (it runs the plugins)",
                lock_path.display()
            ));
        }
        Err(std::fs::TryLockError::Error(e)) => {
            return Err(format!("{}: {e}", lock_path.display()));
        }
    }
    lock.set_len(0).map_err(|e| e.to_string())?;
    write!(
        lock,
        "{}",
        json!({"pid": std::process::id(), "port": http_port})
    )
    .and_then(|()| lock.flush())
    .map_err(|e| format!("{}: {e}", lock_path.display()))?;
    for spec in plugins {
        reap_stale(home, spec);
    }
    let endpoint = super::transport::endpoint_for(home);
    let listener = Local::bind(&endpoint)
        .map_err(|e| format!("cannot listen on {}: {e}", endpoint.display()))?;
    Ok((lock, listener, endpoint))
}

fn pid_file(home: &Path, id: &str) -> PathBuf {
    home.join("run").join("plugins").join(format!("{id}.pid"))
}

/// Whether `cmd` (a `ps` command line) is `spec`'s entry: token 0 is the
/// resolved program (for a `PATH` name its basename is enough) and the
/// tokens after it are `entry[1..]` exactly. Whitespace-split, so an entry
/// with a space in an argument never matches and is left alone.
fn argv_matches(spec: &PluginSpec, cmd: &str) -> bool {
    let toks: Vec<&str> = cmd.split_whitespace().collect();
    let program = spec.program();
    let Some(first) = toks.first() else {
        return false;
    };
    let first_ok = if spec.entry[0].contains(['/', '\\']) {
        Path::new(first) == program
    } else {
        Path::new(first).file_name() == program.file_name()
    };
    first_ok
        && toks[1..]
            .iter()
            .copied()
            .eq(spec.entry[1..].iter().map(String::as_str))
}

/// Kills the process group of a pid the previous run recorded, but only when
/// that pid's command line still matches the manifest entry (a recycled pid
/// is left alone). The pid file goes either way.
fn reap_stale(home: &Path, spec: &PluginSpec) {
    let path = pid_file(home, &spec.id);
    let Ok(text) = std::fs::read_to_string(&path) else {
        return;
    };
    let _ = std::fs::remove_file(&path);
    let Ok(pid) = text.trim().parse::<i64>() else {
        return;
    };
    let matches = crate::core::runner::pid_command(pid).is_some_and(|c| argv_matches(spec, &c));
    if matches {
        crate::core::proc::signal_group(pid, "KILL");
    }
}

// ---- logs ------------------------------------------------------------------

/// `<home>/logs/plugins/<id>.log`: the plugin's stdout and stderr plus the
/// host's own `[host]` lines, rotated to `<id>.log.1` at 5 MB.
struct LogFile {
    path: PathBuf,
    max: u64,
    state: Mutex<(Option<File>, u64)>,
}

impl LogFile {
    fn new(path: PathBuf, max: u64) -> LogFile {
        LogFile {
            path,
            max,
            state: Mutex::new((None, 0)),
        }
    }

    fn open(path: &Path) -> Option<(File, u64)> {
        let f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .ok()?;
        let size = f.metadata().map(|m| m.len()).unwrap_or(0);
        Some((f, size))
    }

    fn write(&self, bytes: &[u8]) {
        let mut st = self.state.lock().unwrap();
        if st.0.is_none() {
            if let Some(dir) = self.path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            match Self::open(&self.path) {
                Some((f, n)) => *st = (Some(f), n),
                None => return,
            }
        }
        if st.1 > 0 && st.1 + bytes.len() as u64 > self.max {
            st.0 = None;
            let mut rotated = self.path.clone().into_os_string();
            rotated.push(".1");
            let _ = std::fs::rename(&self.path, rotated);
            match Self::open(&self.path) {
                Some((f, n)) => *st = (Some(f), n),
                None => return,
            }
        }
        if let Some(f) = st.0.as_mut()
            && f.write_all(bytes).is_ok()
        {
            st.1 += bytes.len() as u64;
        }
    }

    fn host(&self, msg: &str) {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        self.write(format!("[host] {secs} {msg}\n").as_bytes());
    }
}

fn pump<R: AsyncRead + Unpin + Send + 'static>(mut r: R, log: Arc<LogFile>) -> JoinHandle<()> {
    tokio::spawn(async move {
        let mut buf = [0u8; 8192];
        loop {
            match r.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => log.write(&buf[..n]),
            }
        }
    })
}

// ---- accept and handshake ------------------------------------------------------

async fn accept_loop(mut listener: Local, sh: Arc<Shared>) {
    loop {
        match listener.accept().await {
            Ok(mut stream) => {
                let sh = sh.clone();
                tokio::spawn(async move {
                    let accepted = handshake(
                        &mut stream,
                        &sh.tokens,
                        &sh.core_version,
                        &sh.granted,
                        sh.timing.hello,
                    )
                    .await;
                    if let Some(tx) = accepted {
                        let _ = tx.send(Ok(stream));
                    }
                });
            }
            Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
        }
    }
}

/// Reads the first frame and decides. `Some(tx)` means the plugin was
/// welcomed and the connection is the supervisor's to take; `None` means it
/// was closed (no live token, a second `hello` for a token, a first frame
/// that is not a `hello`, or a refusal, which is also reported to the
/// supervisor so it counts as a crash at once).
async fn handshake<S, C>(
    stream: &mut S,
    tokens: &Tokens<C>,
    core_version: &str,
    granted: &[String],
    hello_timeout: Duration,
) -> Option<oneshot::Sender<Result<C, String>>>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let first = tokio::time::timeout(hello_timeout, codec::read_message(stream)).await;
    let Ok(Ok(Decoded::Msg(Message::Hello {
        proto,
        plugin,
        token,
        ..
    }))) = first
    else {
        return None;
    };
    let (tx, expected) = {
        let mut map = tokens.lock().unwrap();
        let slot = map.get_mut(&token)?;
        (slot.tx.take()?, slot.plugin.clone())
    };
    let refusal = if !PROTOCOL_MAJORS.contains(&proto) {
        Some(format!(
            "protocol {proto} is not accepted (core speaks {PROTOCOL_MAJORS:?})"
        ))
    } else if plugin != expected {
        Some(format!(
            "this token belongs to plugin {expected:?}, not {plugin:?}"
        ))
    } else {
        None
    };
    if let Some(why) = refusal {
        let _ = codec::write_message(
            stream,
            &Message::res_err(0, ErrBody::new("usage", why.clone())),
        )
        .await;
        let _ = tx.send(Err(format!("hello refused: {why}")));
        return None;
    }
    let welcome = Message::Welcome {
        proto: PROTOCOL_MAJORS[0],
        core: core_version.to_string(),
        granted: granted.to_vec(),
        max_frame: codec::MAX_FRAME as u32,
    };
    match codec::write_message(stream, &welcome).await {
        Ok(()) => Some(tx),
        Err(e) => {
            let _ = tx.send(Err(format!("welcome not delivered: {e}")));
            None
        }
    }
}

// ---- supervision -----------------------------------------------------------------

enum Ended {
    Crash(String),
    Stop { reason: String, restart: bool },
}

fn fmt_exit(r: std::io::Result<std::process::ExitStatus>) -> String {
    match r {
        Ok(s) => format!("exited with {s}"),
        Err(e) => format!("wait failed: {e}"),
    }
}

fn new_token() -> Result<String, String> {
    let mut b = [0u8; 32];
    getrandom::fill(&mut b).map_err(|e| format!("no random bytes for the token: {e}"))?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

fn spawn_child(
    sh: &Shared,
    spec: &PluginSpec,
    token: &str,
) -> Result<tokio::process::Child, String> {
    let mut cmd = std::process::Command::new(spec.program());
    cmd.args(&spec.entry[1..])
        .current_dir(&spec.dir)
        .env("NARU_PLUGIN_SOCKET", sh.endpoint.display())
        .env("NARU_PLUGIN_TOKEN", token)
        .env("NARU_PLUGIN_ID", &spec.id)
        .env("NARU_HOME", &sh.home)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    crate::core::proc::isolate(&mut cmd);
    let mut cmd = tokio::process::Command::from(cmd);
    cmd.kill_on_drop(true);
    cmd.spawn().map_err(|e| e.to_string())
}

struct TokenGuard<'a>(&'a Shared, String);

impl Drop for TokenGuard<'_> {
    fn drop(&mut self) {
        self.0.tokens.lock().unwrap().remove(&self.1);
    }
}

async fn supervise(sh: Arc<Shared>, entry: Arc<Entry>, mut ctl: mpsc::UnboundedReceiver<Ctl>) {
    let id = entry.spec.id.clone();
    let log = Arc::new(LogFile::new(
        sh.home
            .join("logs")
            .join("plugins")
            .join(format!("{id}.log")),
        LOG_MAX,
    ));
    let t = &sh.timing;
    let mut crashes: VecDeque<Instant> = VecDeque::new();
    let mut attempt = 0usize;
    loop {
        entry.set(Status::Starting, None, None, None);
        let (ended, ran) = run_once(&sh, &entry, &log, &mut ctl).await;
        let reason = match ended {
            Ended::Stop { reason, restart } => {
                log.host(&format!("stopped ({reason})"));
                if restart {
                    crashes.clear();
                    attempt = 0;
                    continue;
                }
                entry.set(Status::NotRunning, None, None, None);
                return;
            }
            Ended::Crash(r) => r,
        };
        log.host(&format!("crashed: {reason}"));
        if ran >= t.stable_after {
            attempt = 0;
        }
        let now = Instant::now();
        crashes.push_back(now);
        while crashes
            .front()
            .is_some_and(|c| now.duration_since(*c) > t.give_up_window)
        {
            crashes.pop_front();
        }
        if crashes.len() >= t.give_up_crashes {
            log.host(&format!(
                "giving up after {} crashes in {:?}",
                crashes.len(),
                t.give_up_window
            ));
            entry.set(Status::Failed, None, None, Some(reason));
            match ctl.recv().await {
                Some(Ctl::Restart) => {
                    crashes.clear();
                    attempt = 0;
                    continue;
                }
                Some(Ctl::Shutdown(_)) | None => {
                    entry.set(Status::NotRunning, None, None, None);
                    return;
                }
            }
        }
        let delay = t.backoff[attempt.min(t.backoff.len() - 1)];
        attempt += 1;
        log.host(&format!("restarting in {delay:?}"));
        entry.set(
            Status::Backoff,
            None,
            Some(Instant::now() + delay),
            Some(reason),
        );
        tokio::select! {
            () = tokio::time::sleep(delay) => {}
            c = ctl.recv() => match c {
                Some(Ctl::Restart) => {
                    crashes.clear();
                    attempt = 0;
                }
                Some(Ctl::Shutdown(_)) | None => {
                    entry.set(Status::NotRunning, None, None, None);
                    return;
                }
            },
        }
    }
}

/// One spawn: from the process starting to it being gone. Returns why it
/// ended and how long it was `running`. Whatever the reason, the process
/// group is killed and reaped before this returns.
async fn run_once(
    sh: &Arc<Shared>,
    entry: &Arc<Entry>,
    log: &Arc<LogFile>,
    ctl: &mut mpsc::UnboundedReceiver<Ctl>,
) -> (Ended, Duration) {
    let spec = &entry.spec;
    let t = &sh.timing;
    let token = match new_token() {
        Ok(t) => t,
        Err(e) => return (Ended::Crash(e), Duration::ZERO),
    };
    let (tx, mut hello_rx) = oneshot::channel();
    sh.tokens.lock().unwrap().insert(
        token.clone(),
        Slot {
            plugin: spec.id.clone(),
            tx: Some(tx),
        },
    );
    let _token_guard = TokenGuard(sh, token.clone());
    let mut child = match spawn_child(sh, spec, &token) {
        Ok(c) => c,
        Err(e) => {
            return (Ended::Crash(format!("spawn failed: {e}")), Duration::ZERO);
        }
    };
    let pid = child.id();
    let pid_path = pid_file(&sh.home, &spec.id);
    if let Some(p) = pid {
        let _ = std::fs::write(&pid_path, p.to_string());
    }
    entry.set(Status::Starting, pid, None, None);
    log.host(&format!("spawned pid {}", pid.unwrap_or(0)));
    let pumps: Vec<JoinHandle<()>> = [
        child.stdout.take().map(|o| pump(o, log.clone())),
        child.stderr.take().map(|e| pump(e, log.clone())),
    ]
    .into_iter()
    .flatten()
    .collect();

    let mut cmd_tx: Option<mpsc::Sender<SessionCmd>> = None;
    // Outlives the select below so a clean stop can still write its `shutdown` frame.
    let mut session_task: Option<JoinHandle<String>> = None;
    let mut running_since: Option<Instant> = None;
    let ended = 'ended: {
        // Starting: wait for a valid hello.
        let hello_timer = tokio::time::sleep(t.hello);
        tokio::pin!(hello_timer);
        let conn = tokio::select! {
            st = child.wait() => {
                break 'ended Ended::Crash(format!("{} before hello", fmt_exit(st)));
            }
            r = &mut hello_rx => match r {
                Ok(Ok(c)) => c,
                Ok(Err(why)) => break 'ended Ended::Crash(why),
                Err(_) => break 'ended Ended::Crash("hello was dropped".into()),
            },
            () = &mut hello_timer => {
                break 'ended Ended::Crash(format!("no hello within {:?}", t.hello));
            }
            c = ctl.recv() => break 'ended stop_of(c),
        };
        // Running.
        let (tx, rx) = mpsc::channel(MAX_IN_FLIGHT * 2);
        *entry.session.lock().unwrap() = Some(tx.clone());
        cmd_tx = Some(tx);
        running_since = Some(Instant::now());
        entry.set(Status::Running, pid, None, None);
        log.host("running");
        let cx = Arc::new(SessionCx {
            plugin: spec.id.clone(),
            core_version: sh.core_version.clone(),
            granted: sh.granted.clone(),
            timing: t.clone(),
            log: log.clone(),
        });
        let session = session_task.insert(tokio::spawn(session(conn, rx, cx)));
        let ended = tokio::select! {
            st = child.wait() => Ended::Crash(fmt_exit(st)),
            end = &mut *session => {
                let reason = match end {
                    Ok(reason) => reason,
                    Err(e) => format!("session task failed: {e}"),
                };
                // A plugin that died closes its socket a moment before `wait`
                // reports it; give the exit status a short chance to name the
                // cause so the reason does not depend on which side wins.
                match tokio::time::timeout(Duration::from_millis(500), child.wait()).await {
                    Ok(st) => Ended::Crash(format!("{} ({reason})", fmt_exit(st))),
                    Err(_) => Ended::Crash(reason),
                }
            }
            c = ctl.recv() => stop_of(c),
        };
        ended
    };
    *entry.session.lock().unwrap() = None;
    let ran = running_since.map_or(Duration::ZERO, |s| s.elapsed());

    if let Ended::Stop { reason, .. } = &ended {
        graceful_stop(&mut child, pid, cmd_tx.as_ref(), reason, t).await;
    }
    if let Some(task) = &session_task {
        task.abort();
    }
    // Every path ends the whole group, so nothing is left behind.
    if let Some(p) = pid {
        crate::core::proc::signal_group(i64::from(p), "KILL");
    }
    let _ = child.wait().await;
    let _ = std::fs::remove_file(&pid_path);
    for p in pumps {
        let _ = tokio::time::timeout(Duration::from_millis(300), p).await;
    }
    (ended, ran)
}

fn stop_of(c: Option<Ctl>) -> Ended {
    match c {
        Some(Ctl::Restart) => Ended::Stop {
            reason: "restart".into(),
            restart: true,
        },
        Some(Ctl::Shutdown(reason)) => Ended::Stop {
            reason,
            restart: false,
        },
        None => Ended::Stop {
            reason: "serve_exit".into(),
            restart: false,
        },
    }
}

/// `shutdown` frame, wait, SIGTERM the group, wait; the caller KILLs.
async fn graceful_stop(
    child: &mut tokio::process::Child,
    pid: Option<u32>,
    cmd_tx: Option<&mpsc::Sender<SessionCmd>>,
    reason: &str,
    t: &Timing,
) {
    if let Some(tx) = cmd_tx
        && tx
            .try_send(SessionCmd::Shutdown {
                reason: reason.to_string(),
            })
            .is_ok()
        && tokio::time::timeout(t.shutdown_wait, child.wait())
            .await
            .is_ok()
    {
        return;
    }
    if let Some(p) = pid {
        crate::core::proc::signal_group(i64::from(p), "TERM");
    }
    let _ = tokio::time::timeout(t.term_wait, child.wait()).await;
}

// ---- one connection --------------------------------------------------------------

struct SessionCx {
    plugin: String,
    core_version: String,
    granted: Vec<String>,
    timing: Timing,
    log: Arc<LogFile>,
}

struct Pending {
    reply: oneshot::Sender<Result<Value, ErrBody>>,
    deadline: tokio::time::Instant,
}

/// The one place a plugin's method is answered. Only `core.info` exists in
/// this task; an unknown method is `usage` (`docs/plugins.md` section 1).
fn dispatch(cx: &SessionCx, method: &str, _params: Option<Value>) -> Result<Value, ErrBody> {
    match method {
        "core.info" => Ok(json!({
            "core": cx.core_version,
            "proto": PROTOCOL_MAJORS,
            "plugin": cx.plugin,
            "granted": cx.granted,
        })),
        other => Err(ErrBody::new("usage", format!("unknown method {other:?}"))),
    }
}

async fn send<W: AsyncWrite + Unpin>(w: &mut W, m: &Message, t: Duration) -> Result<(), String> {
    match tokio::time::timeout(t, codec::write_message(w, m)).await {
        Ok(Ok(())) => Ok(()),
        Ok(Err(e)) => Err(e.to_string()),
        Err(_) => Err("write timed out".to_string()),
    }
}

/// Drives one welcomed connection until it ends; returns why. Pending core
/// requests are answered `unavailable` on the way out.
async fn session<S>(stream: S, mut cmd_rx: mpsc::Receiver<SessionCmd>, cx: Arc<SessionCx>) -> String
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let t = cx.timing.clone();
    let (mut rd, mut wr) = tokio::io::split(stream);
    // A frame is read by its own task: `read_exact` is not cancel safe, so
    // it must never sit directly in the select below.
    let (frame_tx, mut frames) = mpsc::channel::<Result<Decoded, CodecError>>(16);
    let reader = tokio::spawn(async move {
        loop {
            let r = codec::read_message(&mut rd).await;
            let last = r.is_err();
            if frame_tx.send(r).await.is_err() || last {
                break;
            }
        }
    });
    let (done_tx, mut done_rx) = mpsc::unbounded_channel::<(u64, Result<Value, ErrBody>)>();
    let mut inbound: HashMap<u64, tokio::task::AbortHandle> = HashMap::new();
    let mut pending: HashMap<u64, Pending> = HashMap::new();
    let mut warned: HashSet<String> = HashSet::new();
    let (mut next_id, mut ping_n, mut silent) = (1u64, 0u64, 0u32);
    let mut seen = true;
    let mut tick =
        tokio::time::interval_at(tokio::time::Instant::now() + t.ping_every, t.ping_every);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    let reason = loop {
        let next_deadline = pending.values().map(|p| p.deadline).min();
        tokio::select! {
            frame = frames.recv() => {
                let Some(frame) = frame else { break "connection closed".to_string() };
                let msg = match frame {
                    Err(CodecError::Eof) => break "connection closed (EOF)".to_string(),
                    Err(e) => break e.to_string(),
                    Ok(Decoded::UnknownKind(k)) => {
                        seen = true;
                        if warned.insert(k.clone()) {
                            cx.log.host(&format!("ignoring unknown frame kind {k:?}"));
                        }
                        continue;
                    }
                    Ok(Decoded::Msg(m)) => m,
                };
                seen = true;
                match msg {
                    Message::Req { id, m, p } => {
                        // One res per req: a reused live id cannot be answered
                        // twice, so it is a protocol error (the plugin crashes).
                        if inbound.contains_key(&id) {
                            break format!("protocol error: request id {id} reused while in flight");
                        }
                        let refuse = if inbound.len() >= MAX_IN_FLIGHT {
                            Some(ErrBody::new("unavailable", "too many requests in flight"))
                        } else {
                            None
                        };
                        if let Some(err) = refuse {
                            if let Err(e) = send(&mut wr, &Message::res_err(id, err), t.write).await {
                                break e;
                            }
                        } else {
                            let (cx2, done) = (cx.clone(), done_tx.clone());
                            let task = tokio::spawn(async move {
                                let _ = done.send((id, dispatch(&cx2, &m, p)));
                            });
                            inbound.insert(id, task.abort_handle());
                        }
                    }
                    res @ Message::Res { .. } => {
                        if let Some((id, result)) = res.into_result()
                            && let Some(p) = pending.remove(&id)
                        {
                            let _ = p.reply.send(result);
                        }
                    }
                    Message::Cancel { id } => {
                        if let Some(h) = inbound.remove(&id) {
                            h.abort();
                            let err = ErrBody::new("cancelled", "the request was cancelled");
                            if let Err(e) = send(&mut wr, &Message::res_err(id, err), t.write).await {
                                break e;
                            }
                        }
                    }
                    Message::Ping { n } => {
                        if let Err(e) = send(&mut wr, &Message::Pong { n }, t.write).await {
                            break e;
                        }
                    }
                    // Life signs and kinds that mean nothing from a plugin.
                    Message::Pong { .. }
                    | Message::Hello { .. }
                    | Message::Welcome { .. }
                    | Message::Ev { .. }
                    | Message::Shutdown { .. } => {}
                }
            }
            cmd = cmd_rx.recv() => match cmd {
                None => break "host dropped the session".to_string(),
                Some(SessionCmd::Shutdown { reason }) => {
                    if let Err(e) = send(&mut wr, &Message::Shutdown { reason }, t.write).await {
                        break e;
                    }
                }
                Some(SessionCmd::Call { method, params, timeout, reply }) => {
                    if pending.len() >= MAX_IN_FLIGHT {
                        let _ = reply.send(Err(ErrBody::new("unavailable", "too many requests in flight")));
                        continue;
                    }
                    let id = next_id;
                    next_id += 1;
                    let req = Message::Req { id, m: method, p: Some(params) };
                    if let Err(e) = send(&mut wr, &req, t.write).await {
                        let _ = reply.send(Err(ErrBody::new("unavailable", format!("plugin connection failed: {e}"))));
                        break e;
                    }
                    pending.insert(id, Pending { reply, deadline: tokio::time::Instant::now() + timeout });
                }
            },
            done = done_rx.recv() => {
                if let Some((id, result)) = done
                    && inbound.remove(&id).is_some()
                {
                    let m = match result {
                        Ok(v) => Message::res_ok(id, v),
                        Err(e) => Message::res_err(id, e),
                    };
                    if let Err(e) = send(&mut wr, &m, t.write).await {
                        break e;
                    }
                }
            }
            _ = tick.tick() => {
                if seen { silent = 0 } else { silent += 1 }
                seen = false;
                if silent >= t.missed_pings {
                    break format!("{silent} pings unanswered");
                }
                ping_n += 1;
                if let Err(e) = send(&mut wr, &Message::Ping { n: ping_n }, t.write).await {
                    break e;
                }
            }
            () = async {
                match next_deadline {
                    Some(d) => tokio::time::sleep_until(d).await,
                    None => std::future::pending().await,
                }
            } => {
                let now = tokio::time::Instant::now();
                let late: Vec<u64> = pending.iter().filter(|(_, p)| p.deadline <= now).map(|(i, _)| *i).collect();
                let mut failed = None;
                for id in late {
                    if let Some(p) = pending.remove(&id) {
                        let _ = p.reply.send(Err(ErrBody::new("unavailable", "the plugin did not answer in time")));
                    }
                    if let Err(e) = send(&mut wr, &Message::Cancel { id }, t.write).await {
                        failed = Some(e);
                        break;
                    }
                }
                if let Some(e) = failed {
                    break e;
                }
            }
        }
    };
    reader.abort();
    for h in inbound.values() {
        h.abort();
    }
    for (_, p) in pending.drain() {
        let _ = p.reply.send(Err(ErrBody::new(
            "unavailable",
            format!("plugin disconnected: {reason}"),
        )));
    }
    reason
}

#[cfg(test)]
#[path = "host_tests.rs"]
mod tests;
