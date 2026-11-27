//! The CC Dashboard's views, lifted out of the HTTP handlers so the API and
//! the plugin host's `cc.*` socket methods run the very same code
//! (`docs/plugins.md` section 8).
//!
//! One cloneable [`CcViews`] owns what the handlers used to keep in
//! `AppState`: the dashboard caches, the scorecard cache, the sync gate and the
//! live-usage cache with its single-flight lock. Every view syncs transcripts
//! first (where it did before), then serves from a cache keyed by the
//! db-derived `Store::cc_stamp` — persisted row counts, not file mtimes — so an
//! ingest by another process invalidates it, while deleting a transcript file
//! (which must not drop history from the view) does not.

use std::collections::HashMap;
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use super::cc::{self, CcSyncReport};
use super::types::CcAssignment;
use super::{
    CcDashboard, CcLive, CcNodeText, CcScorecard, CcSessionDetail, CcSessionGraph, CcUsage, Error,
    Result, Store,
};

/// How long a fetched usage snapshot is reused before re-fetching from Anthropic.
const USAGE_TTL_SECS: i64 = 60;

/// `(since, until)` as the caller sent them — the scorecard cache key.
type ScorecardKey = (Option<String>, Option<String>);

/// `(project_id, window key)` — the project dashboard cache key.
type ProjectKey = (i64, String);

/// A scorecard's stamp: `cc_stamp`, the library version count, the task-event stamp.
type ScorecardStamp = (i64, i64, String);

/// Distinct-key caps: `window` (and the scorecard bounds) are caller input.
const DASHBOARD_CACHE_CAP: usize = 16;
const PROJECT_DASHBOARD_CACHE_CAP: usize = 64;
const SCORECARD_CACHE_CAP: usize = 16;

/// What a view that reads the live usage endpoint can fail with: a core
/// [`Error`], or the endpoint itself being unreachable / reporting no open
/// window. `/api/cc/usage` answers the second as 502 `unavailable` (a
/// dependency mesa does not own misbehaved), where `Error::Unavailable` is 503.
#[derive(Debug)]
pub enum CcViewError {
    Upstream(String),
    Core(Error),
}

impl From<Error> for CcViewError {
    fn from(e: Error) -> Self {
        CcViewError::Core(e)
    }
}

impl CcViewError {
    /// The error as a core one, for callers with no 502/503 distinction (the
    /// plugin host's socket codes).
    pub fn into_error(self) -> Error {
        match self {
            CcViewError::Upstream(m) => Error::Unavailable(m),
            CcViewError::Core(e) => e,
        }
    }
}

impl fmt::Display for CcViewError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CcViewError::Upstream(m) => f.write_str(m),
            CcViewError::Core(e) => e.fmt(f),
        }
    }
}

/// Clears the `usage_refreshing` flag when dropped, so the background-refresh
/// slot is freed even if the refresh task panics mid-flight.
struct ResetOnDrop<'a>(&'a AtomicBool);

impl Drop for ResetOnDrop<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

fn unix_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Dashboard cache key. A window's span moves while its `cc_stamp` may not —
/// a subscription window when it rolls over, a day window at UTC midnight — so
/// the cutoff resolved at `now` is part of the key rather than the window token
/// alone. `all` has none.
fn cache_key(window: &str, since: Option<i64>, now: i64) -> String {
    match since.or_else(|| cc::window_cutoff(window, now)) {
        Some(s) => format!("{window}@{s}"),
        None => window.to_string(),
    }
}

/// Runs a blocking call on the blocking pool; a panicked or cancelled worker is
/// `unavailable`.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| Error::Unavailable(format!("reading the mesa config failed: {e}")))?
}

