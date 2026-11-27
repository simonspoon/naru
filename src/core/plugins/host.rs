//! The plugin host (`docs/plugins.md` sections 1, 3 and 7): one accept loop on
//! the local socket and one supervisor task per plugin that spawns the
//! process, hands it its token, waits for its `hello`, watches it (exit,
//! EOF, protocol errors, pings) and restarts it with backoff.
//!
//! It holds no business logic: a plugin's method is answered by [`dispatch`],
//! which checks the method's capability against what the plugin was granted
//! and then calls the same `core` function the matching API handler calls.
//! Which plugins run is `approval::gate`; the host moves processes to match it
//! (approve, revoke, disable, enable, rescan).

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::File;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;
use ts_rs::TS;

use super::PROTOCOL_MAJORS;
use super::approval::{self, Approved, Gate, Standing};
use super::codec::{self, CodecError, Decoded, ErrBody, Message};
use super::manifest::{PluginSpec, PluginUi, Sources, Verdict};
use super::transport::{Endpoint, Local, Transport};
use crate::core::cc_views::CcViews;
use crate::core::store::{Error, Store};
use crate::core::types::TaskSummary;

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export, export_to = "../frontend/src/types/", rename = "PluginState")]
pub enum Status {
    Invalid,
    Incompatible,
    Disabled,
    NeedsApproval,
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
#[derive(Debug, Clone, Serialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct PluginStatus {
    pub id: String,
    pub name: String,
    pub version: String,
    pub status: Status,
    pub pid: Option<u32>,
    #[ts(type = "number | null")]
    pub retry_in_ms: Option<u64>,
    pub last_error: Option<String>,
    /// `true`, `false` or `"bundled"`.
    #[ts(type = "boolean | \"bundled\"")]
    pub approved: Approved,
    pub bundled: bool,
    /// The manifest's entry command (the approval prompt shows it).
    pub entry: Vec<String>,
    /// The manifest's page and panel declarations; `null` with no UI.
    pub ui: Option<PluginUi>,
    /// What the manifest asks for.
    pub permissions: Vec<String>,
    /// What was approved (never shrinks).
    pub approved_permissions: Vec<String>,
    /// The manifest's permissions that are not approved yet.
    pub new_permissions: Vec<String>,
}

impl PluginStatus {
    /// A manifest and its approval state with no live process, as the CLI
    /// reports it without a serve: a plugin that could run is `not_running`.
    pub fn not_running(spec: &PluginSpec, standing: &Standing) -> PluginStatus {
        let (status, last_error) = gate_status(&approval::gate(spec, standing), Status::NotRunning);
        PluginStatus {
            id: spec.id.clone(),
            name: spec.name.clone(),
            version: spec.version.clone(),
            status,
            pid: None,
            retry_in_ms: None,
            last_error,
            approved: approval::approved(spec, standing),
            bundled: spec.bundled,
            entry: spec.entry.clone(),
            ui: spec.ui.clone(),
            permissions: spec.permissions.clone(),
            approved_permissions: standing
                .approval
                .as_ref()
                .map(|a| a.permissions.clone())
                .unwrap_or_default(),
            new_permissions: approval::new_permissions(spec, standing),
        }
    }
}