#[derive(Clone)]
pub struct CcViews {
    store: Arc<Mutex<Store>>,
    /// Global dashboard cache, keyed by window (and resolved cutoff).
    cc_cache: Arc<Mutex<HashMap<String, (i64, CcDashboard)>>>,
    /// Per-project dashboard cache (its own map), keyed by `(project_id,
    /// window)`. `cc_stamp` is a global counter, so any ingest anywhere
    /// conservatively invalidates every project's entry too.
    project_cc_cache: Arc<Mutex<HashMap<ProjectKey, (i64, CcDashboard)>>>,
    /// Serializes `sync_shared` runs and the reset (a second caller waits, so
    /// its response still reflects a finished ingest without a second walk).
    cc_sync: Arc<Mutex<()>>,
    /// Model scorecard cache, stamped with the `cc_stamp`, the stored
    /// agent-definition version count and the task-event stamp.
    cc_scorecard_cache: Arc<Mutex<HashMap<ScorecardKey, (ScorecardStamp, CcScorecard)>>>,
    /// Live subscription-usage cache: `(fetched_unix, data)`. Each fetch hits
    /// Anthropic's usage endpoint, so a short TTL throttles outbound calls.
    usage_cache: Arc<Mutex<Option<(i64, CcUsage)>>>,
    /// Single-flight guard for the upstream usage fetch, so concurrent cold /
    /// refresh requests collapse to one outbound call (the 429 source).
    usage_lock: Arc<tokio::sync::Mutex<()>>,
    /// True while a background (serve-stale) refresh is in flight, so repeated
    /// polls spawn at most one refresh task.
    usage_refreshing: Arc<AtomicBool>,
    /// The last `cc_stamp` any view saw. The plugin host's `cc.changed`
    /// subscribers wait on it; best-effort, no history.
    stamp: Arc<tokio::sync::watch::Sender<i64>>,
}

impl CcViews {
    pub fn new(store: Arc<Mutex<Store>>) -> Self {
        let first = store.lock().unwrap().cc_stamp().unwrap_or(0);
        CcViews {
            store,
            stamp: Arc::new(tokio::sync::watch::channel(first).0),
            cc_cache: Arc::new(Mutex::new(HashMap::new())),
            project_cc_cache: Arc::new(Mutex::new(HashMap::new())),
            cc_sync: Arc::new(Mutex::new(())),
            cc_scorecard_cache: Arc::new(Mutex::new(HashMap::new())),
            usage_cache: Arc::new(Mutex::new(None)),
            usage_lock: Arc::new(tokio::sync::Mutex::new(())),
            usage_refreshing: Arc::new(AtomicBool::new(false)),
        }
    }

    /// A receiver for the last seen `cc_stamp`; it is marked seen at the
    /// current value, so only later moves wake it.
    pub fn stamp_changes(&self) -> tokio::sync::watch::Receiver<i64> {
        self.stamp.subscribe()
    }

    /// Publishes `stamp` if it moved.
    fn note_stamp(&self, stamp: i64) {
        self.stamp.send_if_modified(|seen| {
            let moved = *seen != stamp;
            *seen = stamp;
            moved
        });
    }

    /// Ingests new transcript lines off the async workers without holding the
    /// store lock across the ingest (`cc::sync_shared` locks it per file),
    /// then publishes the `cc_stamp` it left.
    async fn sync(&self) -> Result<()> {
        let store = self.store.clone();
        let gate = self.cc_sync.clone();
        let stamp = blocking(move || {
            let _one_at_a_time = gate.lock().unwrap_or_else(|e| e.into_inner());
            cc::sync_shared(&store, false)?;
            let stamp = store.lock().unwrap().cc_stamp()?;
            Ok(stamp)
        })
        .await?;
        self.note_stamp(stamp);
        Ok(())
    }

    /// Purges the stored cc_* telemetry and re-ingests every transcript still
    /// on disk (`cc::reset_and_sync`). Takes the sync gate first, then the
    /// store: a reset must not land between an in-flight sync's files, or its
    /// stale cursors would skip rows. No cache invalidation: both dashboard
    /// caches are keyed by `Store::cc_stamp`, and the purge moves it.
    pub async fn reset(&self) -> Result<CcSyncReport> {
        let store = self.store.clone();
        let gate = self.cc_sync.clone();
        let (report, stamp) = blocking(move || {
            let _one_at_a_time = gate.lock().unwrap_or_else(|e| e.into_inner());
            let mut store = store.lock().unwrap();
            let report = cc::reset_and_sync(&mut store)?;
            Ok((report, store.cc_stamp()?))
        })
        .await?;
        self.note_stamp(stamp);
        Ok(report)
    }

    /// The CC telemetry dashboard for `window` (default `30d`; `7d` | `30d` |
    /// `90d` | `all` | `<n>d` | `cc-5h` | `cc-7d`, the last two scoped to the
    /// open subscription window). Syncs, then serves from the stamp-keyed cache.
    pub async fn dashboard(
        &self,
        window: Option<String>,
    ) -> std::result::Result<CcDashboard, CcViewError> {
        let window = window.unwrap_or_else(|| "30d".to_string());
        let since = self.usage_window_since(&window).await?;
        let stamp = {
            self.sync().await?;
            let store = self.store.lock().unwrap();
            store.cc_stamp()?
        };
        let key = cache_key(&window, since, unix_secs());
        {
            let cache = self.cc_cache.lock().unwrap();
            if let Some((cached, dash)) = cache.get(&key)
                && *cached == stamp
            {
                return Ok(dash.clone());
            }
        }
        let mut dash = {
            let store = self.store.lock().unwrap();
            match since {
                Some(s) => cc::collect_since(&store, &window, s)?,
                None => cc::collect(&store, &window)?,
            }
        };
        // `collect` returns every session; the bounded payload keeps the true
        // total in `overview.sessions`.
        dash.sessions.truncate(cc::MAX_SESSION_ROWS);
        {
            let mut cache = self.cc_cache.lock().unwrap();
            if cache.len() >= DASHBOARD_CACHE_CAP {
                cache.clear();
            }
            cache.insert(key, (stamp, dash.clone()));
        }
        Ok(dash)
    }

    /// [`CcViews::dashboard`] filtered to sessions whose `cwd` matches this
    /// project's `local_path` or any of its `previous_paths`
    /// (`cc::collect_for_project`). An unknown id is `not_found` before any
    /// sync/collect work; a project with no path, or one matching no sessions,
    /// is an ordinary zero-valued dashboard.
    pub async fn project_dashboard(
        &self,
        project_id: i64,
        window: Option<String>,
    ) -> std::result::Result<CcDashboard, CcViewError> {
        let window = window.unwrap_or_else(|| "30d".to_string());
        let since = self.usage_window_since(&window).await?;
        let paths = {
            let store = self.store.lock().unwrap();
            let project = store.get_project(project_id)?; // unknown id -> not_found here
            let mut paths = project.previous_paths;
            paths.extend(project.local_path);
            paths
        };
        let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
        let stamp = {
            self.sync().await?;
            let store = self.store.lock().unwrap();
            store.cc_stamp()?
        };
        let key = (project_id, cache_key(&window, since, unix_secs()));
        {
            let cache = self.project_cc_cache.lock().unwrap();
            if let Some((cached, dash)) = cache.get(&key)
                && *cached == stamp
            {
                return Ok(dash.clone());
            }
        }
        let mut dash = {
            let store = self.store.lock().unwrap();
            match since {
                Some(s) => cc::collect_for_project_since(&store, &window, s, &paths)?,
                None => cc::collect_for_project(&store, &window, &paths)?,
            }
        };
        dash.sessions.truncate(cc::MAX_SESSION_ROWS);
        {
            let mut cache = self.project_cc_cache.lock().unwrap();
            // Sized up from the global cache's cap for the added project dimension.
            if cache.len() >= PROJECT_DASHBOARD_CACHE_CAP {
                cache.clear();
            }
            cache.insert(key, (stamp, dash.clone()));
        }
        Ok(dash)
    }