/// The status a gate reports when nothing is running; `run` is the one a
/// plugin that may run has.
fn gate_status(g: &Gate, run: Status) -> (Status, Option<String>) {
    match g {
        Gate::Run => (run, None),
        Gate::Invalid(why) => (Status::Invalid, Some(why.clone())),
        Gate::Incompatible(why) => (Status::Incompatible, Some(why.clone())),
        Gate::Disabled => (Status::Disabled, None),
        Gate::NeedsApproval(new) if new.is_empty() => (
            Status::NeedsApproval,
            Some("not approved yet: `naru plugin approve` it".to_string()),
        ),
        Gate::NeedsApproval(new) => (
            Status::NeedsApproval,
            Some(format!("not approved yet, it wants: {}", new.join(", "))),
        ),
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

/// The task that runs one plugin: present exactly while the plugin may run.
struct Supervisor {
    ctl: mpsc::UnboundedSender<Ctl>,
    task: JoinHandle<()>,
}

struct Entry {
    spec: PluginSpec,
    standing: Mutex<Standing>,
    live: Mutex<Live>,
    sup: Mutex<Option<Supervisor>>,
    session: Mutex<Option<mpsc::Sender<SessionCmd>>>,
    /// Set when the plugin is being stopped for good (revoked, disabled,
    /// removed), so `dispatch` refuses it at once, before the stop finishes.
    revoked: Arc<AtomicBool>,
}

impl Entry {
    /// An entry with nothing running. `off` is why the host cannot run it.
    fn new(spec: PluginSpec, standing: Standing, off: Option<&str>) -> Arc<Entry> {
        let (status, last_error) = match off {
            Some(why) => (Status::Unavailable, Some(why.to_string())),
            None => gate_status(&approval::gate(&spec, &standing), Status::Starting),
        };
        Arc::new(Entry {
            spec,
            standing: Mutex::new(standing),
            live: Mutex::new(Live {
                status,
                pid: None,
                retry_at: None,
                last_error,
            }),
            sup: Mutex::new(None),
            session: Mutex::new(None),
            revoked: Arc::new(AtomicBool::new(false)),
        })
    }

    fn gate(&self) -> Gate {
        approval::gate(&self.spec, &self.standing.lock().unwrap())
    }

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

    /// Reports a plugin that is not running because its gate says so.
    fn set_idle(&self, g: &Gate) {
        let (status, err) = gate_status(g, Status::NotRunning);
        let mut l = self.live.lock().unwrap();
        l.status = status;
        l.pid = None;
        l.retry_at = None;
        l.last_error = err;
    }

    fn status(&self) -> PluginStatus {
        let mut st = PluginStatus::not_running(&self.spec, &self.standing.lock().unwrap());
        let l = self.live.lock().unwrap();
        st.status = l.status;
        st.pid = l.pid;
        st.retry_in_ms = l
            .retry_at
            .map(|t| t.saturating_duration_since(Instant::now()).as_millis() as u64);
        st.last_error = l.last_error.clone();
        st
    }
}

/// What a supervisor needs from the host, shared by every task.
struct Shared {
    home: PathBuf,
    core_version: String,
    timing: Timing,
    endpoint: Endpoint,
    store: Arc<Mutex<Store>>,
    cc_views: CcViews,
    tokens: Tokens<Conn>,
}

type Conn = <Local as Transport>::Stream;

struct Slot<C> {
    plugin: String,
    /// The capabilities of the plugin's manifest: the `granted` of `welcome`.
    granted: Vec<String>,
    /// Taken by the first `hello` that names the token.
    tx: Option<oneshot::Sender<Result<C, String>>>,
}

type Tokens<C> = Mutex<HashMap<String, Slot<C>>>;

/// What the UI routes need to know about one plugin ([`Host::ui_source`]).
#[derive(Debug, Clone)]
pub struct UiSource {
    /// `<plugin dir>/<ui.dir>`, or the bundled plugin's embedded files.
    pub files: super::ui::UiFiles,
    pub rpc_timeout: Duration,
}

/// What [`Host::restart`] did.
#[derive(Debug, PartialEq)]
pub enum Restart {
    NotFound,
    /// Not allowed to run (invalid, incompatible, disabled, not approved) or
    /// the host is off: there is no supervisor.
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
    entries: Mutex<Vec<Arc<Entry>>>,
    /// Why the host is off; `None` while `run` is up.
    off: Option<String>,
    run: Option<Running>,
}

/// What a host that is up holds beyond its entries.
struct Running {
    shared: Arc<Shared>,
    sources: Sources,
    accept: Mutex<Option<JoinHandle<()>>>,
    /// The exclusive lock of `plugins.lock`; released at the end of
    /// `shutdown` so a re-exec'd serve can take it.
    lock: Mutex<Option<File>>,
    /// One approve/revoke/disable/enable/rescan at a time.
    ops: tokio::sync::Mutex<()>,
}

impl Host {
    /// A host with nothing to run: no lock, no socket, no tasks.
    pub fn disabled() -> Host {
        Host::off(Vec::new(), "the plugin host is not running")
    }

    /// A host that cannot come up: every plugin reports `unavailable`.
    fn off(plugins: Vec<(PluginSpec, Standing)>, why: &str) -> Host {
        let entries = plugins
            .into_iter()
            .map(|(s, st)| Entry::new(s, st, Some(why)))
            .collect();
        Host {
            inner: Arc::new(Inner {
                entries: Mutex::new(entries),
                off: Some(why.to_string()),
                run: None,
            }),
        }
    }

    /// A host that is off with these plugins listed (route tests).
    #[cfg(test)]
    pub(crate) fn off_with(specs: Vec<PluginSpec>) -> Host {
        Host::off(
            specs
                .into_iter()
                .map(|s| (s, Standing::default()))
                .collect(),
            "test host",
        )
    }

    /// The host of this process's environment: Naru's home, the discovered
    /// plugins, never on a throwaway db against the real home.
    pub async fn from_env(
        http_port: u16,
        core_version: &str,
        store: Arc<Mutex<Store>>,
        cc_views: CcViews,
    ) -> Host {
        let sources = Sources::from_env();
        if crate::core::runner::sandboxed_here(&crate::core::runner::runs_dir()) {
            let why = "plugin host off: a throwaway NARU_DB with the real NARU_HOME \
                       (set NARU_HOME too)";
            eprintln!("naru: {why}");
            let plugins = pair_with_standings(&store, sources.discover()).unwrap_or_default();
            return Host::off(plugins, why);
        }
        Host::start(sources, http_port, core_version, store, cc_views).await
    }

    pub async fn start(
        sources: Sources,
        http_port: u16,
        core_version: &str,
        store: Arc<Mutex<Store>>,
        cc_views: CcViews,
    ) -> Host {
        Host::start_with(
            sources,
            http_port,
            core_version,
            store,
            cc_views,
            Timing::default(),
        )
        .await
    }

    /// Takes the one-host-per-home lock, reaps the previous run's orphans,
    /// binds the socket and starts a supervisor for every plugin that may
    /// run. The lock is taken even when none does: a rescan or an approval
    /// reaches the serve through it. When the host cannot come up every
    /// plugin reports `unavailable`.
    pub async fn start_with(
        sources: Sources,
        http_port: u16,
        core_version: &str,
        store: Arc<Mutex<Store>>,
        cc_views: CcViews,
        timing: Timing,
    ) -> Host {
        let plugins = match pair_with_standings(&store, sources.discover()) {
            Ok(p) => p,
            Err(e) => {
                let why = format!("plugin host off: cannot read approvals: {e}");
                eprintln!("naru: {why}");
                return Host::off(Vec::new(), &why);
            }
        };
        let specs: Vec<&PluginSpec> = plugins.iter().map(|(s, _)| s).collect();
        let (lock, listener, endpoint) = match bring_up(&sources.home, http_port, &specs) {
            Ok(x) => x,
            Err(why) => {
                let why = format!("plugin host off: {why}");
                eprintln!("naru: {why}");
                return Host::off(plugins, &why);
            }
        };
        let shared = Arc::new(Shared {
            home: sources.home.clone(),
            core_version: core_version.to_string(),
            timing,
            endpoint,
            store,
            cc_views,
            tokens: Mutex::new(HashMap::new()),
        });
        let entries: Vec<Arc<Entry>> = plugins
            .into_iter()
            .map(|(spec, standing)| {
                let e = Entry::new(spec, standing, None);
                if e.gate() == Gate::Run {
                    start_supervisor(&shared, &e);
                }
                e
            })
            .collect();
        let accept = tokio::spawn(accept_loop(listener, shared.clone()));
        Host {
            inner: Arc::new(Inner {
                entries: Mutex::new(entries),
                off: None,
                run: Some(Running {
                    shared,
                    sources,
                    accept: Mutex::new(Some(accept)),
                    lock: Mutex::new(Some(lock)),
                    ops: tokio::sync::Mutex::new(()),
                }),
            }),
        }
    }

    fn entry(&self, id: &str) -> Option<Arc<Entry>> {
        let entries = self.inner.entries.lock().unwrap();
        entries.iter().find(|e| e.spec.id == id).cloned()
    }

    pub fn statuses(&self) -> Vec<PluginStatus> {
        let entries = self.inner.entries.lock().unwrap().clone();
        entries.iter().map(|e| e.status()).collect()
    }

    /// Where plugin `id`'s UI files are and how long its rpc may take, for
    /// the serving routes. `None` for an unknown id or one with no `ui`.
    pub fn ui_source(&self, id: &str) -> Option<UiSource> {
        let e = self.entry(id)?;
        let ui = e.spec.ui.as_ref()?;
        // A bundled plugin has no directory: its files are in the binary.
        let files = match super::manifest::bundled_ui_lookup(id).filter(|_| e.spec.bundled) {
            Some(lookup) => super::ui::UiFiles::Embedded(lookup),
            None => super::ui::UiFiles::Dir(e.spec.dir.join(&ui.dir)),
        };
        Some(UiSource {
            files,
            rpc_timeout: Duration::from_millis(u64::from(ui.rpc_timeout_ms)),
        })
    }

    /// The last `n` lines of plugin `id`'s log (`<home>/logs/plugins/<id>.log`);
    /// empty before the first write, `None` for an unknown id.
    pub fn log_tail(&self, id: &str, n: usize) -> Option<String> {
        self.entry(id)?;
        let home = match &self.inner.run {
            Some(run) => run.shared.home.clone(),
            None => super::naru_home(),
        };
        let path = home.join("logs").join("plugins").join(format!("{id}.log"));
        let text = std::fs::read(&path)
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .unwrap_or_default();
        Some(super::ui::tail_lines(&text, n))
    }

    /// Restarts plugin `id` now (backoff and give-up are reset).
    pub fn restart(&self, id: &str) -> Restart {
        let Some(e) = self.entry(id) else {
            return Restart::NotFound;
        };
        if let Some(sup) = e.sup.lock().unwrap().as_ref() {
            let _ = sup.ctl.send(Ctl::Restart);
            return Restart::Restarting;
        }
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
        let Some(e) = self.entry(id) else {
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

    fn running(&self) -> Result<&Running, Error> {
        self.inner.run.as_ref().ok_or_else(|| {
            Error::Conflict(
                self.inner
                    .off
                    .clone()
                    .unwrap_or_else(|| "the plugin host is off".into()),
            )
        })
    }

    /// Looks `id` up and runs `change` on the store, then moves the process
    /// to match the new standing (`stop_reason` is what a stopped plugin is
    /// told). Returns the plugin's status.
    async fn change(
        &self,
        id: &str,
        stop_reason: &str,
        change: impl FnOnce(&mut Store, &PluginSpec) -> Result<(), Error>,
    ) -> Result<PluginStatus, Error> {
        let run = self.running()?;
        let _ops = run.ops.lock().await;
        let e = self
            .entry(id)
            .ok_or_else(|| Error::NotFound(format!("plugin {id:?}")))?;
        let standing = {
            let mut store = run.shared.store.lock().unwrap();
            change(&mut store, &e.spec)?;
            plugin_standing(&store, id)?
        };
        settle(&run.shared, &e, standing, stop_reason).await;
        Ok(e.status())
    }

    /// Stores the approval of `id`'s manifest permissions (the union with
    /// what was approved) and starts it if that lets it run.
    pub async fn approve(&self, id: &str) -> Result<PluginStatus, Error> {
        self.change(id, "revoked", |s, spec| {
            approval::approve(s, spec).map(drop)
        })
        .await
    }

    /// Deletes the approval and stops the plugin (`shutdown` reason `revoked`).
    pub async fn revoke(&self, id: &str) -> Result<PluginStatus, Error> {
        self.change(id, "revoked", approval::revoke).await
    }

    /// Switches the plugin off and stops it (reason `disabled`).
    pub async fn disable(&self, id: &str) -> Result<PluginStatus, Error> {
        self.change(id, "disabled", |s, spec| {
            approval::set_disabled(s, spec, true)
        })
        .await
    }

    /// Switches the plugin on; it starts if it is approved.
    pub async fn enable(&self, id: &str) -> Result<PluginStatus, Error> {
        self.change(id, "disabled", |s, spec| {
            approval::set_disabled(s, spec, false)
        })
        .await
    }

    /// Discovers again. New plugins appear; removed ones are stopped (the
    /// clean sequence) and dropped; a changed manifest is re-evaluated: it
    /// restarts when it may still run (clearing `failed`) and stops when it
    /// now asks for more than was approved. An unchanged one is left alone.
    pub async fn rescan(&self) -> Result<Vec<PluginStatus>, Error> {
        let run = self.running()?;
        let _ops = run.ops.lock().await;
        let found = pair_with_standings(&run.shared.store, run.sources.discover())?;
        let old = self.inner.entries.lock().unwrap().clone();
        let mut next: Vec<Arc<Entry>> = Vec::new();
        for (spec, standing) in found {
            // A second spec with an id already placed (`Invalid`, duplicate)
            // never takes over or stops the entry that holds it.
            let placed = next.iter().any(|n| n.spec.id == spec.id);
            match old
                .iter()
                .find(|e| e.spec.id == spec.id)
                .filter(|_| !placed)
            {
                Some(e) if e.spec == spec => {
                    settle(&run.shared, e, standing, "revoked").await;
                    next.push(e.clone());
                }
                prev => {
                    let fresh = Entry::new(spec, standing.clone(), None);
                    let may_run = fresh.gate() == Gate::Run;
                    if let Some(prev) = prev {
                        stop_supervisor(prev, if may_run { "restart" } else { "revoked" }).await;
                    }
                    settle(&run.shared, &fresh, standing, "revoked").await;
                    next.push(fresh);
                }
            }
        }
        for gone in old
            .iter()
            .filter(|e| !next.iter().any(|n| n.spec.id == e.spec.id))
        {
            stop_supervisor(gone, "revoked").await;
        }
        *self.inner.entries.lock().unwrap() = next.clone();
        Ok(next.iter().map(|e| e.status()).collect())
    }

    /// The clean sequence for every plugin (`shutdown` frame, wait, TERM,
    /// wait, KILL), then the socket goes. Safe to call twice.
    pub async fn shutdown(&self) {
        let Some(run) = &self.inner.run else {
            return;
        };
        let entries = self.inner.entries.lock().unwrap().clone();
        let mut tasks = Vec::new();
        for e in &entries {
            if let Some(sup) = e.sup.lock().unwrap().take() {
                let _ = sup.ctl.send(Ctl::Shutdown("serve_exit".into()));
                tasks.push(sup.task);
            }
        }
        for t in tasks {
            let _ = t.await;
        }
        if let Some(a) = run.accept.lock().unwrap().take() {
            a.abort();
        }
        let _ = std::fs::remove_file(&run.shared.endpoint.0);
        // Unlocked, not only dropped: the flock lives on the open file
        // description, which another thread's forked child shares until it
        // execs, so a close alone can leave the lock held (naru task 3069).
        if let Some(lock) = run.lock.lock().unwrap().take() {
            let _ = lock.unlock();
        }
    }
}

fn plugin_standing(store: &Store, id: &str) -> Result<Standing, Error> {
    Ok(approval::standings(store)?.remove(id).unwrap_or_default())
}

/// Each spec with what the database says about it.
fn pair_with_standings(
    store: &Mutex<Store>,
    specs: Vec<PluginSpec>,
) -> Result<Vec<(PluginSpec, Standing)>, Error> {
    let all = approval::standings(&store.lock().unwrap())?;
    Ok(specs
        .into_iter()
        .map(|s| {
            let st = all.get(&s.id).cloned().unwrap_or_default();
            (s, st)
        })
        .collect())
}

/// Starts `e`'s supervisor (it was not running).
fn start_supervisor(shared: &Arc<Shared>, e: &Arc<Entry>) {
    e.revoked.store(false, Ordering::SeqCst);
    let (ctl_tx, ctl_rx) = mpsc::unbounded_channel();
    let task = tokio::spawn(supervise(shared.clone(), e.clone(), ctl_rx));
    *e.sup.lock().unwrap() = Some(Supervisor { ctl: ctl_tx, task });
}

/// Stops `e`'s supervisor by the clean sequence, telling the plugin `reason`.
async fn stop_supervisor(e: &Arc<Entry>, reason: &str) {
    let sup = e.sup.lock().unwrap().take();
    if let Some(sup) = sup {
        e.revoked.store(true, Ordering::SeqCst);
        let _ = sup.ctl.send(Ctl::Shutdown(reason.to_string()));
        let _ = sup.task.await;
    }
}

/// Makes `e` match `standing`: starts it when it may now run and is not
/// running, stops it (telling it `stop_reason`) when it may not, and reports
/// the gate's status when it is not running.
async fn settle(shared: &Arc<Shared>, e: &Arc<Entry>, standing: Standing, stop_reason: &str) {
    *e.standing.lock().unwrap() = standing;
    let gate = e.gate();
    let running = e.sup.lock().unwrap().is_some();
    match (gate == Gate::Run, running) {
        (true, false) => {
            e.set(Status::Starting, None, None, None);
            e.live.lock().unwrap().last_error = None;
            start_supervisor(shared, e);
        }
        (false, true) => {
            stop_supervisor(e, stop_reason).await;
            e.set_idle(&gate);
        }
        (false, false) => e.set_idle(&gate),
        (true, true) => {}
    }
}

/// Lock, reap, bind: everything that must happen in that order before the
/// first plugin starts.
fn bring_up(
    home: &Path,
    http_port: u16,
    plugins: &[&PluginSpec],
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
    for spec in plugins.iter().filter(|s| s.verdict == Verdict::Ready) {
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
                    let accepted =
                        handshake(&mut stream, &sh.tokens, &sh.core_version, sh.timing.hello).await;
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
    let (tx, expected, granted) = {
        let mut map = tokens.lock().unwrap();
        let slot = map.get_mut(&token)?;
        (slot.tx.take()?, slot.plugin.clone(), slot.granted.clone())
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
        granted,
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
            granted: spec.permissions.clone(),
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
            granted: spec.permissions.clone(),
            revoked: entry.revoked.clone(),
            store: sh.store.clone(),
            cc_views: sh.cc_views.clone(),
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
    /// The entry's `revoked` flag: set while the plugin is being stopped for good.
    revoked: Arc<AtomicBool>,
    store: Arc<Mutex<Store>>,
    cc_views: CcViews,
    timing: Timing,
    log: Arc<LogFile>,
}

struct Pending {
    reply: oneshot::Sender<Result<Value, ErrBody>>,
    deadline: tokio::time::Instant,
}

/// Every method a plugin may call and the capability it needs (`None`: none,
/// protocol housekeeping). The one table `dispatch` checks, `docs/plugins.md`
/// section 4: a method that is not here does not exist, and there is no
/// wildcard capability.
pub(crate) const METHODS: &[(&str, Option<&str>)] = &[
    ("core.info", None),
    ("projects.list", Some("projects.read")),
    ("project.get", Some("projects.read")),
    ("tasks.list", Some("tasks.read")),
    ("task.get", Some("tasks.read")),
    ("cc.dashboard", Some("cc.read")),
    ("cc.project_dashboard", Some("cc.read")),
    ("cc.scorecard", Some("cc.read")),
    ("cc.live", Some("cc.read")),
    ("cc.usage", Some("cc.read")),
    ("cc.session", Some("cc.read")),
    ("cc.session_graph", Some("cc.read")),
    ("cc.node_text", Some("cc.read")),
    ("cc.assignments", Some("cc.read")),
    ("cc.assign", Some("cc.assign")),
    ("events.subscribe", None),
    ("events.unsubscribe", None),
];

/// Every event topic a plugin may subscribe to and the capability it needs.
/// Core sends no other topic (`docs/plugins.md` section 1).
pub(crate) const TOPICS: &[(&str, &str)] = &[("cc.changed", "cc.read")];

const CC_CHANGED: &str = "cc.changed";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProjectsListParams {
    #[serde(default)]
    include_archived: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct IdParams {
    id: i64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TasksListParams {
    project: Option<i64>,
}

fn params<T: serde::de::DeserializeOwned>(method: &str, p: Option<Value>) -> Result<T, ErrBody> {
    serde_json::from_value(p.unwrap_or_else(|| json!({})))
        .map_err(|e| ErrBody::new("usage", format!("{method}: bad params: {e}")))
}

/// No parameters: an unknown key is `usage`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NoParams {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CcWindowParams {
    window: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CcProjectParams {
    project: i64,
    window: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CcScorecardParams {
    since: Option<String>,
    until: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CcLiveParams {
    minutes: Option<i64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CcSessionParams {
    id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CcGraphParams {
    id: String,
    limit: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CcNodeParams {
    session: String,
    node: String,
}

/// The params of `cc.assign` (the body the removed `PUT /api/cc/assignments`
/// took): `project_id` is required and may be null (null
/// removes), so a missing key never reads as a removal.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CcAssignParams {
    session_id: String,
    #[serde(default)]
    agent_id: Option<String>,
    #[serde(deserialize_with = "Option::deserialize")]
    project_id: Option<i64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EventsParams {
    topics: Vec<String>,
}

fn core_err(e: Error) -> ErrBody {
    ErrBody::new(e.code(), e.to_string())
}

fn to_json<T: Serialize>(v: &T) -> Result<Value, ErrBody> {
    serde_json::to_value(v).map_err(|e| ErrBody::new("conflict", e.to_string()))
}

/// The one place a plugin's method is answered: look the method up, check its
/// capability against the connection's granted set (fixed at `welcome`), and
/// only then call `core`. A read returns what its API twin returns, from the
/// same `Store` call.
async fn dispatch(cx: &SessionCx, method: &str, p: Option<Value>) -> Result<Value, ErrBody> {
    let Some((_, needs)) = METHODS.iter().find(|(m, _)| *m == method) else {
        return Err(ErrBody::new("usage", format!("unknown method {method:?}")));
    };
    if let Some(cap) = needs {
        check_cap(cx, method, cap)?;
    }
    match method {
        "core.info" => Ok(json!({
            "core": cx.core_version,
            "proto": PROTOCOL_MAJORS,
            "plugin": cx.plugin,
            "granted": cx.granted,
        })),
        // As `GET /api/projects[?include_archived]`.
        "projects.list" => {
            let q: ProjectsListParams = params(method, p)?;
            let store = cx.store.lock().unwrap();
            if q.include_archived {
                to_json(&store.list_projects_all().map_err(core_err)?)
            } else {
                to_json(&store.list_projects().map_err(core_err)?)
            }
        }
        // As `GET /api/projects/{id}`.
        "project.get" => {
            let q: IdParams = params(method, p)?;
            to_json(
                &cx.store
                    .lock()
                    .unwrap()
                    .get_project(q.id)
                    .map_err(core_err)?,
            )
        }
        // As `GET /api/tasks[?project]` (the other query filters are not offered).
        "tasks.list" => {
            let q: TasksListParams = params(method, p)?;
            let store = cx.store.lock().unwrap();
            let tasks: Vec<TaskSummary> = store
                .list_tasks(q.project)
                .map_err(core_err)?
                .iter()
                .map(TaskSummary::from)
                .collect();
            to_json(&tasks)
        }
        // As `GET /api/tasks/{id}`.
        "task.get" => {
            let q: IdParams = params(method, p)?;
            to_json(&cx.store.lock().unwrap().get_task(q.id).map_err(core_err)?)
        }
        // The `cc.*` arms decode, call the shared `CcViews` (the very code the
        // `/api/cc` routes run) and encode.
        "cc.dashboard" => {
            let q: CcWindowParams = params(method, p)?;
            to_json(&cx.cc_views.dashboard(q.window).await.map_err(cc_err)?)
        }
        "cc.project_dashboard" => {
            let q: CcProjectParams = params(method, p)?;
            to_json(
                &cx.cc_views
                    .project_dashboard(q.project, q.window)
                    .await
                    .map_err(cc_err)?,
            )
        }
        "cc.scorecard" => {
            let q: CcScorecardParams = params(method, p)?;
            to_json(
                &cx.cc_views
                    .scorecard(q.since, q.until)
                    .await
                    .map_err(core_err)?,
            )
        }
        "cc.live" => {
            let q: CcLiveParams = params(method, p)?;
            to_json(&cx.cc_views.live(q.minutes).await.map_err(core_err)?)
        }
        "cc.usage" => {
            let _: NoParams = params(method, p)?;
            to_json(&cx.cc_views.usage().await.map_err(cc_err)?)
        }
        "cc.session" => {
            let q: CcSessionParams = params(method, p)?;
            to_json(&cx.cc_views.session(&q.id).await.map_err(core_err)?)
        }
        "cc.session_graph" => {
            let q: CcGraphParams = params(method, p)?;
            to_json(
                &cx.cc_views
                    .session_graph(&q.id, q.limit)
                    .await
                    .map_err(core_err)?,
            )
        }
        "cc.node_text" => {
            let q: CcNodeParams = params(method, p)?;
            to_json(
                &cx.cc_views
                    .node_text(&q.session, &q.node)
                    .await
                    .map_err(core_err)?,
            )
        }
        "cc.assignments" => {
            let _: NoParams = params(method, p)?;
            to_json(&cx.cc_views.assignments().await.map_err(core_err)?)
        }
        "cc.assign" => {
            let q: CcAssignParams = params(method, p)?;
            to_json(
                &cx.cc_views
                    .assign(&q.session_id, q.agent_id.as_deref(), q.project_id)
                    .await
                    .map_err(core_err)?,
            )
        }
        // Subscriptions are per connection: `session()` answers them itself.
        other => Err(ErrBody::new("usage", format!("unknown method {other:?}"))),
    }
}

fn cc_err(e: crate::core::cc_views::CcViewError) -> ErrBody {
    core_err(e.into_error())
}

/// The capability gate: refused once the plugin is being stopped for good, or
/// when `cap` is not in the set fixed at `welcome`.
fn check_cap(cx: &SessionCx, what: &str, cap: &str) -> Result<(), ErrBody> {
    if cx.revoked.load(Ordering::SeqCst) || !cx.granted.iter().any(|g| g == cap) {
        return Err(ErrBody::new(
            "forbidden",
            format!(
                "{what} needs the {cap} capability, which plugin {} was not granted",
                cx.plugin
            ),
        ));
    }
    Ok(())
}

/// `events.subscribe` / `events.unsubscribe`: no capability for the method,
/// one per topic. Every topic is checked before any is applied. Returns the
/// subscriptions now held.
fn events_call(
    cx: &SessionCx,
    subs: &mut HashSet<String>,
    method: &str,
    p: Option<Value>,
) -> Result<Value, ErrBody> {
    let q: EventsParams = params(method, p)?;
    for topic in &q.topics {
        let Some((_, cap)) = TOPICS.iter().find(|(t, _)| t == topic) else {
            return Err(ErrBody::new("usage", format!("unknown topic {topic:?}")));
        };
        check_cap(cx, &format!("topic {topic}"), cap)?;
    }
    for topic in q.topics {
        if method == "events.subscribe" {
            subs.insert(topic);
        } else {
            subs.remove(&topic);
        }
    }
    let mut held: Vec<&String> = subs.iter().collect();
    held.sort();
    Ok(json!({ "topics": held }))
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
    let mut subs: HashSet<String> = HashSet::new();
    let mut stamp_rx = cx.cc_views.stamp_changes();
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
                        } else if m == "events.subscribe" || m == "events.unsubscribe" {
                            let had = subs.contains(CC_CHANGED);
                            let reply = match events_call(&cx, &mut subs, &m, p) {
                                Ok(v) => Message::res_ok(id, v),
                                Err(e) => Message::res_err(id, e),
                            };
                            // Only moves after a new subscription are delivered.
                            if !had && subs.contains(CC_CHANGED) {
                                stamp_rx.borrow_and_update();
                            }
                            if let Err(e) = send(&mut wr, &reply, t.write).await {
                                break e;
                            }
                        } else {
                            let (cx2, done) = (cx.clone(), done_tx.clone());
                            let task = tokio::spawn(async move {
                                let _ = done.send((id, dispatch(&cx2, &m, p).await));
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
            moved = stamp_rx.changed(), if subs.contains(CC_CHANGED) => {
                if moved.is_err() {
                    subs.remove(CC_CHANGED);
                    continue;
                }
                let stamp = *stamp_rx.borrow_and_update();
                let ev = Message::Ev { topic: CC_CHANGED.to_string(), p: json!({ "stamp": stamp }) };
                if let Err(e) = send(&mut wr, &ev, t.write).await {
                    break e;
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