    /// The model scorecard (`cc::scorecard`, unfiltered by agent). A bad date
    /// is `validation`.
    pub async fn scorecard(
        &self,
        since: Option<String>,
        until: Option<String>,
    ) -> Result<CcScorecard> {
        let stamp = {
            self.sync().await?;
            let store = self.store.lock().unwrap();
            (
                store.cc_stamp()?,
                store.library_versions_stamp()?,
                store.task_events_stamp()?,
            )
        };
        let key: ScorecardKey = (since.clone(), until.clone());
        {
            let cache = self.cc_scorecard_cache.lock().unwrap();
            if let Some((cached, card)) = cache.get(&key)
                && *cached == stamp
            {
                return Ok(card.clone());
            }
        }
        let card = {
            let store = self.store.lock().unwrap();
            cc::scorecard(&store, since.as_deref(), until.as_deref(), None)?
        };
        {
            let mut cache = self.cc_scorecard_cache.lock().unwrap();
            if cache.len() >= SCORECARD_CACHE_CAP {
                cache.clear();
            }
            cache.insert(key, (stamp, card.clone()));
        }
        Ok(card)
    }

    /// The currently-running sessions (`minutes` defaults to
    /// `cc::DEFAULT_LIVE_MINUTES`). Computed fresh each call — it only parses
    /// recently-modified transcripts — and neither syncs nor caches.
    pub async fn live(&self, minutes: Option<i64>) -> Result<CcLive> {
        Ok(cc::live(minutes.unwrap_or(cc::DEFAULT_LIVE_MINUTES)))
    }

    /// One session's aggregate detail. Syncs first, not cached; an unknown
    /// session is `not_found`.
    pub async fn session(&self, session_id: &str) -> Result<CcSessionDetail> {
        self.sync().await?;
        let detail = {
            let store = self.store.lock().unwrap();
            cc::session_detail(&store, session_id)?
        };
        detail.ok_or_else(|| Error::NotFound(format!("no ingested session {session_id}")))
    }

    /// One session's call tree. Syncs first, not cached; `limit` defaults to
    /// `cc::GRAPH_NODE_LIMIT` and is clamped to 5000 (the cost is linear in the
    /// nodes serialized). An unknown session is `not_found`, never an empty graph.
    pub async fn session_graph(
        &self,
        session_id: &str,
        limit: Option<usize>,
    ) -> Result<CcSessionGraph> {
        let limit = limit.unwrap_or(cc::GRAPH_NODE_LIMIT).min(5_000);
        self.sync().await?;
        let graph = {
            let store = self.store.lock().unwrap();
            cc::session_graph(&store, session_id, limit)?
        };
        graph.ok_or_else(|| Error::NotFound(format!("no ingested session {session_id}")))
    }

    /// One graph node's own text. Syncs first, not cached. Unknown node is
    /// `not_found`, the bodyless `session` node `validation`, a transcript
    /// deleted off disk `unavailable`.
    pub async fn node_text(&self, session_id: &str, node_id: &str) -> Result<CcNodeText> {
        self.sync().await?;
        let store = self.store.lock().unwrap();
        cc::node_text(&store, session_id, node_id)
    }

    /// Every manual project assignment.
    pub async fn assignments(&self) -> Result<Vec<CcAssignment>> {
        let store = self.store.lock().unwrap();
        store.cc_assignments(None)
    }

    /// Sets (or, with `project_id = None`, removes) the assignment of one
    /// session / run (`agent_id` `None` or `""` is the whole session); returns
    /// the rows written or removed. Removing nothing is `not_found`.
    pub async fn assign(
        &self,
        session_id: &str,
        agent_id: Option<&str>,
        project_id: Option<i64>,
    ) -> Result<Vec<CcAssignment>> {
        let agent_id = agent_id.unwrap_or_default();
        let mut store = self.store.lock().unwrap();
        match project_id {
            Some(pid) => cc::assign_one(&mut store, pid, session_id, agent_id),
            None => {
                let removed = store.cc_unassign(Some(session_id), Some(agent_id), None)?;
                if removed.is_empty() {
                    return Err(Error::NotFound("no matching assignment".into()));
                }
                Ok(removed)
            }
        }
    }

    /// Live Claude Code subscription usage (plan limits + reset times), cached
    /// for [`USAGE_TTL_SECS`] so polling doesn't hammer Anthropic. A missing
    /// token or unreachable upstream is [`CcViewError::Upstream`].
    pub async fn usage(&self) -> std::result::Result<CcUsage, CcViewError> {
        let now = unix_secs();
        let cached = self.usage_cache.lock().unwrap().clone();
        match cached {
            // Fresh: serve straight from cache.
            Some((at, usage)) if now - at < USAGE_TTL_SECS => Ok(usage),
            // Stale-but-present: serve stale immediately and refresh behind it,
            // so the client never waits and N concurrent polls cause at most one
            // outbound call (the `swap` admits a single background refresh).
            Some((_, stale)) => {
                if !self.usage_refreshing.swap(true, Ordering::SeqCst) {
                    let views = self.clone();
                    tokio::spawn(async move {
                        // Reset the flag on the way out — including via panic
                        // unwind (e.g. a poisoned cache mutex), so a single
                        // failed refresh can't disable all future ones.
                        let _reset = ResetOnDrop(&views.usage_refreshing);
                        let _ = views.refresh_usage().await;
                    });
                }
                Ok(stale)
            }
            // Cold (no cache yet): fetch synchronously, single-flighted so a
            // burst of first-time requests still makes one upstream call.
            None => self.refresh_usage().await,
        }
    }

    /// Fetches live usage from Anthropic and updates the cache, serializing the
    /// blocking `curl` behind `usage_lock` so concurrent callers collapse to one
    /// outbound call. Waiters re-check the cache after acquiring the lock and
    /// return the just-fetched value without hitting the network again.
    async fn refresh_usage(&self) -> std::result::Result<CcUsage, CcViewError> {
        let _guard = self.usage_lock.lock().await;
        // A peer may have refreshed while we waited for the lock.
        let now = unix_secs();
        if let Some((at, usage)) = self.usage_cache.lock().unwrap().as_ref()
            && now - *at < USAGE_TTL_SECS
        {
            return Ok(usage.clone());
        }
        // The fetch shells out to `curl` (blocking, up to 10s); keep it off the
        // async worker thread.
        let usage = tokio::task::spawn_blocking(super::usage::fetch)
            .await
            .map_err(|e| CcViewError::Upstream(format!("usage fetch panicked: {e}")))?
            .map_err(CcViewError::Upstream)?;
        *self.usage_cache.lock().unwrap() = Some((unix_secs(), usage.clone()));
        Ok(usage)
    }

    /// Cutoff for the two subscription windows (`cc::USAGE_WINDOWS`), read off
    /// the same cached snapshot the Subscription card polls — `Ok(None)` for
    /// every ordinary window, which derives its cutoff from the clock alone.
    ///
    /// The cached snapshot is good enough on purpose: a window boundary moves
    /// once every five hours (or seven days), so a reading up to
    /// [`USAGE_TTL_SECS`] old still names the same open window, and the
    /// dashboard's 20s poll must not turn into a `curl` per poll. An
    /// unreachable endpoint, or one reporting no open window, is `unavailable`:
    /// mesa never invents the cutoff and silently labels some other span as this
    /// session.
    async fn usage_window_since(
        &self,
        window: &str,
    ) -> std::result::Result<Option<i64>, CcViewError> {
        if !cc::is_usage_window(window) {
            return Ok(None);
        }
        let now = unix_secs();
        let cached = self.usage_cache.lock().unwrap().clone();
        let usage = match cached {
            Some((at, usage)) if now - at < USAGE_TTL_SECS => usage,
            // A refresh that fails falls back to the last snapshot **if the
            // window it names has not closed yet** — a still-open window is
            // still the right answer no matter how old the reading is, and this
            // endpoint is polled from several places and rate-limits (429). A
            // snapshot whose window has since rolled over is useless, so that
            // failure is real.
            Some((_, stale)) => match self.refresh_usage().await {
                Ok(usage) => usage,
                Err(e) => match (
                    cc::usage_window_start(window, &stale),
                    cc::usage_window_len(window),
                ) {
                    (Some(start), Some(len)) if start + len > now => stale,
                    _ => return Err(e),
                },
            },
            None => self.refresh_usage().await?,
        };
        cc::usage_window_start(window, &usage)
            .map(Some)
            .ok_or_else(|| {
                CcViewError::Upstream(format!("no open {window} usage window to report on"))
            })
    }
}

/// Fixtures shared with the plugin host's tests (`docs/plugins.md` section 8):
/// a store holding sessions dated relative to now, so the 7d and 30d windows
/// are non-empty and differ.
#[cfg(test)]
pub(crate) mod test_support {
    use super::*;
    use crate::core::attachments::ENV_LOCK;
    use crate::core::store::{
        CcFileBatch, CcFileCursor, CcMessageRow, CcSessionUpsert, CcToolCallRow,
    };

    /// The cwd of the in-window session and of the fixture's project.
    pub(crate) const WIDGET_CWD: &str = "/home/me/work/widget";

    /// One session of a message (`output` tokens) and a tool call at `ts`, in
    /// `cwd`. Callers give sessions distinct `output` so no ranking in a
    /// dashboard ties (ties order by hash iteration).
    pub(crate) fn seed_session(store: &mut Store, id: &str, cwd: &str, ts: i64, output: i64) {
        let msg = CcMessageRow {
            message_id: None,
            cost_micro_usd: None,
            uuid: format!("{id}-u1"),
            session_id: id.into(),
            agent_id: None,
            ts,
            model: "claude-opus-4-8".into(),
            input_tokens: 100,
            output_tokens: output,
            cache_read_tokens: 0,
            cache_creation_tokens: 0,
            cache_creation_1h_tokens: None,
            skill: None,
            agent: None,
            preview: None,
        };
        let call = CcToolCallRow {
            tool_use_id: format!("{id}-tu"),
            message_uuid: format!("{id}-u1"),
            session_id: id.into(),
            agent_id: None,
            name: "Bash".into(),
            caller: None,
            ts,
            target: Some("echo hi".into()),
        };
        store
            .cc_ingest_file(
                &format!("/t/{id}.jsonl"),
                &CcFileCursor {
                    mtime: 1,
                    size: 1,
                    byte_offset: 1,
                },
                &CcFileBatch {
                    sessions: vec![CcSessionUpsert {
                        session_id: id.into(),
                        cwd: Some(cwd.into()),
                        git_branch: Some("main".into()),
                        entrypoint: Some("cli".into()),
                        used_subagent: false,
                        start_ts: Some(ts),
                        end_ts: Some(ts + 10),
                        main_agent: None,
                    }],
                    agent_runs: Vec::new(),
                    messages: vec![msg],
                    tool_calls: vec![call],
                    tool_errors: Vec::new(),
                    prompts: Vec::new(),
                    node_files: Vec::new(),
                },
            )
            .unwrap();
    }

    /// `recent` (a day old, inside [`WIDGET_CWD`]) and `older` (ten days old,
    /// elsewhere): the 7d window holds one session, 30d both.
    pub(crate) fn seed_recent_sessions(store: &mut Store) {
        let now = unix_secs();
        seed_session(store, "recent", WIDGET_CWD, now - 86_400, 50);
        seed_session(store, "older", "/home/me/other", now - 10 * 86_400, 80);
    }

    /// The store, [`CcViews`] over it and a project over [`WIDGET_CWD`], with
    /// the transcript dir pointed at an empty temp dir. Holds `ENV_LOCK` for
    /// its life.
    pub(crate) struct RecentFixture {
        _env: std::sync::MutexGuard<'static, ()>,
        pub(crate) dir: tempfile::TempDir,
        pub(crate) store: Arc<Mutex<Store>>,
        pub(crate) views: CcViews,
        pub(crate) project_id: i64,
    }

    pub(crate) fn recent_fixture() -> RecentFixture {
        let env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir().unwrap();
        // SAFETY: ENV_LOCK is held for the fixture's life.
        unsafe {
            std::env::set_var("MESA_CC_PROJECTS_DIR", dir.path().join("projects"));
            std::env::set_var("MESA_CC_LEDGER", "/nonexistent/headless.jsonl");
        }
        let mut store = Store::open(&dir.path().join("t.db")).unwrap();
        seed_recent_sessions(&mut store);
        let project = store
            .create_project("widget", None, None, Some(WIDGET_CWD), None)
            .unwrap();
        let store = Arc::new(Mutex::new(store));
        RecentFixture {
            _env: env,
            dir,
            views: CcViews::new(store.clone()),
            store,
            project_id: project.id,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::attachments::ENV_LOCK;
    use crate::core::cc::tests::seed_big_session;

    /// A store holding the seeded session, a project over its cwd, and the
    /// transcript dir pointed at an empty temp dir so `sync` ingests nothing
    /// from this machine. Holds `ENV_LOCK` for the test's life.
    struct Fixture {
        _env: std::sync::MutexGuard<'static, ()>,
        _dir: tempfile::TempDir,
        views: CcViews,
        project_id: i64,
    }

    fn fixture() -> Fixture {
        let env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir().unwrap();
        // SAFETY: ENV_LOCK is held for the fixture's life.
        unsafe {
            std::env::set_var("MESA_CC_PROJECTS_DIR", dir.path().join("projects"));
            std::env::set_var("MESA_CC_LEDGER", "/nonexistent/headless.jsonl");
        }
        let mut store = Store::open(&dir.path().join("t.db")).unwrap();
        seed_big_session(&mut store);
        // The seeded session's cwd is /home/me/work/widget.
        let project = store
            .create_project("widget", None, None, Some("/home/me/work/widget"), None)
            .unwrap();
        Fixture {
            _env: env,
            _dir: dir,
            views: CcViews::new(Arc::new(Mutex::new(store))),
            project_id: project.id,
        }
    }

    fn run<F: std::future::Future>(f: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(f)
    }

    fn json<T: serde::Serialize>(v: &T) -> serde_json::Value {
        serde_json::to_value(v).unwrap()
    }

    /// The pre-split computation: collect straight off the store, truncated.
    /// `generated_at_unix` is the clock second a dashboard was built in, so
    /// `got` (built first, or served from the cache) may be seconds older;
    /// it is checked not to be newer, then taken from `got`.
    fn direct(
        views: &CcViews,
        window: &str,
        paths: Option<&[&str]>,
        got: &CcDashboard,
    ) -> serde_json::Value {
        let store = views.store.lock().unwrap();
        let mut dash = match paths {
            Some(p) => cc::collect_for_project(&store, window, p).unwrap(),
            None => cc::collect(&store, window).unwrap(),
        };
        dash.sessions.truncate(cc::MAX_SESSION_ROWS);
        assert!(got.generated_at_unix <= dash.generated_at_unix);
        dash.generated_at_unix = got.generated_at_unix;
        json(&dash)
    }

    #[test]
    fn dashboards_equal_the_direct_computation() {
        let f = fixture();
        let (views, pid) = (&f.views, f.project_id);
        run(async {
            for window in ["7d", "30d", "all"] {
                let got = views.dashboard(Some(window.into())).await.unwrap();
                assert_eq!(json(&got), direct(views, window, None, &got), "{window}");
                let got = views
                    .project_dashboard(pid, Some(window.into()))
                    .await
                    .unwrap();
                assert_eq!(
                    json(&got),
                    direct(views, window, Some(&["/home/me/work/widget"]), &got),
                    "project {window}"
                );
            }
            // The default window is 30d.
            let got = views.dashboard(None).await.unwrap();
            assert_eq!(json(&got), direct(views, "30d", None, &got));
            // "all" really sees the seeded session, so the equality is not vacuous.
            let all = views.dashboard(Some("all".into())).await.unwrap();
            assert_eq!(all.sessions.len(), 1);
        });
    }

    #[test]
    fn an_unchanged_stamp_is_served_from_the_cache() {
        let f = fixture();
        let (views, pid) = (&f.views, f.project_id);
        run(async {
            views.dashboard(Some("all".into())).await.unwrap();
            views
                .project_dashboard(pid, Some("all".into()))
                .await
                .unwrap();
            // Poison the cached entries; a recompute would overwrite them.
            let sessions = |c: &mut (i64, CcDashboard)| c.1.sessions.clear();
            sessions(views.cc_cache.lock().unwrap().get_mut("all").unwrap());
            sessions(
                views
                    .project_cc_cache
                    .lock()
                    .unwrap()
                    .get_mut(&(pid, "all".to_string()))
                    .unwrap(),
            );
            let hit = views.dashboard(Some("all".into())).await.unwrap();
            assert!(hit.sessions.is_empty(), "second call recomputed");
            let hit = views
                .project_dashboard(pid, Some("all".into()))
                .await
                .unwrap();
            assert!(hit.sessions.is_empty(), "second project call recomputed");
            // A moved stamp recomputes.
            views.cc_cache.lock().unwrap().get_mut("all").unwrap().0 -= 1;
            let fresh = views.dashboard(Some("all".into())).await.unwrap();
            assert_eq!(fresh.sessions.len(), 1);
        });
    }

    #[test]
    fn an_entry_cut_off_before_utc_midnight_is_recomputed() {
        let f = fixture();
        let (views, pid) = (&f.views, f.project_id);
        run(async {
            let mut dash = views.dashboard(Some("all".into())).await.unwrap();
            let stamp = views.store.lock().unwrap().cc_stamp().unwrap();
            // What a 7d call made yesterday left behind, with the stamp unmoved.
            let key = cache_key("7d", None, unix_secs() - 86_400);
            dash.window = "yesterday".into();
            views
                .cc_cache
                .lock()
                .unwrap()
                .insert(key.clone(), (stamp, dash.clone()));
            views
                .project_cc_cache
                .lock()
                .unwrap()
                .insert((pid, key), (stamp, dash));
            let got = views.dashboard(Some("7d".into())).await.unwrap();
            assert_eq!(got.window, "7d");
            let got = views
                .project_dashboard(pid, Some("7d".into()))
                .await
                .unwrap();
            assert_eq!(got.window, "7d", "project");
        });
    }

    #[test]
    fn an_unknown_project_is_not_found() {
        let f = fixture();
        run(async {
            match f
                .views
                .project_dashboard(f.project_id + 1000, Some("30d".into()))
                .await
            {
                Err(CcViewError::Core(Error::NotFound(_))) => {}
                other => panic!("expected not_found, got {other:?}"),
            }
        });
    }

    #[test]
    fn an_unknown_session_is_not_found_and_unassigning_nothing_is_too() {
        let f = fixture();
        run(async {
            assert!(matches!(
                f.views.session("nope").await,
                Err(Error::NotFound(m)) if m == "no ingested session nope"
            ));
            assert!(matches!(
                f.views.session_graph("nope", None).await,
                Err(Error::NotFound(_))
            ));
            assert!(matches!(
                f.views.assign("big", None, None).await,
                Err(Error::NotFound(m)) if m == "no matching assignment"
            ));
        });
    }
}
