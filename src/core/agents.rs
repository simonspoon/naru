//! Claude Code agents surface: list the live sessions running under a
//! project's folder and start new background ones, by shelling out to the
//! `claude` CLI (like the CLI's git calls and usage.rs's curl — no new
//! protocol dependency). This module reads/spawns EXTERNAL state only; nothing
//! here touches the mesa store. Errors are concise strings the API maps to
//! `unavailable` (the claude CLI missing or misbehaving is an upstream
//! problem, like a dead usage endpoint).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::core::cc;
use crate::core::config;
use crate::core::runner;
use crate::core::types::{
    AgentChild, AgentChildKind, AgentChildState, AgentSession, AgentStep, AgentWatch,
    AgentWatchKind, AgentWatchRow,
};

/// The `claude` binary to drive; `MESA_CLAUDE_BIN` overrides it for tests
/// (pointing at a stub), mirroring `MESA_CC_*` in cc.rs/usage.rs. Public so
/// the API's attach bridge spawns the same binary.
///
/// Used directly by everything that is **not** a spawn template — listing
/// sessions, `claude stop`, the job lookup, the attach bridge and the terminal
/// pane. On the spawn path it is a **test seam, not a user lever** (mesa task
/// 1141): [`spawn_for`] substitutes it for the leading `claude` of a
/// **built-in default** template only ([`with_default_bin`]), so the check
/// scripts' stub binary keeps working, while a template the user configured
/// runs exactly as written, byte for byte. A user who wants a different binary
/// edits the line in Settings.
pub fn claude_bin() -> String {
    crate::core::env::var("CLAUDE_BIN").unwrap_or_else(|| "claude".to_string())
}

/// Lists live Claude Code sessions started under `dir`. Filtered here in
/// Rust against `list_all()`'s parsed `cwd` field, rather than trusting
/// `claude agents --json --cwd <dir>`'s own matching: live QA on mesa task
/// 310 found a real session whose cwd exactly equaled `dir` missing from the
/// `--cwd`-filtered output while still present unfiltered (mesa task 313).
/// A follow-up sweep (exact/prefix/trailing-slash/symlinked/worktree paths)
/// couldn't reproduce the discrepancy against the installed CLI, so the
/// exact trigger is uncharacterized — deterministic client-side filtering
/// sidesteps trusting that black box at all, and is unit-testable without a
/// claude binary. Interactive sessions are included; only ones with a short
/// `id` (background) are attachable.
pub fn list_under(dir: &str) -> Result<Vec<AgentSession>, String> {
    Ok(list_all()?
        .into_iter()
        .filter(|s| is_under(&s.cwd, dir))
        .collect())
}

/// True if `cwd` is `dir` itself or a path strictly inside it — boundary-safe
/// (`/tmp/mesa-31` must not match `/tmp/mesa-313`), unlike a plain
/// `str::starts_with`.
pub fn is_under(cwd: &str, dir: &str) -> bool {
    let cwd = cwd.trim_end_matches('/');
    let dir = dir.trim_end_matches('/');
    cwd == dir
        || cwd
            .strip_prefix(dir)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// Lists every live Claude Code session on the machine, with no folder
/// filter — backs the global Agents sidebar, which shows sessions across
/// every project at once instead of one project's folder.
pub fn list_all() -> Result<Vec<AgentSession>, String> {
    list_sessions(&claude_bin())
}

/// The Agents panel's list (naru task 1829): `claude agents` rows plus the
/// `naru run` jobs as `runner` rows, a claude row for a run's own session
/// dropped. Only the panel routes call this; the watchers and the close guard
/// keep [`list_all`], so a run is never a busy session or a close blocker.
pub fn list_panel() -> Result<Vec<AgentSession>, String> {
    list_panel_with(&claude_bin(), None)
}

/// [`list_panel`] narrowed to the sessions under `dir`.
pub fn list_panel_under(dir: &str) -> Result<Vec<AgentSession>, String> {
    list_panel_with(&claude_bin(), Some(dir))
}

fn list_panel_with(bin: &str, dir: Option<&str>) -> Result<Vec<AgentSession>, String> {
    let bg = claude_rows(bin)?;
    let jobs = runner::panel_jobs();
    let runs = jobs
        .iter()
        .map(|(job, alive)| runner_row(job, *alive))
        .collect();
    let mut sessions = merge_runs(bg, runs);
    if let Some(dir) = dir {
        sessions.retain(|s| is_under(&s.cwd, dir));
    }
    let pending = enrich_pulse(&mut sessions);
    enrich_liveness(&mut sessions, &pending);
    // The transcript names the model once it has an assistant turn; until then
    // (or when it is gone) the run's own `--model` stands.
    for s in sessions.iter_mut().filter(|s| s.model.is_none()) {
        if let Some((job, _)) = jobs
            .iter()
            .find(|(j, _)| s.run_id.as_deref() == Some(&j.job_id))
        {
            s.model = Some(job.model.clone());
        }
    }
    Ok(sessions)
}

/// One run as a panel row. `id` stays `None`: it is the "attachable via
/// `claude attach` / `claude stop`" marker, true only for `--bg` jobs.
fn runner_row(job: &runner::Job, alive: bool) -> AgentSession {
    use runner::RunStatus::*;
    let (status, state) = match job.status {
        Running => (Some("busy"), "working"),
        Idle => (Some("idle"), "done"),
        Finished => (None, "done"),
        Failed => (None, "done"),
        Stopped => (None, "done"),
    };
    AgentSession {
        pid: if alive { job.claude_pid } else { None },
        id: None,
        cwd: job.cwd.clone(),
        kind: "runner".to_string(),
        started_at: job.started_at * 1000,
        session_id: job.session_id.clone(),
        name: Some(job.name.clone()),
        status: status.map(str::to_string),
        state: Some(state.to_string()),
        waiting_for: None,
        live_shells: 0,
        live_subagents: 0,
        last_response: None,
        context_tokens: None,
        model: Some(job.model.clone()),
        children: vec![],
        activity: None,
        activity_since: None,
        recent_steps: vec![],
        task_id: None,
        task_name: None,
        run_id: Some(job.job_id.clone()),
        stalled: false,
    }
}

/// `bg` minus any row whose session a runner row already names (`claude
/// agents` lists a run's own `claude -p` session as `interactive`), then the
/// runner rows.
fn merge_runs(bg: Vec<AgentSession>, runs: Vec<AgentSession>) -> Vec<AgentSession> {
    let mut merged: Vec<AgentSession> = bg
        .into_iter()
        .filter(|s| !runs.iter().any(|r| r.session_id == s.session_id))
        .collect();
    merged.extend(runs);
    merged
}

/// `claude agents --json`, parsed, not yet enriched.
fn claude_rows(bin: &str) -> Result<Vec<AgentSession>, String> {
    let out = Command::new(bin)
        .args(["agents", "--json"])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("failed to run claude: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "claude agents failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    parse_sessions(&out.stdout)
}

fn list_sessions(bin: &str) -> Result<Vec<AgentSession>, String> {
    let mut sessions = claude_rows(bin)?;
    // Enrichment is a separate step from parsing, and happens here rather than
    // in `list_under` so a project-scoped read costs the same one `ps` as the
    // global one — and so both surfaces (and the `agents_cache` TTL in
    // `src/api.rs`, which caches whatever this returns) see the same numbers.
    // Pulse first: it yields each session's pending `Bash` calls, which
    // liveness needs to name the live shells (mesa task 1484).
    let pending = enrich_pulse(&mut sessions);
    enrich_liveness(&mut sessions, &pending);
    Ok(sessions)
}

/// Kept pure (bytes in, sessions out) so the payload contract is unit-testable
/// without a claude binary, like usage.rs's `parse`.
fn parse_sessions(bytes: &[u8]) -> Result<Vec<AgentSession>, String> {
    serde_json::from_slice(bytes).map_err(|e| format!("unexpected claude agents payload: {e}"))
}

/// Programs a Claude Code Bash tool call runs as, by basename of `comm`.
///
/// An **allowlist**, deliberately not an "any child" rule: every working
/// session also carries a `caffeinate` child, which is not work. Claude Code
/// spawns one `/bin/zsh -c 'source …/shell-snapshots/… && eval …'` child per
/// Bash invocation — it is not a persistent shell — so a live shell child *is*
/// a Bash call in flight.
const SHELL_COMMS: [&str; 4] = ["zsh", "bash", "sh", "dash"];

/// One row of the process table.
struct ProcRow {
    pid: i64,
    ppid: i64,
    /// `ps`'s `etime` column in seconds — how long the process has been
    /// running. `None` for a row whose column did not parse; a child is still
    /// listed then, simply without a start time.
    elapsed_secs: Option<i64>,
    /// The program, as `ps -o comm=` reports it. macOS truncates this column
    /// to 16 characters once it is not the last one, which is why only its
    /// basename is ever read (`/bin/zsh` survives that cut intact).
    comm: String,
    /// The full command line (`ps -o args=`) — what a shell child's card is
    /// named by, since every Bash call runs the same `comm`.
    args: String,
}

/// Fills in the mesa-derived liveness fields on a parsed session list: the
/// two counts, and the list of children behind them (mesa task 1277).
///
/// **Fails open in every direction**: no `ps`, no projects dir, an unreadable
/// folder or an unparseable row all leave the counts at `0` and the list
/// empty. This is a best-effort liveness probe hanging off the agents
/// endpoints and the queue watcher — it must never turn either into an error
/// or park a watcher.
///
/// The counts are derived from the same walk that builds the list, so the
/// badge and the cards can never disagree — but they keep their exact
/// meanings: `live_subagents` counts only the **running** ones, while the
/// list also carries a finished subagent still inside the freshness window.
fn enrich_liveness(sessions: &mut [AgentSession], pending: &[Vec<cc::PendingBash>]) {
    if sessions.is_empty() {
        return;
    }
    let table = read_proc_table();
    let root = cc::projects_dir();
    let now = SystemTime::now();
    for (i, session) in sessions.iter_mut().enumerate() {
        let mut shells = match session.pid {
            Some(pid) => shell_children(pid, &table, now),
            None => Vec::new(),
        };
        // The shell count and the session's start decide which subagents are
        // still alive ([`delegate_alive`]), so shells are read first.
        let live = SessionLiveness::of(session, shells.len() as u32);
        let mut children = match root.as_deref() {
            Some(root) => subagent_children(root, &session.session_id, now, Some(&live)),
            None => Vec::new(),
        };
        session.live_subagents = children
            .iter()
            .filter(|child| child.state == AgentChildState::Running)
            .count() as u32;
        if !shells.is_empty() {
            // A shell may belong to the session or to a running subagent, so
            // both pools of pending calls are merged by dispatch time.
            let own = pending.get(i).cloned().unwrap_or_default();
            let subs = match root.as_deref() {
                Some(root) => subagent_pending(root, &session.session_id, now, Some(&live)),
                None => Vec::new(),
            };
            pair_shells(&mut shells, &pool_pending(own, subs));
        }
        session.live_shells = shells.len() as u32;
        children.extend(shells);
        session.children = children;
    }
}

/// Fills in the two mesa-derived pulse fields — what the session last said
/// and how much context it is holding — from each session's transcript
/// (task 869).
///
/// A sibling of [`enrich_liveness`] rather than part of it: the counts come
/// from `ps` and directory mtimes, these come from reading a file's tail, and
/// both are best-effort probes that must **fail open**. A session with no
/// transcript (never started, or a transcript Claude Code has removed) simply
/// keeps its `None`s — [`cc::session_pulse`] returns no error to swallow.
///
/// Runs on the same list, at the same place, for the same reason
/// [`enrich_liveness`] does: so `list_all` and `list_under` and the
/// `agents_cache` TTL in `src/api.rs` all see one set of numbers.
///
/// Returns each session's pending `Bash` calls (same order as `sessions`),
/// the input [`pair_shells`] names a live shell from.
fn enrich_pulse(sessions: &mut [AgentSession]) -> Vec<Vec<cc::PendingBash>> {
    sessions
        .iter_mut()
        .map(|session| {
            let pulse = cc::session_pulse(&session.session_id);
            session.last_response = pulse.last_response;
            session.context_tokens = pulse.context_tokens;
            session.model = pulse.model;
            // The headline's first choice: the todo in progress, else the
            // newest tool description (mesa task 1484).
            // `activity_since` follows whichever of the two won.
            let (activity, since) = if pulse.todo_active.is_some() {
                (pulse.todo_active, pulse.todo_active_at)
            } else {
                (pulse.tool_doing, pulse.tool_doing_at)
            };
            session.activity_since = activity.as_ref().and(since);
            session.activity = activity;
            session.recent_steps = pulse
                .recent_steps
                .into_iter()
                .map(|s| AgentStep {
                    text: s.text,
                    at: s.at,
                })
                .collect();
            pulse.pending_bash
        })
        .collect()
}

/// Links each session to the task that names it as `owner` (mesa task 1484),
/// for the Agents panel's task chip. A separate step from the `ps`/transcript
/// enrichment because it needs the db, which `list_all` never opens; the API
/// handlers run it under the store lock before caching. Best effort: a
/// session nobody claimed with its own id keeps `None`, and a db error leaves
/// the link off rather than failing the list.
pub fn attach_tasks(sessions: &mut [AgentSession], store: &crate::core::store::Store) {
    for session in sessions.iter_mut() {
        if let Ok(Some(task)) = store.find_task_by_owner(&session.session_id) {
            session.task_id = Some(task.id);
            session.task_name = Some(task.name);
        }
    }
}

/// Names the live shells from the `Bash` calls the transcript has dispatched
/// and not yet answered (mesa task 1484). A `ps` row carries only Claude
/// Code's `zsh -c 'source …snapshot && eval …'` wrapper, while the transcript
/// holds the real command and its description.
///
/// **Heuristic, best effort:** Claude Code writes the `tool_use` when it
/// dispatches the call and the `tool_result` when it returns, so a running
/// shell is one of the unanswered calls, and the oldest shell belongs to the
/// oldest call. Shells are paired oldest-first (earliest `started_at`; an
/// unknown start sorts last) with the **newest** `shells.len()` pending
/// calls — when more calls are pending than shells (an interrupted call never
/// gets a result) the surplus is the older ones. Fewer calls than shells
/// leaves the newest shells unpaired. `shells` keeps its order; only
/// `description`/`command` are filled in.
fn pair_shells(shells: &mut [AgentChild], pending: &[cc::PendingBash]) {
    let take = shells.len().min(pending.len());
    let calls = &pending[pending.len() - take..];
    let mut order: Vec<usize> = (0..shells.len()).collect();
    order.sort_by(|&a, &b| {
        shells[a]
            .started_at
            .is_none()
            .cmp(&shells[b].started_at.is_none())
            .then_with(|| shells[a].started_at.cmp(&shells[b].started_at))
    });
    for (&idx, call) in order.iter().zip(calls) {
        shells[idx].description.clone_from(&call.description);
        shells[idx].command.clone_from(&call.command);
    }
}

/// The session's own pending `Bash` calls and its running subagents' merged
/// into one list, oldest dispatch first — the order [`pair_shells`] expects.
/// Ordered by the transcript line timestamps; a call with none sorts after
/// every timestamped one, and ties (and untimestamped calls among
/// themselves) keep pool order: the session's own, then subagents by path.
fn pool_pending(
    own: Vec<cc::PendingBash>,
    subagents: Vec<cc::PendingBash>,
) -> Vec<cc::PendingBash> {
    let mut all = own;
    all.extend(subagents);
    all.sort_by_key(|c| c.at.unwrap_or(i64::MAX));
    all
}

/// Pending `Bash` calls of the session's running subagents, in transcript
/// path order — pooled with the session's own by [`pool_pending`].
fn subagent_pending(
    root: &Path,
    session_id: &str,
    now: SystemTime,
    live: Option<&SessionLiveness>,
) -> Vec<cc::PendingBash> {
    let mut paths: Vec<_> = subagent_transcripts(root, session_id, now, DELEGATE_TOOL_CALL_SECS)
        .into_iter()
        .filter(|(path, age)| delegate_alive(live, path, now, *age, last_record(path).as_ref()))
        .map(|(path, _)| path)
        .collect();
    paths.sort();
    paths
        .iter()
        .flat_map(|path| cc::subagent_pulse(path).pending_bash)
        .collect()
}

/// One `ps -A` for the whole session list, not one call per pid. An absent or
/// failing `ps` (or a Windows box, which has none) yields an empty table, and
/// therefore zero shells everywhere.
fn read_proc_table() -> Vec<ProcRow> {
    let out = Command::new("ps")
        .args(["-A", "-o", "pid=,ppid=,etime=,comm=,args="])
        .stdin(Stdio::null())
        .output();
    match out {
        Ok(out) if out.status.success() => parse_proc_table(&String::from_utf8_lossy(&out.stdout)),
        _ => Vec::new(),
    }
}

/// Pure half of [`read_proc_table`]: `pid ppid etime comm args…` per line,
/// unparseable lines skipped.
///
/// Fields are taken off the **front** one at a time rather than by splitting
/// the whole line, because `args` is the rest of it verbatim — spaces and
/// all — and `ps` right-aligns the columns before it (`"  501     1 …"`), so
/// every leading run of whitespace has to be stepped over rather than read as
/// an empty field. Getting that wrong silently drops every padded row, which
/// is most of them, and leaves the probe reporting zero shells on a real
/// machine while a single-spaced test fixture passes.
///
/// `comm` is one token here (it was the whole remainder while it was the last
/// column). A `comm` holding a space therefore loses its tail — but only a
/// row whose basename is one of [`SHELL_COMMS`] is ever read, and no shell's
/// path has a space in it.
fn parse_proc_table(stdout: &str) -> Vec<ProcRow> {
    stdout.lines().filter_map(parse_proc_row).collect()
}

fn parse_proc_row(line: &str) -> Option<ProcRow> {
    let (pid, rest) = next_field(line)?;
    let (ppid, rest) = next_field(rest)?;
    let (etime, rest) = next_field(rest)?;
    let (comm, rest) = next_field(rest)?;
    let args = rest.trim();
    Some(ProcRow {
        pid: pid.parse().ok()?,
        ppid: ppid.parse().ok()?,
        elapsed_secs: parse_etime(etime),
        comm: comm.to_string(),
        // A kernel thread has no argv at all; then the program is all there
        // is to say about it.
        args: if args.is_empty() { comm } else { args }.to_string(),
    })
}

/// The next whitespace-delimited token and the untouched remainder after it.
fn next_field(s: &str) -> Option<(&str, &str)> {
    let s = s.trim_start();
    let end = s.find(char::is_whitespace).unwrap_or(s.len());
    (end > 0).then(|| s.split_at(end))
}

/// `ps`'s `etime` — `MM:SS`, `HH:MM:SS` or `DD-HH:MM:SS` — as seconds.
/// `None` for anything else, including the `-` some systems print for a
/// process whose start time they cannot report.
fn parse_etime(etime: &str) -> Option<i64> {
    let (days, clock) = match etime.split_once('-') {
        Some((days, clock)) => (days.parse::<i64>().ok()?, clock),
        None => (0, etime),
    };
    let fields: Vec<&str> = clock.split(':').collect();
    if fields.len() < 2 || fields.len() > 3 {
        return None;
    }
    let mut secs = 0i64;
    for field in fields {
        secs = secs * 60 + field.parse::<i64>().ok()?;
    }
    Some(days * 86_400 + secs)
}

/// Direct children of `pid` whose command is one of [`SHELL_COMMS`], compared
/// by **basename** (`ps` reports `/bin/zsh` on macOS, `zsh` on Linux) — one
/// card each.
///
/// Every row here is `Running` by construction: Claude Code spawns one shell
/// per Bash call and it leaves the process table the moment the call returns,
/// so a finished one is simply not in `table`.
fn shell_children(pid: i64, table: &[ProcRow], now: SystemTime) -> Vec<AgentChild> {
    table
        .iter()
        .filter(|row| {
            row.ppid == pid && row.pid != pid && SHELL_COMMS.contains(&basename(&row.comm))
        })
        .map(|row| AgentChild {
            // A `ps` row is all there is of a shell child, and it holds
            // nothing that names a transcript — so there is nothing to open a
            // pane on but the command line already in `name`.
            id: None,
            kind: AgentChildKind::Shell,
            // Capped and stripped of control characters like every other
            // string mesa lifts out of something it does not own: this is a
            // command line someone wrote, rendered on a poll.
            name: cc::sanitize_capped(&row.args).unwrap_or_else(|| row.comm.clone()),
            // A Bash call in flight has returned nothing yet.
            detail: None,
            // Filled in by `pair_shells` when the transcript names the call.
            description: None,
            command: None,
            started_at: row.elapsed_secs.and_then(|secs| started_ago(now, secs)),
            context_tokens: None,
            // A shell has no transcript, so nothing names a model here.
            model: None,
            state: AgentChildState::Running,
        })
        .collect()
}

/// `now` minus `elapsed` seconds, as mesa's own stored timestamp text — so a
/// start time derived from `ps` reads exactly like one lifted off a
/// transcript, and the page parses both the same way.
fn started_ago(now: SystemTime, elapsed: i64) -> Option<String> {
    let epoch = now.duration_since(UNIX_EPOCH).ok()?.as_secs() as i64;
    Some(cc::fmt_store_ts(epoch - elapsed))
}

fn basename(comm: &str) -> &str {
    comm.rsplit('/').next().unwrap_or(comm)
}

/// Subagent transcripts for `session_id` touched within [`cc::ACTIVE_SECS`],
/// plus any older one still waiting on a tool call ([`delegate_running`], mesa
/// task 1612): a subagent inside one long Bash call writes nothing, and must
/// neither vanish from the panel nor leave its shell to be paired with the
/// parent's own call.
///
/// Subagents run in-process, so there is no child to count; each one writes
/// `<projects_dir>/<slug>/<session_id>/subagents/agent-*.jsonl`, and a recent
/// mtime on one of those is the liveness signal — unless its last line shows
/// the subagent already ended its turn ([`subagent_finished`]), since a
/// supervisor closes its task seconds after reading the final report. The
/// project slug is unknown
/// here, so every slug directory is checked for the session — the same
/// glob-by-session-id shape `cc.rs` uses.
///
/// With a session's `live` facts an orphaned or dead subagent
/// ([`delegate_alive`]) is still listed while inside the window, but as
/// `Finished`, so it counts toward neither badge nor pairing pool.
fn subagent_children(
    root: &Path,
    session_id: &str,
    now: SystemTime,
    live: Option<&SessionLiveness>,
) -> Vec<AgentChild> {
    subagent_transcripts(root, session_id, now, DELEGATE_TOOL_CALL_SECS)
        .into_iter()
        .filter_map(|(path, age)| {
            let alive = delegate_alive(live, &path, now, age, last_record(&path).as_ref());
            (age <= cc::ACTIVE_SECS || alive).then(|| {
                let mut child = subagent_child(&path);
                if !alive {
                    child.state = AgentChildState::Finished;
                }
                child
            })
        })
        .collect()
}

/// Every `subagents/*.jsonl` of `session_id`, under any project slug, whose
/// mtime is at most `max_age` seconds old, with that age — the walk
/// [`subagent_children`] and [`running_subagents`] share. An mtime in the
/// future (clock skew) is as live as it gets, age 0.
fn subagent_transcripts(
    root: &Path,
    session_id: &str,
    now: SystemTime,
    max_age: i64,
) -> Vec<(std::path::PathBuf, i64)> {
    subagent_files(root, session_id)
        .into_iter()
        .filter_map(|(path, mtime)| {
            let age = match now.duration_since(mtime) {
                Ok(age) => age.as_secs() as i64,
                Err(_) => 0,
            };
            (age <= max_age).then_some((path, age))
        })
        .collect()
}

/// Every `subagents/*.jsonl` of `session_id`, under any project slug, with its
/// mtime — no age filter. A file with no readable mtime is left out.
fn subagent_files(root: &Path, session_id: &str) -> Vec<(std::path::PathBuf, SystemTime)> {
    let mut out = Vec::new();
    let Ok(slugs) = std::fs::read_dir(root) else {
        return out;
    };
    for slug in slugs.flatten() {
        let dir = slug.path().join(session_id).join("subagents");
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("jsonl") {
                continue;
            }
            if let Ok(mtime) = entry.metadata().and_then(|m| m.modified()) {
                out.push((path, mtime));
            }
        }
    }
    out
}

/// One subagent transcript as a child card.
fn subagent_child(path: &Path) -> AgentChild {
    let pulse = cc::subagent_pulse(path);
    AgentChild {
        // The transcript's file stem — free here, since this walk
        // already holds the path — and the id
        // `cc::subagent_chat` reads the run back by (mesa task 1278).
        id: path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .map(|stem| stem.to_string()),
        kind: AgentChildKind::Subagent,
        name: subagent_name(path),
        detail: pulse.detail,
        started_at: pulse.started_at,
        context_tokens: pulse.context_tokens,
        model: pulse.model,
        description: meta_description(path),
        command: None,
        state: if subagent_finished(path) {
            AgentChildState::Finished
        } else {
            AgentChildState::Running
        },
    }
}

/// What a subagent run calls itself: the `agentType` of the `.meta.json`
/// sidecar Claude Code writes beside every `agent-<hash>.jsonl`. A missing,
/// unreadable or unparseable sidecar falls back to the file stem, so a run is
/// never listed nameless — the sidecar is another program's file and mesa
/// must not need it to be there.
fn subagent_name(path: &Path) -> String {
    meta_agent_type(path).unwrap_or_else(|| {
        path.file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or("subagent")
            .to_string()
    })
}

/// The `description` the same sidecar carries: what the parent asked this run
/// to do, in the parent's own words (mesa task 1484).
fn meta_description(path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(path.with_extension("meta.json")).ok()?;
    let meta: serde_json::Value = serde_json::from_str(&text).ok()?;
    cc::sanitize_capped(meta.get("description")?.as_str()?)
}

fn meta_agent_type(path: &Path) -> Option<String> {
    // `agent-<hash>.jsonl` -> `agent-<hash>.meta.json`.
    let text = std::fs::read_to_string(path.with_extension("meta.json")).ok()?;
    let meta: serde_json::Value = serde_json::from_str(&text).ok()?;
    cc::sanitize_capped(meta.get("agentType")?.as_str()?)
}

/// True iff a subagent transcript's last non-empty line is an `assistant`
/// message with `stop_reason: "end_turn"` — the subagent has handed back its
/// report, however recent its mtime. Only the file's tail is read. Anything
/// else (unreadable, unparseable, a `tool_use` stop, a user line) is `false`,
/// so an uncertain file still counts as live.
fn subagent_finished(path: &Path) -> bool {
    last_record(path).is_some_and(|v| stop_reason(&v) == Some("end_turn"))
}

/// A transcript's last non-empty line, parsed — only the file's tail is read.
/// `None` for anything unreadable or unparseable.
fn last_record(path: &Path) -> Option<serde_json::Value> {
    use std::io::{Read, Seek, SeekFrom};
    const TAIL: u64 = 64 * 1024;
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    f.seek(SeekFrom::Start(len.saturating_sub(TAIL))).ok()?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf).ok()?;
    let text = String::from_utf8_lossy(&buf);
    let last = text.lines().rev().find(|l| !l.trim().is_empty())?;
    serde_json::from_str(last).ok()
}

/// An `assistant` record's `stop_reason`; `None` for any other record.
fn stop_reason(v: &serde_json::Value) -> Option<&str> {
    (v["type"] == "assistant")
        .then(|| v["message"]["stop_reason"].as_str())
        .flatten()
}

/// What was still running under a session when a task close was asked for
/// (mesa task 1515) — the caller's own shell and subagent already excluded.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct CloseBlockers {
    /// `(pid, command line)` per live shell child.
    pub shells: Vec<(i64, String)>,
    /// `(transcript id, agent type, description)` per running subagent.
    pub subagents: Vec<(String, String, String)>,
}

impl CloseBlockers {
    pub fn is_empty(&self) -> bool {
        self.shells.is_empty() && self.subagents.is_empty()
    }

    /// `"<n> shell(s), <n> subagent(s)"` — the log's `still_running` value.
    pub fn summary(&self) -> String {
        format!(
            "{} shell(s), {} subagent(s)",
            self.shells.len(),
            self.subagents.len()
        )
    }

    /// The refusal text: one blocking item per line, then the way out.
    pub fn refusal_message(&self) -> String {
        let mut lines = vec![
            "this session's own work is still running; closing the task now would cut it off:"
                .to_string(),
        ];
        for (id, kind, description) in &self.subagents {
            // TaskStop takes the bare id, without the transcript's `agent-`.
            let id = id.strip_prefix("agent-").unwrap_or(id);
            lines.push(format!(
                "  subagent {id} ({kind}): {description} - stop it with TaskStop {id} or wait for its report"
            ));
        }
        for (pid, command) in &self.shells {
            let command: String = command.chars().take(120).collect();
            lines.push(format!(
                "  shell pid {pid}: {command} - stop it with KillShell / kill {pid}"
            ));
        }
        lines.push(
            "wait for each to finish (or stop it as shown), then re-run this close; \
             or pass --force \"<reason>\" to close anyway"
                .to_string(),
        );
        lines.join("\n")
    }
}

/// `start` and every ancestor of it, by walking parent pids through `table`.
fn ancestor_pids(table: &[ProcRow], start: i64) -> Vec<i64> {
    let mut out = vec![start];
    let mut cur = start;
    // Bounded, so a cyclic table can never loop.
    for _ in 0..64 {
        match table.iter().find(|row| row.pid == cur) {
            Some(row) if row.ppid > 0 && !out.contains(&row.ppid) => {
                out.push(row.ppid);
                cur = row.ppid;
            }
            _ => break,
        }
    }
    out
}

/// Shell children of the session `pid` that are real blockers: every live
/// shell except the ones on `caller`'s own ancestry — the `zsh -c` running the
/// `naru task update` that asked is the caller itself, not work to wait for.
fn blocking_shells(pid: i64, table: &[ProcRow], caller: &[i64]) -> Vec<(i64, String)> {
    table
        .iter()
        .filter(|row| {
            row.ppid == pid
                && row.pid != pid
                && SHELL_COMMS.contains(&basename(&row.comm))
                && !caller.contains(&row.pid)
        })
        .map(|row| {
            (
                row.pid,
                cc::sanitize_capped(&shell_display(&row.args)).unwrap_or_else(|| row.comm.clone()),
            )
        })
        .collect()
}

/// The command a live shell is running. Claude Code wraps every Bash call as
/// `zsh -c source …/shell-snapshots/… && eval '<command>' < /dev/null && …`;
/// for that wrapper this is what follows `eval ` (one simple quoted word
/// unquoted), best effort. Any other `args` come back as they are. Capped at
/// 120 characters.
fn shell_display(args: &str) -> String {
    let shown = args
        .contains("shell-snapshots/")
        .then(|| args.split_once(" eval ").map(|(_, rest)| rest.trim_start()))
        .flatten()
        .map(|rest| match rest.chars().next() {
            Some(q @ ('\'' | '"')) => match rest[1..].find(q) {
                Some(end) => &rest[1..1 + end],
                None => &rest[1..],
            },
            _ => rest,
        })
        .unwrap_or(args);
    shown.chars().take(120).collect()
}

/// True iff `word` is one of the alphanumeric words of `text`.
fn has_word(text: &str, word: &str) -> bool {
    text.split(|c: char| !c.is_alphanumeric())
        .any(|w| w == word)
}

/// True iff a subagent transcript's last record is a dispatched `Bash` call
/// that is this very close — `task update`, the id `task_id` being closed and
/// `done`, the last two as whole words — so the subagent is itself running the
/// close that is asking. A sibling updating some other task is still work.
fn is_closing_subagent(last: &serde_json::Value, task_id: i64) -> bool {
    let id = task_id.to_string();
    last["type"] == "assistant"
        && last["message"]["content"].as_array().is_some_and(|blocks| {
            blocks.iter().any(|b| {
                b["type"] == "tool_use"
                    && b["name"] == "Bash"
                    && b["input"]["command"].as_str().is_some_and(|c| {
                        c.contains("task update") && has_word(c, &id) && has_word(c, "done")
                    })
            })
        })
}

/// What `session_id` still has running, for the close guard of `naru task
/// update --status done` (mesa task 1515). **Fails open**: a probe error, no
/// matching row answers `None`, which allows the close, and so does a probe
/// that has not answered within [`CLOSE_PROBE_TIMEOUT`] (one stderr line). A
/// row without a pid still has its subagents judged; only the shell half needs
/// the pid. The running shells and subagents the caller itself accounts for
/// are left out ([`ancestor_pids`], [`is_closing_subagent`]).
pub fn close_blockers(session_id: &str, task_id: i64) -> Option<CloseBlockers> {
    let (tx, rx) = std::sync::mpsc::channel();
    let session_id = session_id.to_string();
    std::thread::spawn(move || {
        let _ = tx.send(probe_close_blockers(&session_id, task_id));
    });
    match rx.recv_timeout(CLOSE_PROBE_TIMEOUT) {
        Ok(found) => found,
        Err(_) => {
            eprintln!("task close guard: the running-work probe timed out; closing anyway");
            None
        }
    }
}

/// How long the close guard waits on `claude agents` and `ps` before failing open.
const CLOSE_PROBE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

fn probe_close_blockers(session_id: &str, task_id: i64) -> Option<CloseBlockers> {
    let sessions = list_all().ok()?;
    let session = sessions.iter().find(|s| s.session_id == session_id)?;
    let mut blockers = CloseBlockers::default();
    if let Some(pid) = session.pid {
        let table = read_proc_table();
        let caller = ancestor_pids(&table, std::process::id() as i64);
        blockers.shells = blocking_shells(pid, &table, &caller);
    }
    let root = cc::projects_dir();
    for child in &session.children {
        if child.kind != AgentChildKind::Subagent || child.state != AgentChildState::Running {
            continue;
        }
        let Some(id) = child.id.clone() else { continue };
        let closing = root.as_deref().is_some_and(|root| {
            subagent_transcripts(root, session_id, SystemTime::now(), cc::ACTIVE_SECS)
                .iter()
                .any(|(path, _)| {
                    path.file_stem().and_then(|s| s.to_str()) == Some(id.as_str())
                        && last_record(path).is_some_and(|v| is_closing_subagent(&v, task_id))
                })
        });
        if !closing {
            blockers.subagents.push((
                id,
                child.name.clone(),
                child.description.clone().unwrap_or_default(),
            ));
        }
    }
    Some(blockers)
}

/// Resolves the script to run for one spawn `action` (`config::TODO_WATCHER`
/// or `INBOX_WATCHER`): the user's `~/.mesa/config.json` hook
/// if it configures that action, else the built-in default. Both go through
/// the same resolver, so a missing config file yields exactly the command
/// line mesa hardcoded before the file existed.
///
/// The one thing the two paths do not share is the `MESA_CLAUDE_BIN` seam:
/// only a **default** template has its leading `claude` swapped for
/// [`claude_bin`] ([`with_default_bin`]). mesa wrote that program name itself,
/// so it may stand in for it; a configured template is the user's text and is
/// run as written — the env var must never be where a hook's binary silently
/// comes from (mesa task 1141).
fn spawn_for(
    action: &str,
    id: Option<i64>,
    name: Option<&str>,
    prompt: Option<&str>,
    model: Option<&str>,
    prompts: &config::Prompts,
) -> Result<String, String> {
    spawn_for_vars(
        action,
        &config::Vars {
            id,
            name,
            prompt,
            model,
            prompts: Some(prompts),
            ..Default::default()
        },
    )
}

/// [`spawn_for`] with the whole [`config::Vars`] in hand — the one body both
/// the ordinary spawns and the workflow prompt node resolve through.
fn spawn_for_vars(action: &str, vars: &config::Vars) -> Result<String, String> {
    let configured = config::command_for(action)?;
    let template = match &configured {
        Some(t) => t.as_str(),
        None => config::default_command(action)
            .ok_or_else(|| format!("no default command for {action}"))?,
    };
    let script = config::resolve(action, template, vars)?;
    Ok(if configured.is_none() {
        with_default_bin(script, &claude_bin())
    } else {
        script
    })
}

/// The `MESA_CLAUDE_BIN` test seam for a **built-in default** template: the
/// `claude` word every default starts with (or, in a multi-line default,
/// that starts a line) becomes `bin`, single-quoted so a
/// path with a space or a `'` in it is still one word. Every default names
/// `claude` first, so any other first word is left alone — this only ever
/// rewrites what mesa itself wrote.
fn with_default_bin(script: String, bin: &str) -> String {
    let quoted = format!("'{}'", bin.replace('\'', "'\\''"));
    script
        .split('\n')
        .map(|line| match line.strip_prefix("claude") {
            Some(rest) if rest.is_empty() || rest.starts_with(char::is_whitespace) => {
                format!("{quoted}{rest}")
            }
            _ => line.to_string(),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Starts a detached background session in `dir` and returns its short job id,
/// running the script [`spawn_for`] resolves for `action` — by default
/// `claude --bg …`, or whatever `~/.mesa/config.json` puts there.
///
/// `id`/`name` (the watchers), `prompt` (the Agents surface) and `model` (the
/// queue-watcher's routed model, naru task 2683) are the values
/// that action's placeholders may use; what the command *does* with them —
/// which slash command, whether to name the session at all — belongs to the
/// template, not to this function.
///
/// The id is `None` when the command exits 0 without printing a
/// `backgrounded · <id>` receipt: a replacement command is not obliged to
/// speak `claude`'s receipt format, and the session it started is real either
/// way (the Agents sidebar discovers it through `claude agents --json`). Only
/// a nonzero exit is an error. Without an id, mesa can't pre-open an attach
/// pane for that session — the one thing the receipt buys.
///
/// **Stub authors:** `Command::output()` below waits for stdout/stderr EOF,
/// not for the child to exit — so a stub `claude` whose `--bg` branch leaves
/// a background process holding the inherited pipes (`sleep 3600 &`, a fake
/// long-lived session) blocks this call for that child's whole lifetime, even
/// though the stub itself returned instantly. That, not any lock or
/// serialization in mesa, is what a slow spawn under stub conditions means
/// (mesa task 468: a 30s stub child → a 30.3s `output()`; measured against
/// the real CLI, `--bg` returns in ~1.0s idle and ~1.0s with a prompt,
/// because it detaches its stdio). Keep stub `--bg` branches fork-free.
pub fn spawn_bg(
    action: &str,
    dir: &str,
    id: Option<i64>,
    name: Option<&str>,
    prompt: Option<&str>,
    model: Option<&str>,
    prompts: &config::Prompts,
) -> Result<Option<String>, String> {
    run_script(&spawn_for(action, id, name, prompt, model, prompts)?, dir)
}

/// What [`capture`] read off a finished process.
pub struct Captured {
    /// Exit code; -1 when a signal ended it.
    pub code: i32,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

/// Runs `cmd` to completion with `stdin` (empty when `None`, always closed
/// after), in a process group of its own, and reads both pipes on threads so
/// a chatty child cannot fill one and wedge. Past `timeout` the whole group is
/// SIGKILLed and the answer is `Err("timed out after Ns")`; a nonzero exit is
/// **data** in [`Captured::code`], and `Err` is only "could not spawn/wait".
pub fn capture(
    cmd: Command,
    stdin: Option<Vec<u8>>,
    timeout: std::time::Duration,
) -> Result<Captured, String> {
    capture_inner(cmd, stdin, timeout, None)
}

/// The most of a [`capture_live`] combined log kept; past it the rest is
/// still read (so the child never blocks) but dropped.
pub const LIVE_LOG_CAP: usize = 64 * 1024;

/// How often [`capture_live`] hands a grown log to its callback.
const LIVE_LOG_EVERY: std::time::Duration = std::time::Duration::from_millis(500);

/// [`capture`], also handing `on_log` the stdout and stderr bytes read so far,
/// interleaved in arrival order and capped at [`LIVE_LOG_CAP`] (past it the
/// log ends `\n[truncated]`): at most every [`LIVE_LOG_EVERY`] while the log
/// grows, and once more with the whole log when the process ends or times out
/// (naru task 2531, a workflow node's live output panel).
pub fn capture_live(
    cmd: Command,
    stdin: Option<Vec<u8>>,
    timeout: std::time::Duration,
    on_log: &mut dyn FnMut(&[u8]),
) -> Result<Captured, String> {
    capture_inner(cmd, stdin, timeout, Some(on_log))
}

/// What [`capture_live`] hands the combined log to.
type OnLog<'a> = &'a mut dyn FnMut(&[u8]);

/// [`capture`] and [`capture_live`]; the combined log is only kept when
/// there is an `on_log` to hand it to.
fn capture_inner(
    mut cmd: Command,
    stdin: Option<Vec<u8>>,
    timeout: std::time::Duration,
    mut on_log: Option<OnLog<'_>>,
) -> Result<Captured, String> {
    use std::io::{Read, Write};
    use std::sync::{Arc, Mutex};

    crate::core::proc::isolate(&mut cmd);
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("failed to start {:?}: {e}", cmd.get_program()))?;
    let pgid = child.id();
    let kill_group = || crate::core::proc::signal_group(i64::from(pgid), "KILL");
    let mut pipe_in = child.stdin.take().expect("stdin was piped");
    std::thread::spawn(move || {
        // A child that exits without reading is not an error.
        let _ = pipe_in.write_all(&stdin.unwrap_or_default());
    });
    // The combined log and whether its cap dropped anything; `None` when
    // nobody reads it.
    let log = on_log
        .is_some()
        .then(|| Arc::new(Mutex::new((Vec::<u8>::new(), false))));
    // Each reader reports through a channel, so a join is a bounded
    // `recv_timeout` rather than a wait on a pipe a stray descendant may hold.
    let drain = |mut pipe: Box<dyn Read + Send>| {
        let (tx, rx) = std::sync::mpsc::channel();
        let log = log.clone();
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let mut chunk = [0u8; 8192];
            loop {
                match pipe.read(&mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        buf.extend_from_slice(&chunk[..n]);
                        if let Some(Ok(mut l)) = log.as_ref().map(|l| l.lock()) {
                            let room = LIVE_LOG_CAP.saturating_sub(l.0.len()).min(n);
                            l.0.extend_from_slice(&chunk[..room]);
                            l.1 |= room < n;
                        }
                    }
                }
            }
            let _ = tx.send(buf);
        });
        rx
    };
    let out = drain(Box::new(child.stdout.take().expect("stdout was piped")));
    let err = drain(Box::new(child.stderr.take().expect("stderr was piped")));
    // Hands `on_log` the log when it grew since the last call (always on
    // `force`, the final one).
    let mut sent = 0usize;
    let mut emit = |force: bool| {
        let (Some(on_log), Some(log)) = (on_log.as_mut(), log.as_ref()) else {
            return;
        };
        let Ok(l) = log.lock() else { return };
        if !force && l.0.len() == sent {
            return;
        }
        sent = l.0.len();
        let mut bytes = l.0.clone();
        let cut = l.1;
        drop(l);
        if cut {
            bytes.extend_from_slice(b"\n[truncated]");
        }
        on_log(&bytes);
    };
    let started = std::time::Instant::now();
    let mut last_sent = started;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() >= timeout => {
                kill_group();
                let _ = child.kill();
                let _ = child.wait();
                emit(true);
                return Err(format!("timed out after {}s", timeout.as_secs()));
            }
            Ok(None) => {
                if last_sent.elapsed() >= LIVE_LOG_EVERY {
                    emit(false);
                    last_sent = std::time::Instant::now();
                }
                std::thread::sleep(std::time::Duration::from_millis(25))
            }
            Err(e) => return Err(format!("failed to wait for the process: {e}")),
        }
    };
    // The leader is gone. Anything it backgrounded (`sleep 1000 &`) still
    // holds the pipes open and would block the readers for its whole life, so
    // the group is killed first; the reads are then bounded anyway, for a
    // descendant that left the group.
    kill_group();
    let grace = std::time::Duration::from_secs(2);
    let captured = Captured {
        code: status.code().unwrap_or(-1),
        stdout: out.recv_timeout(grace).unwrap_or_default(),
        stderr: err.recv_timeout(grace).unwrap_or_default(),
    };
    emit(true);
    Ok(captured)
}

/// The script for a workflow `prompt` node's one `claude -p` call on an
/// Anthropic model (mesa task 1607, naru task 1687): the `workflow-prompt`
/// template resolved through the same [`spawn_for_vars`] every spawn uses, so
/// `{model}`, `{thinking}` (`true`/`false`), `{name}` and `{prompt}` reach it
/// only as shell-quoted values and the `MESA_CLAUDE_BIN` seam applies. The
/// caller runs it (`core::llm`) and reads the result JSON off its stdout.
pub fn workflow_prompt_script(
    name: &str,
    model: &str,
    thinking: bool,
    prompt: &str,
    prompts: &config::Prompts,
) -> Result<String, String> {
    spawn_for_vars(
        config::WORKFLOW_PROMPT,
        &config::Vars {
            name: Some(name),
            prompt: Some(prompt),
            model: Some(model),
            thinking: Some(if thinking { "true" } else { "false" }),
            prompts: Some(prompts),
            ..Default::default()
        },
    )
}

/// The script for one structured-output `claude -p` call (naru task 1690):
/// `live-summary`, `live-dream` and `inbox-watcher` (which also takes the
/// pass's `model`) resolved through the same
/// [`spawn_for_vars`] every spawn uses, so `{id}`, `{name}`, `{prompt}` and
/// `{schema}` reach it only as shell-quoted values and the `MESA_CLAUDE_BIN`
/// seam applies. The caller runs it (`core::llm::complete_structured`) and
/// reads the result JSON's `structured_output` off its stdout. `effort` fills
/// `{effort}` where the template offers it (`kb`, naru task 3081).
#[allow(clippy::too_many_arguments)]
pub fn structured_script(
    action: &str,
    id: Option<i64>,
    name: &str,
    prompt: &str,
    schema: &str,
    model: Option<&str>,
    effort: Option<&str>,
    prompts: &config::Prompts,
) -> Result<String, String> {
    spawn_for_vars(
        action,
        &config::Vars {
            id,
            name: Some(name),
            prompt: Some(prompt),
            schema: Some(schema),
            model,
            effort,
            prompts: Some(prompts),
            ..Default::default()
        },
    )
}

/// The script `naru run __runner` hands to `bash -c` to start the detached
/// `claude -p` for one run (naru task 1686): the `runner` template resolved
/// through the same [`spawn_for_vars`] every spawn uses, so the
/// `MESA_CLAUDE_BIN` seam and the quoting rules apply unchanged. `resume`
/// picks `--resume` over `--session-id` for `{session_flag}`. `action` is the
/// run's template: [`config::RUNNER`], or [`config::LIVE_AGENT`] for a live
/// conversation (naru task 1885) — same vars either way. The caller owns
/// the process — piped stdin/stdout, its own process group — which is why this
/// returns the script rather than running it.
pub fn runner_script(
    action: &str,
    model: &str,
    name: &str,
    session_id: &str,
    resume: bool,
    agent: Option<&str>,
    prompts: &config::Prompts,
) -> Result<String, String> {
    spawn_for_vars(
        action,
        &config::Vars {
            name: Some(name),
            model: Some(model),
            session_flag: Some(if resume { "--resume" } else { "--session-id" }),
            session_id: Some(session_id),
            run_agent: agent,
            prompts: Some(prompts),
            ..Default::default()
        },
    )
}

/// Stops the background session with short job id `job_id`
/// (`claude stop <id>`), the other end of [`spawn_bg`]'s receipt.
///
/// Deliberately **not** a config template: a template chooses which program
/// starts a session and what it is told to do, and mesa must be able to stop
/// exactly the session it started — `claude stop` takes the id `claude --bg`
/// printed, so both halves are the same binary ([`claude_bin`]) whatever the
/// start template says. A replacement command that prints no receipt leaves
/// mesa no id, and therefore nothing to stop; that is the same limitation the
/// attach pane already has.
///
/// Errors are the module's usual concise strings. Callers treat a failure as
/// best-effort: the store write that ended the conversation is the truth, and
/// an agent that outlives it stops itself on its next loop.
pub fn stop(job_id: &str) -> Result<(), String> {
    stop_session(&claude_bin(), job_id)
}

/// The short **background job id** of the session whose `sessionId` is
/// `session_id`, or `Ok(None)` when nothing on this machine names it.
///
/// The cost guard's other end (mesa task 1054): it knows a session by the uuid
/// its transcript is written under, and [`stop`] takes the short id
/// `claude --bg` printed. Only `claude agents` knows both, so this is a lookup
/// and never an inference — the two ids share a prefix on most rows
/// (`89dc6ccd` and `89dc6ccd-d3c1-…`) and slicing one out of the other would
/// be a guess that stops the wrong session on the row where it does not hold.
///
/// `--all` because a runaway is by definition not in the folder mesa is asking
/// from; an interactive session has no `id` at all, so it answers `None` and
/// the guard reports that it could not stop anything.
pub fn find_job_for_session(session_id: &str) -> Result<Option<String>, String> {
    find_job(&claude_bin(), session_id)
}

fn find_job(bin: &str, session_id: &str) -> Result<Option<String>, String> {
    job_for_session(&list_all_agents(bin)?, session_id)
}

/// The `sessionId` of the background session whose short job id is `job_id`,
/// or `Ok(None)` when no row names it — the reverse of
/// [`find_job_for_session`], for `mesa live context` (mesa task 1150): a live
/// session knows its agent by the receipt `claude --bg` printed, and the
/// transcript `cc::session_pulse` reads is filed under the uuid. Same lookup,
/// same reason it is never an inference.
pub fn find_session_for_job(job_id: &str) -> Result<Option<String>, String> {
    session_for_job(&list_all_agents(&claude_bin())?, job_id)
}

/// What the background job `job_id` is waiting on, when `claude agents`
/// reports it `blocked` — its `waitingFor` string ("permission prompt") — or
/// `Ok(None)` for a job that is working, done, or not listed. The one signal
/// behind `GET /api/live`'s derived `blocked` (mesa task 1157): the live
/// agent cannot report its own stuck state, so mesa reads it off the CLI's
/// own view of the job. Same lookup, same reason it is never an inference.
pub fn job_blocked_on(job_id: &str) -> Result<Option<String>, String> {
    blocked_on(&list_all_agents(&claude_bin())?, job_id)
}

/// Whether the background job `job_id` is still running, per `claude agents
/// --json --all`: a row with that short id whose `state` is not
/// `done`/`failed`/`stopped`. What a resting `listen` polls (mesa task 1155)
/// to learn the dream agent has finished. **Every failure is `false`** — a
/// missing binary, bad JSON, no such row — because a probe that cannot
/// answer must never keep a conversation waiting on a job it cannot see.
pub fn job_running(job_id: &str) -> bool {
    list_all_agents(&claude_bin())
        .map(|bytes| running(&bytes, job_id))
        .unwrap_or(false)
}

/// The subagents the background job `job_id` still has running — its
/// delegates in flight (mesa task 1359). What a live handoff names to the
/// successor, and what keeps the successor's `listen` from stopping a
/// predecessor whose delegates have not reported.
///
/// Its own walk rather than [`list_all`]'s child cards, for one reason: a
/// delegate inside one long tool call writes nothing until the call returns,
/// so its transcript falls out of `cc::ACTIVE_SECS` while it is still
/// working — exactly the delegate a handoff must not kill. See
/// [`delegate_running`] for the verdict. Subagents only: a shell child of the
/// outgoing driver is its own Bash call (a `listen` still waiting, most
/// often), not a delegate. A job `claude agents --json --all` does not list
/// as running has no delegates at all, since they run in its process.
/// **Every failure is an empty list**, like [`job_running`]'s `false`: a
/// probe that cannot answer must never block a handoff or keep a stop
/// waiting on nothing.
pub fn running_subagents(job_id: &str) -> Vec<AgentChild> {
    let Some(root) = cc::projects_dir() else {
        return Vec::new();
    };
    let Ok(bytes) = list_all_agents(&claude_bin()) else {
        return Vec::new();
    };
    if !running(&bytes, job_id) {
        return Vec::new();
    }
    let Ok(Some(session_id)) = session_for_job(&bytes, job_id) else {
        return Vec::new();
    };
    running_delegates(&root, &session_id, SystemTime::now())
}

/// [`running_subagents`] for a session uuid already in hand — a `naru run`
/// job knows its `session_id` and is no `claude agents` row, so there is
/// nothing to look up. Same verdict, same empty list on any failure.
pub fn running_subagents_of_session(session_id: &str) -> Vec<AgentChild> {
    let Some(root) = cc::projects_dir() else {
        return Vec::new();
    };
    running_delegates(&root, session_id, SystemTime::now())
}

/// How long a subagent whose last record is a `tool_use` still awaiting its
/// result counts as running (mesa task 1359): one tool call may run for many
/// minutes without a line written, but not forever — a process killed
/// mid-call leaves the same record behind.
const DELEGATE_TOOL_CALL_SECS: i64 = 30 * 60;

/// The walk half of [`running_subagents`], for one session uuid.
fn running_delegates(root: &Path, session_id: &str, now: SystemTime) -> Vec<AgentChild> {
    subagent_transcripts(root, session_id, now, DELEGATE_TOOL_CALL_SECS)
        .into_iter()
        .filter(|(path, age)| delegate_running(*age, last_record(path).as_ref()))
        .map(|(path, _)| subagent_child(&path))
        .collect()
}

/// Whether a subagent transcript `age` seconds old whose last record is
/// `last` is a delegate still at work: never once it has ended its turn
/// (`end_turn`); for up to [`DELEGATE_TOOL_CALL_SECS`] when it is waiting on
/// a tool call (`tool_use` is the last record, so no `tool_result` followed);
/// otherwise within `cc::ACTIVE_SECS`, the Agents panel's own rule.
fn delegate_running(age: i64, last: Option<&serde_json::Value>) -> bool {
    match last.and_then(stop_reason) {
        Some("end_turn") => false,
        Some("tool_use") => age <= DELEGATE_TOOL_CALL_SECS,
        _ => age <= cc::ACTIVE_SECS,
    }
}

/// What a session's liveness probe knows that decides whether a subagent is
/// still alive ([`delegate_alive`]).
#[derive(Debug, Clone, Copy)]
pub(crate) struct SessionLiveness {
    /// The `claude agents` row's `startedAt` in seconds — it moves to the
    /// resume time when a session is resumed. `None` when unknown.
    started_at_secs: Option<i64>,
    /// Live shell children of the session's process.
    shells: u32,
    /// Blocked on a person (a permission prompt): a pending call is then
    /// legitimately silent without a shell.
    waiting: bool,
}

impl SessionLiveness {
    fn of(session: &AgentSession, shells: u32) -> Self {
        SessionLiveness {
            started_at_secs: (session.started_at > 0).then_some(session.started_at / 1000),
            shells,
            waiting: session.waiting_for.is_some() || session.state.as_deref() == Some("blocked"),
        }
    }
}

/// A subagent whose transcript was last written before its session's
/// `started_at` and whose last record is not `end_turn` died with the old
/// process: subagents run in-process, so a resume cannot have carried it over.
/// A last record that cannot be read (`None`) proves nothing and is not one.
fn orphaned(
    started_at_secs: Option<i64>,
    mtime_secs: i64,
    last: Option<&serde_json::Value>,
) -> bool {
    started_at_secs.is_some_and(|started| mtime_secs < started)
        && last.is_some_and(|l| stop_reason(l) != Some("end_turn"))
}

/// True iff `last` is an assistant record whose tool calls are all `Bash`.
fn pending_calls_all_bash(last: Option<&serde_json::Value>) -> bool {
    let Some(blocks) = last.and_then(|v| v["message"]["content"].as_array()) else {
        return false;
    };
    let calls: Vec<_> = blocks.iter().filter(|b| b["type"] == "tool_use").collect();
    !calls.is_empty() && calls.iter().all(|b| b["name"] == "Bash")
}

/// [`delegate_running`] for a session we hold a row for. Not alive, whatever
/// the age: an **orphaned** subagent ([`orphaned`]); and one stuck on a
/// pending `Bash` call past `cc::ACTIVE_SECS` while its session has no live
/// shell and is not waiting on a person — the shell is gone, so the call can
/// never return. Everything else is [`delegate_running`]'s verdict.
fn delegate_alive(
    live: Option<&SessionLiveness>,
    path: &Path,
    now: SystemTime,
    age: i64,
    last: Option<&serde_json::Value>,
) -> bool {
    if let Some(live) = live {
        let now_secs = now
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
        if orphaned(live.started_at_secs, now_secs - age, last) {
            return false;
        }
        if last.and_then(stop_reason) == Some("tool_use")
            && age > cc::ACTIVE_SECS
            && live.shells == 0
            && !live.waiting
            && pending_calls_all_bash(last)
            && !cc::subagent_pulse(path).pending_bash.is_empty()
        {
            return false;
        }
    }
    delegate_running(age, last)
}

/// How far back [`subagent_health`] looks for orphaned subagents, so a resume
/// hours later still names them.
const ORPHAN_LOOKBACK_SECS: i64 = 24 * 60 * 60;

/// What the stall sentinel reads off a session's transcripts.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SubagentHealth {
    /// Names of the subagents orphaned by the session's last (re)start.
    pub orphaned: Vec<String>,
    /// Some subagent transcript was written at or after `started_at`: the
    /// session re-dispatched work since it resumed.
    pub redispatched: bool,
    /// Newest mtime among the session's own transcript and its subagents'.
    pub last_write: Option<SystemTime>,
}

/// [`SubagentHealth`] of one `claude agents` row. Fails open (empty/`None`) on
/// any IO error.
pub fn subagent_health(session: &AgentSession) -> SubagentHealth {
    match cc::projects_dir() {
        Some(root) => subagent_health_in(&root, session, SystemTime::now()),
        None => SubagentHealth::default(),
    }
}

fn subagent_health_in(root: &Path, session: &AgentSession, now: SystemTime) -> SubagentHealth {
    let mut health = SubagentHealth::default();
    let started = (session.started_at > 0).then_some(session.started_at / 1000);
    let newest = |mtime: SystemTime, health: &mut SubagentHealth| {
        if health.last_write.is_none_or(|w| mtime > w) {
            health.last_write = Some(mtime);
        }
    };
    let main = format!("{}.jsonl", session.session_id);
    if let Ok(slugs) = std::fs::read_dir(root) {
        for slug in slugs.flatten() {
            if let Ok(mtime) = std::fs::metadata(slug.path().join(&main)).and_then(|m| m.modified())
            {
                newest(mtime, &mut health);
            }
        }
    }
    for (path, mtime) in subagent_files(root, &session.session_id) {
        newest(mtime, &mut health);
        let mtime_secs = mtime
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
        if started.is_some_and(|s| mtime_secs >= s) {
            health.redispatched = true;
            continue;
        }
        let age = now.duration_since(mtime).map_or(0, |d| d.as_secs() as i64);
        if age <= ORPHAN_LOOKBACK_SECS && orphaned(started, mtime_secs, last_record(&path).as_ref())
        {
            health.orphaned.push(subagent_name(&path));
        }
    }
    health.orphaned.sort();
    health
}

/// Pure half of [`job_running`]: bytes in, a verdict out, and unparseable
/// bytes are `false` for the reason above.
fn running(bytes: &[u8], job_id: &str) -> bool {
    let Ok(rows) = serde_json::from_slice::<Vec<serde_json::Value>>(bytes) else {
        return false;
    };
    rows.iter().any(|row| {
        row.get("id").and_then(|v| v.as_str()) == Some(job_id)
            && !matches!(
                row.get("state").and_then(|v| v.as_str()),
                Some("done" | "failed" | "stopped")
            )
    })
}

/// `claude agents --json --all`, raw — the payload both lookups above read.
fn list_all_agents(bin: &str) -> Result<Vec<u8>, String> {
    let out = Command::new(bin)
        .args(["agents", "--json", "--all"])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("failed to run {bin}: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "claude agents failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(out.stdout)
}

/// Pure half of [`find_job_for_session`] — bytes in, job id out — so the
/// payload contract is unit-testable without a claude binary, like
/// [`parse_sessions`].
///
/// Rows are read as loose JSON rather than as [`AgentSession`]: this asks two
/// string keys of each row, and a payload that grew a field mesa's typed shape
/// rejects must not cost the guard its only way to stop anything. A row
/// missing either key is skipped; JSON that is not an array of objects is the
/// error.
fn job_for_session(bytes: &[u8], session_id: &str) -> Result<Option<String>, String> {
    let rows: Vec<serde_json::Value> = serde_json::from_slice(bytes)
        .map_err(|e| format!("unexpected claude agents payload: {e}"))?;
    Ok(rows.into_iter().find_map(|row| {
        (row.get("sessionId").and_then(|v| v.as_str()) == Some(session_id))
            .then(|| row.get("id").and_then(|v| v.as_str()).map(str::to_string))
            .flatten()
    }))
}

/// Pure half of [`find_session_for_job`], read as loosely as
/// [`job_for_session`] and for the same reason.
fn session_for_job(bytes: &[u8], job_id: &str) -> Result<Option<String>, String> {
    let rows: Vec<serde_json::Value> = serde_json::from_slice(bytes)
        .map_err(|e| format!("unexpected claude agents payload: {e}"))?;
    Ok(rows.into_iter().find_map(|row| {
        (row.get("id").and_then(|v| v.as_str()) == Some(job_id))
            .then(|| {
                row.get("sessionId")
                    .and_then(|v| v.as_str())
                    .map(str::to_string)
            })
            .flatten()
    }))
}

/// Pure half of [`job_blocked_on`], read as loosely as [`job_for_session`]
/// and for the same reason. `state: "blocked"` is upstream's single
/// `requires_action` bucket and covers five distinct reasons — a permission
/// prompt, a queued elicitation (`input needed`), a worker request, a sandbox
/// request and a plain open dialog, the last of which is exactly the shape an
/// idle background session sitting in a background `listen` presents. Only
/// the first is what the live notice speaks about, so the signal needs a
/// **positive** indication (mesa task 1293): `waitingFor` must be present and
/// name a permission, matched as a substring so a variant like `tool
/// permission prompt` still counts while the other four do not. A blocked row
/// that says nothing about why answers `None` — an unexplained block is not
/// evidence of a prompt.
fn blocked_on(bytes: &[u8], job_id: &str) -> Result<Option<String>, String> {
    let rows: Vec<serde_json::Value> = serde_json::from_slice(bytes)
        .map_err(|e| format!("unexpected claude agents payload: {e}"))?;
    Ok(rows.into_iter().find_map(|row| {
        if row.get("id").and_then(|v| v.as_str()) != Some(job_id) {
            return None;
        }
        if row.get("state").and_then(|v| v.as_str()) != Some("blocked") {
            return None;
        }
        let waiting = row.get("waitingFor").and_then(|v| v.as_str())?;
        waiting
            .trim()
            .to_ascii_lowercase()
            .contains("permission")
            .then(|| waiting.to_string())
    }))
}

/// The binary is threaded in — like `list_sessions` under `list_all` — so the
/// argv is unit-testable against a stub without mutating process-global env.
fn stop_session(bin: &str, job_id: &str) -> Result<(), String> {
    let out = Command::new(bin)
        .arg("stop")
        .arg(job_id)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("failed to run {bin}: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "claude stop {job_id} failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(())
}

/// Runs a resolved hook script as `bash -c <script>` in `dir`, with stdin
/// closed, a nonzero exit the only failure, and an optional
/// `backgrounded · <id>` receipt lifted off stdout.
///
/// The script is handed to `bash` as one argument, and every value it carries
/// was placed there by `config::substitute_script` **shell-quoted for the
/// context it sits in** — a task name of `"; rm -rf / #` arrives as the
/// string literal `'"; rm -rf / #'`, one argument to whatever the script runs.
/// Nothing is set in the environment: there are no `MESA_*` variables any more
/// (mesa task 1143), so nothing has to be removed either. The script is threaded
/// in rather than resolved here so tests pin a whole command line without
/// mutating process-global env state.
fn run_script(script: &str, dir: &str) -> Result<Option<String>, String> {
    let out = crate::core::proc::bash()
        .arg("-c")
        .arg(script)
        .current_dir(dir)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("failed to run bash: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "bash failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(parse_spawn(&String::from_utf8_lossy(&out.stdout)))
}

/// Extracts the job id from `claude --bg` output. Observed forms:
/// `backgrounded · e34b8ed9 (idle — send a prompt to start)` and
/// `backgrounded · cf0c3945 · my-name`. The real `claude` CLI colorizes this
/// line (unlike the plain-text test stub), so ANSI escapes are stripped
/// first — otherwise the id token comes out wrapped in escape bytes.
///
/// `None` (not an error) when no such line is present — see [`spawn_bg`].
fn parse_spawn(stdout: &str) -> Option<String> {
    let clean = strip_ansi(stdout);
    clean.lines().find_map(|line| {
        let rest = line.trim().strip_prefix("backgrounded · ")?;
        let id = rest.split_whitespace().next()?;
        (!id.is_empty()).then(|| id.to_string())
    })
}

/// Strips ANSI CSI escape sequences (`ESC '[' <params> <final byte>`, e.g.
/// SGR color codes like `\x1b[36m`). No crate dependency for two narrow uses
/// (the spawn receipt, and the queue-watcher's spawn-failure alert).
pub fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' && chars.peek() == Some(&'[') {
            chars.next(); // consume '['
            while matches!(chars.peek(), Some(c2) if c2.is_ascii_digit() || matches!(c2, ';' | ':' | '?'))
            {
                chars.next();
            }
            if matches!(chars.peek(), Some(c2) if ('@'..='~').contains(c2)) {
                chars.next(); // consume the final byte
            }
            continue;
        }
        out.push(c);
    }
    out
}

// ---- agent watcher (naru task 1909, docs/agent-watcher.md) ----

/// Most subagent transcripts the watcher reads per session (newest by mtime).
const WATCH_MAX_SUBAGENTS: usize = 50;

/// A session the watcher draws: it has a process, and is either not `done` or
/// still holds a running child (upstream reaches `done` the moment a turn
/// ends, while the work that turn started goes on).
fn watch_includes(s: &AgentSession) -> bool {
    s.pid.is_some()
        && (s.state.as_deref() != Some("done")
            || s.children
                .iter()
                .any(|c| c.state == AgentChildState::Running))
}

/// The full-page timeline's rows for `sessions` over the last `minutes`.
/// **Infallible and fail-open**: an unreadable transcript, no `ps`, no `lsof`
/// each cost a field, never the answer.
pub fn watch(sessions: Vec<AgentSession>, minutes: i64) -> AgentWatch {
    let now_st = SystemTime::now();
    let now = now_st
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let since = now - minutes * 60;
    let root = cc::projects_dir();
    let included: Vec<&AgentSession> = sessions.iter().filter(|s| watch_includes(s)).collect();
    let table = if included
        .iter()
        .any(|s| s.children.iter().any(|c| c.kind == AgentChildKind::Shell))
    {
        read_proc_table()
    } else {
        Vec::new()
    };

    // Pair each shell child with its process row (parent pid + the same
    // sanitized command line the child was named by), one row at most per child.
    let mut used: Vec<i64> = Vec::new();
    let mut shell_pids: HashMap<(String, usize), i64> = HashMap::new();
    for s in &included {
        let Some(spid) = s.pid else { continue };
        for (i, c) in s.children.iter().enumerate() {
            if c.kind != AgentChildKind::Shell {
                continue;
            }
            let hit = table.iter().find(|row| {
                row.ppid == spid
                    && !used.contains(&row.pid)
                    && SHELL_COMMS.contains(&basename(&row.comm))
                    && cc::sanitize_capped(&row.args).as_deref() == Some(c.name.as_str())
            });
            if let Some(row) = hit {
                used.push(row.pid);
                shell_pids.insert((s.session_id.clone(), i), row.pid);
            }
        }
    }
    let outputs = shell_outputs(&used);

    let mut rows = Vec::new();
    for s in included {
        let key = s.session_id.clone();
        let thread = cc::find_transcript(&s.session_id)
            .map(|p| cc::watch_thread(&p, since, true))
            .unwrap_or_default();
        rows.push(AgentWatchRow {
            key: key.clone(),
            kind: AgentWatchKind::Session,
            session_id: s.session_id.clone(),
            parent: None,
            label: s
                .name
                .as_deref()
                .or(s.task_name.as_deref())
                .and_then(cc::sanitize_capped)
                .or_else(|| cc::sanitize_capped(basename(&s.cwd)))
                .unwrap_or_else(|| s.session_id.clone()),
            detail: None,
            model: s
                .model
                .as_deref()
                .and_then(cc::sanitize_capped)
                .or(thread.model),
            started_at: Some(s.started_at / 1000),
            runs: thread.runs,
            last_event_at: thread.last_event_at,
            history_from: thread.history_from,
            output_at: None,
            finished: false,
            tools: thread.tools,
        });
        if let Some(root) = root.as_deref() {
            // Walk as far back as a delegate can sit in one long call without
            // writing, so its parent is not read as quiet; the newest
            // WATCH_MAX_SUBAGENTS by mtime bound the cost.
            let mut paths = subagent_transcripts(
                root,
                &s.session_id,
                now_st,
                (minutes * 60).max(DELEGATE_TOOL_CALL_SECS),
            );
            paths.sort_by_key(|(path, age)| (*age, path.clone()));
            paths.truncate(WATCH_MAX_SUBAGENTS);
            paths.sort();
            for (path, _) in paths {
                let finished = subagent_finished(&path);
                let thread = cc::watch_thread(&path, since, false);
                if finished && thread.last_event_at.is_none_or(|t| t < since) {
                    continue;
                }
                let id = path
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .unwrap_or("subagent")
                    .to_string();
                rows.push(AgentWatchRow {
                    key: format!("{key}/{id}"),
                    kind: AgentWatchKind::Subagent,
                    session_id: s.session_id.clone(),
                    parent: Some(key.clone()),
                    label: subagent_name(&path),
                    detail: meta_description(&path),
                    model: thread.model,
                    started_at: cc::subagent_started_at(&path)
                        .as_deref()
                        .and_then(cc::parse_ts),
                    runs: thread.runs,
                    last_event_at: thread.last_event_at,
                    history_from: thread.history_from,
                    output_at: None,
                    finished,
                    tools: thread.tools,
                });
            }
        }
        for (i, c) in s.children.iter().enumerate() {
            if c.kind != AgentChildKind::Shell {
                continue;
            }
            let pid = shell_pids.get(&(s.session_id.clone(), i)).copied();
            rows.push(AgentWatchRow {
                key: match pid {
                    Some(pid) => format!("{key}/pid:{pid}"),
                    None => format!("{key}/cmd:{i}:{}", c.name),
                },
                kind: AgentWatchKind::Shell,
                session_id: s.session_id.clone(),
                parent: Some(key.clone()),
                label: c
                    .description
                    .clone()
                    .or_else(|| c.command.clone())
                    .unwrap_or_else(|| c.name.clone()),
                detail: None,
                model: None,
                started_at: c.started_at.as_deref().and_then(cc::parse_ts),
                runs: Vec::new(),
                last_event_at: None,
                history_from: None,
                output_at: pid
                    .and_then(|pid| outputs.get(&pid))
                    .and_then(|p| std::fs::metadata(p).ok())
                    .and_then(|m| m.modified().ok())
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_secs() as i64),
                finished: false,
                tools: Vec::new(),
            });
        }
    }
    AgentWatch {
        now,
        window_minutes: minutes,
        rows,
    }
}

/// fd 1 of each pid in one `lsof` call; a missing or failing `lsof` is an
/// empty map (every shell's `output_at` is then `null`).
fn shell_outputs(pids: &[i64]) -> HashMap<i64, PathBuf> {
    if pids.is_empty() {
        return HashMap::new();
    }
    let list = pids
        .iter()
        .map(i64::to_string)
        .collect::<Vec<_>>()
        .join(",");
    match Command::new("lsof")
        .args(["-a", "-p", &list, "-d", "1", "-Fpn"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
    {
        // lsof exits 1 when some pid has no match yet still prints the rest.
        Ok(out) => parse_lsof(&String::from_utf8_lossy(&out.stdout)),
        Err(_) => HashMap::new(),
    }
}

/// Pure half of [`shell_outputs`]: `p<pid>` then `n<path>` per descriptor.
/// Only a Claude Code task output file (`…/tasks/<id>.output`) is kept; a tty
/// or pipe says nothing about the command's output.
fn parse_lsof(stdout: &str) -> HashMap<i64, PathBuf> {
    let mut out = HashMap::new();
    let mut pid: Option<i64> = None;
    for line in stdout.lines() {
        if let Some(p) = line.strip_prefix('p') {
            pid = p.parse().ok();
        } else if let Some(path) = line.strip_prefix('n')
            && let Some(pid) = pid
            && path.contains("/tasks/")
            && path.ends_with(".output")
        {
            out.insert(pid, PathBuf::from(path));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_live_caps_the_log_and_says_so_but_keeps_stdout_whole() {
        let run = |script: &str| {
            let mut cmd = Command::new("bash");
            cmd.arg("-c").arg(script);
            let mut last = Vec::new();
            let out = capture_live(cmd, None, std::time::Duration::from_secs(20), &mut |b| {
                last = b.to_vec()
            })
            .unwrap();
            (out, last)
        };
        let (out, log) = run("head -c 70000 /dev/zero | tr '\\0' a");
        assert_eq!(out.stdout.len(), 70000);
        assert_eq!(log.len(), LIVE_LOG_CAP + "\n[truncated]".len());
        assert!(log.ends_with(b"\n[truncated]"));
        // Exactly at the cap nothing was dropped, so nothing is marked.
        let (_, log) = run("head -c 65536 /dev/zero | tr '\\0' a");
        assert_eq!(log.len(), LIVE_LOG_CAP);
    }

    fn watch_session(
        state: Option<&str>,
        pid: Option<i64>,
        children: Vec<AgentChild>,
    ) -> AgentSession {
        let mut s = runner_row(&test_job(runner::RunStatus::Running), true);
        s.kind = "background".into();
        s.state = state.map(str::to_string);
        s.pid = pid;
        s.children = children;
        s
    }

    fn watch_child(state: AgentChildState) -> AgentChild {
        AgentChild {
            id: None,
            kind: AgentChildKind::Shell,
            name: "zsh -c x".into(),
            detail: None,
            started_at: None,
            context_tokens: None,
            model: None,
            description: None,
            command: None,
            state,
        }
    }

    #[test]
    fn watch_includes_keeps_live_work_and_drops_the_rest() {
        let running = vec![watch_child(AgentChildState::Running)];
        assert!(watch_includes(&watch_session(
            Some("working"),
            Some(1),
            vec![]
        )));
        assert!(watch_includes(&watch_session(
            Some("done"),
            Some(1),
            running.clone()
        )));
        assert!(!watch_includes(&watch_session(
            Some("done"),
            Some(1),
            vec![]
        )));
        assert!(!watch_includes(&watch_session(
            Some("working"),
            None,
            running
        )));
    }

    #[test]
    fn parse_lsof_keeps_only_task_output_files() {
        let out = "p10\nn/dev/ttys003\np11\nnpipe\np12\nn/private/tmp/claude-501/slug/sess/tasks/abc.output\np13\nn/tmp/other.output\ngarbage\n";
        let m = parse_lsof(out);
        assert_eq!(m.len(), 1);
        assert_eq!(
            m.get(&12).unwrap(),
            Path::new("/private/tmp/claude-501/slug/sess/tasks/abc.output")
        );
        assert!(parse_lsof("").is_empty());
    }

    fn test_job(status: runner::RunStatus) -> runner::Job {
        runner::Job {
            job_id: "0a1b2c3d".into(),
            session_id: "sess-1".into(),
            cwd: "/w".into(),
            model: "haiku".into(),
            agent: None,
            name: "r".into(),
            status,
            runner_pid: Some(1),
            claude_pid: Some(42),
            claude_started: true,
            started_at: 1700,
            updated_at: 1700,
            finished_at: None,
            last_result: None,
            last_subtype: None,
            last_is_error: None,
            resumes: 0,
            idle_timeout_secs: 60,
            template: None,
        }
    }

    #[test]
    fn runner_job_maps_to_a_runner_row() {
        use runner::RunStatus::*;
        for (st, alive, status, state, pid) in [
            (Running, true, Some("busy"), "working", Some(42)),
            (Idle, true, Some("idle"), "done", Some(42)),
            (Running, false, Some("busy"), "working", None),
            (Finished, false, None, "done", None),
            (Failed, false, None, "done", None),
            (Stopped, false, None, "done", None),
        ] {
            let r = runner_row(&test_job(st), alive);
            assert_eq!(r.kind, "runner");
            assert_eq!(r.id, None);
            assert_eq!(r.run_id.as_deref(), Some("0a1b2c3d"));
            assert_eq!(r.session_id, "sess-1");
            assert_eq!(r.started_at, 1_700_000);
            assert_eq!(r.model.as_deref(), Some("haiku"));
            assert_eq!(r.status.as_deref(), status);
            assert_eq!(r.state.as_deref(), Some(state));
            assert_eq!(r.pid, pid);
        }
    }

    #[test]
    fn merge_drops_a_claude_row_sharing_a_runner_session_id() {
        let mut bg = parse_sessions(SESSIONS_JSON.as_bytes()).unwrap();
        bg[0].session_id = "sess-1".into();
        let other = bg[1].session_id.clone();
        let run = runner_row(&test_job(runner::RunStatus::Running), true);
        let merged = merge_runs(bg, vec![run]);
        assert_eq!(merged.len(), 2);
        assert_eq!(
            merged.iter().filter(|s| s.session_id == "sess-1").count(),
            1
        );
        assert!(merged.iter().any(|s| s.session_id == other));
        assert!(merged.iter().any(|s| s.kind == "runner"));
        assert!(!merged.iter().any(|s| s.kind == "interactive"));
    }

    #[test]
    fn merge_leaves_bg_rows_unchanged() {
        let bg = parse_sessions(SESSIONS_JSON.as_bytes()).unwrap();
        let merged = merge_runs(bg.clone(), vec![]);
        assert_eq!(merged, bg);
        let mut v = serde_json::to_value(&merged[1]).unwrap();
        assert!(v["runId"].is_null());
        v.as_object_mut().unwrap().remove("runId");
        let mut old = serde_json::to_value(&bg[1]).unwrap();
        old.as_object_mut().unwrap().remove("runId");
        assert_eq!(v, old);
    }

    use std::io::Write;
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;

    // Captured from `claude agents --json`: one interactive session (no short
    // id, no state) and one background session with every field populated.
    const SESSIONS_JSON: &str = r#"[
      {
        "pid": 83417,
        "cwd": "/Users/x/proj",
        "kind": "interactive",
        "startedAt": 1783046508696,
        "sessionId": "4230f7c7-5e6b-41a0-9f5e-7c6fa4e570f9",
        "name": "mesa-43",
        "status": "busy"
      },
      {
        "pid": 86593,
        "id": "e34b8ed9",
        "cwd": "/Users/x/proj/sub",
        "kind": "background",
        "startedAt": 1783047160571,
        "sessionId": "e34b8ed9-d391-4797-9d39-546d5b463357",
        "name": "do the thing",
        "status": "idle",
        "state": "blocked",
        "waitingFor": "permission prompt"
      }
    ]"#;

    /// `blocked_on` reads a job's `state`/`waitingFor` pair (mesa task 1157),
    /// and since mesa task 1293 only a reason naming a permission counts: the
    /// captured blocked row answers its prompt, a working row and an unknown
    /// id answer nothing, and a blocked row whose reason is one of the four
    /// other `requires_action` cases — or which gives no reason at all —
    /// answers nothing too.
    #[test]
    fn blocked_on_reads_the_waiting_for_string_of_a_blocked_job() {
        let bytes = SESSIONS_JSON.as_bytes();
        assert_eq!(
            blocked_on(bytes, "e34b8ed9").unwrap().as_deref(),
            Some("permission prompt")
        );
        assert_eq!(blocked_on(bytes, "nope").unwrap(), None);
        let working = br#"[{"id": "aaaa", "sessionId": "s", "state": "working"},
                           {"id": "bbbb", "sessionId": "t", "state": "blocked"}]"#;
        assert_eq!(blocked_on(working, "aaaa").unwrap(), None);
        assert_eq!(
            blocked_on(working, "bbbb").unwrap(),
            None,
            "a blocked row with no reason is not evidence of a prompt"
        );
        // The four `requires_action` reasons that are not a permission prompt
        // — `dialog open` being what an idle background `listen` presents.
        let others = br#"[{"id": "cccc", "state": "blocked", "waitingFor": "dialog open"},
                          {"id": "dddd", "state": "blocked", "waitingFor": "input needed"},
                          {"id": "eeee", "state": "blocked", "waitingFor": "worker request"},
                          {"id": "ffff", "state": "blocked", "waitingFor": "sandbox request"},
                          {"id": "gggg", "state": "blocked", "waitingFor": "Tool Permission Prompt"}]"#;
        assert_eq!(blocked_on(others, "cccc").unwrap(), None);
        assert_eq!(blocked_on(others, "dddd").unwrap(), None);
        assert_eq!(blocked_on(others, "eeee").unwrap(), None);
        assert_eq!(blocked_on(others, "ffff").unwrap(), None);
        assert_eq!(
            blocked_on(others, "gggg").unwrap().as_deref(),
            Some("Tool Permission Prompt"),
            "a variant naming a permission still counts, and comes back verbatim"
        );
        assert!(blocked_on(b"not json", "aaaa").is_err());
    }

    /// `running` (mesa task 1155): a listed job in any live state is running,
    /// a finished one and an unlisted one are not, and garbage is `false`
    /// rather than an error — the probe must never strand a conversation.
    #[test]
    fn running_is_true_only_for_a_listed_job_in_a_live_state() {
        assert!(running(SESSIONS_JSON.as_bytes(), "e34b8ed9"));
        assert!(!running(SESSIONS_JSON.as_bytes(), "nope"));
        let mixed = br#"[{"id": "aaaa", "state": "working"},
                         {"id": "bbbb", "state": "done"},
                         {"id": "cccc", "state": "failed"},
                         {"id": "dddd", "state": "stopped"},
                         {"id": "eeee"}]"#;
        assert!(running(mixed, "aaaa"));
        assert!(!running(mixed, "bbbb"));
        assert!(!running(mixed, "cccc"));
        assert!(!running(mixed, "dddd"));
        assert!(
            running(mixed, "eeee"),
            "no state at all is still a listed job"
        );
        assert!(!running(b"not json", "aaaa"));
        assert!(!running(b"[]", "aaaa"));
    }

    #[test]
    fn parses_interactive_and_background_sessions() {
        let sessions = parse_sessions(SESSIONS_JSON.as_bytes()).unwrap();
        assert_eq!(sessions.len(), 2);
        let interactive = &sessions[0];
        assert_eq!(interactive.kind, "interactive");
        assert_eq!(interactive.id, None);
        assert_eq!(interactive.state, None);
        assert_eq!(interactive.started_at, 1783046508696);
        let background = &sessions[1];
        assert_eq!(background.id.as_deref(), Some("e34b8ed9"));
        assert_eq!(background.state.as_deref(), Some("blocked"));
        assert_eq!(background.waiting_for.as_deref(), Some("permission prompt"));
    }

    #[test]
    fn is_under_matches_exact_and_nested_boundary_safe() {
        assert!(is_under("/repo", "/repo")); // exact cwd == dir
        assert!(is_under("/repo/sub", "/repo")); // nested
        assert!(is_under("/repo/", "/repo")); // trailing slash on cwd
        assert!(is_under("/repo", "/repo/")); // trailing slash on dir
        assert!(!is_under("/repo-other", "/repo")); // string-prefix, not path-prefix
        assert!(!is_under("/repo", "/repo/sub")); // parent is not under its child
        assert!(!is_under("/elsewhere", "/repo"));
    }

    #[test]
    fn a_session_uuid_resolves_to_its_short_job_id() {
        let bytes = SESSIONS_JSON.as_bytes();
        // The background row: the short id is looked up, never sliced out of
        // the uuid — they only happen to share a prefix.
        assert_eq!(
            job_for_session(bytes, "e34b8ed9-d391-4797-9d39-546d5b463357").unwrap(),
            Some("e34b8ed9".to_string())
        );
        // An interactive session has no job id at all, so there is nothing to
        // stop — `None`, not an error.
        assert_eq!(
            job_for_session(bytes, "4230f7c7-5e6b-41a0-9f5e-7c6fa4e570f9").unwrap(),
            None
        );
        // A session no row names.
        assert_eq!(job_for_session(bytes, "c2b83256-1111").unwrap(), None);
        assert_eq!(job_for_session(b"[]", "anything").unwrap(), None);
        // A row shape mesa's typed `AgentSession` would reject still answers,
        // because the lookup asks for two string keys and nothing else.
        assert_eq!(
            job_for_session(br#"[{"id":"abc","sessionId":"zzz","brandNew":{}}]"#, "zzz").unwrap(),
            Some("abc".to_string())
        );
        // Rows missing either key are skipped rather than fatal, so the first
        // matching row that actually names a job is the answer.
        assert_eq!(
            job_for_session(
                br#"[{"sessionId":"zzz"},{"id":"abc","sessionId":"zzz"}]"#,
                "zzz"
            )
            .unwrap(),
            Some("abc".to_string())
        );
        assert!(job_for_session(b"not json", "zzz").is_err());
        assert!(job_for_session(br#"{"id":"abc"}"#, "zzz").is_err());
    }

    /// The reverse lookup (mesa task 1150): a short job id resolves to the
    /// uuid its transcript is filed under, and nothing else is inferred.
    #[test]
    fn a_short_job_id_resolves_to_its_session_uuid() {
        let bytes = SESSIONS_JSON.as_bytes();
        assert_eq!(
            session_for_job(bytes, "e34b8ed9").unwrap(),
            Some("e34b8ed9-d391-4797-9d39-546d5b463357".to_string())
        );
        assert_eq!(session_for_job(bytes, "nope").unwrap(), None);
        assert_eq!(session_for_job(b"[]", "e34b8ed9").unwrap(), None);
        assert_eq!(
            session_for_job(br#"[{"id":"abc"},{"id":"abc","sessionId":"zzz"}]"#, "abc").unwrap(),
            Some("zzz".to_string())
        );
        assert!(session_for_job(b"not json", "abc").is_err());
    }

    #[test]
    fn parses_empty_list_and_rejects_garbage() {
        assert_eq!(parse_sessions(b"[]").unwrap(), vec![]);
        assert!(parse_sessions(b"not json").is_err());
    }

    #[test]
    fn session_serializes_back_to_camel_case() {
        // The API re-serves parsed sessions; the wire shape must round-trip.
        let sessions = parse_sessions(SESSIONS_JSON.as_bytes()).unwrap();
        let json = serde_json::to_value(&sessions[1]).unwrap();
        assert_eq!(json["sessionId"], "e34b8ed9-d391-4797-9d39-546d5b463357");
        assert_eq!(json["startedAt"], 1783047160571i64);
        assert_eq!(json["waitingFor"], "permission prompt");
    }

    #[test]
    fn parse_spawn_handles_both_receipt_forms() {
        let idle = "Starting background service…\n\
                    backgrounded · e34b8ed9 (idle — send a prompt to start)\n\
                    claude agents  list sessions\n";
        assert_eq!(parse_spawn(idle).unwrap(), "e34b8ed9");
        let named = "backgrounded · cf0c3945 · test-bg\n";
        assert_eq!(parse_spawn(named).unwrap(), "cf0c3945");
        // No receipt is not a failure — a configured replacement command owes
        // mesa nothing on stdout.
        assert_eq!(parse_spawn("no receipt here"), None);
    }

    #[test]
    fn parse_spawn_ignores_a_receipt_like_prefix() {
        // Guards the lenient path: "no id" must mean no id, not a truncated
        // one lifted out of an unrelated line.
        assert_eq!(parse_spawn("backgrounded ·\n"), None);
        assert_eq!(parse_spawn("not backgrounded · abc\n"), None);
    }

    #[test]
    fn parse_spawn_strips_ansi_color_codes() {
        // The real claude CLI colorizes the receipt (the id token itself
        // wrapped in an SGR color code); the plain-text stub above never
        // exercises this. Root-caused via live QA in mesa task 310/312.
        let colored = "\x1b[2mStarting background service…\x1b[0m\n\
                       backgrounded · \x1b[36me34b8ed9\x1b[0m (idle — send a prompt to start)\n";
        assert_eq!(parse_spawn(colored).unwrap(), "e34b8ed9");
    }

    /// Writes an executable stub `claude` into `dir` and returns its path.
    fn stub_claude(dir: &std::path::Path, script: &str) -> String {
        let path = dir.join("claude");
        let mut f = std::fs::File::create(&path).unwrap();
        writeln!(f, "#!/bin/sh\n{script}").unwrap();
        #[cfg(unix)]
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path.to_string_lossy().into_owned()
    }

    #[test]
    fn list_all_runs_without_a_cwd_filter() {
        let dir = tempfile::tempdir().unwrap();
        // Asserts the argv is exactly `agents --json` — no --cwd anywhere:
        // list_under filters client-side instead of trusting claude's own
        // --cwd matching (mesa task 313), so no code path ever passes it.
        let bin = stub_claude(
            dir.path(),
            r#"[ "$*" = "agents --json" ] || { echo "bad argv: $*" >&2; exit 1; }
echo '[]'"#,
        );
        assert_eq!(list_sessions(&bin).unwrap(), vec![]);
    }

    /// mesa applies **no** state/command/pid filter to what `claude agents
    /// --json` reports — a `done` row sitting in the home folder stays listed,
    /// and the sidebar's DONE bucket (mesa task 861) is where it belongs.
    ///
    /// Measured (mesa task 1040): every `claude --bg` agent, running ones
    /// included, is a daemon-claimed process whose argv is `claude bg-spare
    /// --bg-spare <claim.sock>`, so filtering rows on that command line would
    /// hide every agent; and `claude agents --json` already omits an unclaimed
    /// spare, so an idle daemon worker never appears as a row in the first
    /// place. There is nothing left for mesa to filter out.
    #[test]
    fn list_all_keeps_done_rows_because_every_bg_agent_is_a_daemon_spare() {
        let dir = tempfile::tempdir().unwrap();
        let bin = stub_claude(
            dir.path(),
            r#"[ "$*" = "agents --json" ] || { echo "bad argv: $*" >&2; exit 1; }
cat <<'JSON'
[
  {"pid": 11, "id": "dddddddd", "cwd": "/Users/someone", "kind": "background", "startedAt": 1, "sessionId": "s1", "state": "done"},
  {"pid": 12, "id": "eeeeeeee", "cwd": "/repo", "kind": "background", "startedAt": 2, "sessionId": "s2", "state": "working"}
]
JSON"#,
        );
        let sessions = list_sessions(&bin).unwrap();
        let rows: Vec<_> = sessions
            .iter()
            .map(|s| {
                (
                    s.id.as_deref().unwrap(),
                    s.state.as_deref().unwrap(),
                    s.cwd.as_str(),
                )
            })
            .collect();
        assert_eq!(
            rows,
            vec![
                ("dddddddd", "done", "/Users/someone"),
                ("eeeeeeee", "working", "/repo"),
            ]
        );
    }

    /// The other end of a spawn receipt: `claude stop <short id>`, the short
    /// job id and nothing else (the full `sessionId` UUID is not a job).
    #[test]
    fn stop_passes_the_short_job_id_to_claude_stop() {
        let dir = tempfile::tempdir().unwrap();
        let bin = stub_claude(
            dir.path(),
            r#"[ "$*" = "stop e34b8ed9" ] || { echo "bad argv: $*" >&2; exit 1; }"#,
        );
        assert_eq!(stop_session(&bin, "e34b8ed9"), Ok(()));
    }

    /// A stop that fails surfaces the binary's stderr, so the caller's warning
    /// says what went wrong. (Callers treat it as best-effort — the ended
    /// session is already written.)
    #[test]
    fn stop_surfaces_stderr_on_a_nonzero_exit() {
        let dir = tempfile::tempdir().unwrap();
        let bin = stub_claude(dir.path(), r#"echo "No job matching" >&2; exit 1"#);
        let err = stop_session(&bin, "nope").unwrap_err();
        assert!(err.contains("No job matching"), "{err}");
        assert!(err.contains("nope"), "{err}");
    }

    #[test]
    fn list_under_filters_client_side_on_exact_and_prefix_cwd() {
        let dir = tempfile::tempdir().unwrap();
        // Never passes --cwd; three sessions differing only in cwd, to prove
        // exact match, nested-prefix match, and a boundary near-miss.
        let bin = stub_claude(
            dir.path(),
            r#"[ "$*" = "agents --json" ] || { echo "bad argv: $*" >&2; exit 1; }
cat <<'JSON'
[
  {"pid": 1, "id": "aaaaaaaa", "cwd": "/repo", "kind": "background", "startedAt": 1, "sessionId": "s1", "status": "idle"},
  {"pid": 2, "id": "bbbbbbbb", "cwd": "/repo/sub", "kind": "background", "startedAt": 2, "sessionId": "s2", "status": "idle"},
  {"pid": 3, "id": "cccccccc", "cwd": "/repo-other", "kind": "background", "startedAt": 3, "sessionId": "s3", "status": "idle"}
]
JSON"#,
        );
        let sessions = list_sessions(&bin).unwrap();
        let filtered: Vec<_> = sessions
            .into_iter()
            .filter(|s| is_under(&s.cwd, "/repo"))
            .map(|s| s.id.unwrap())
            .collect();
        assert_eq!(filtered, vec!["aaaaaaaa", "bbbbbbbb"]);
    }

    /// `spawn_for` with an empty prompt library — the resolved script.
    fn script_for(
        action: &str,
        id: Option<i64>,
        name: Option<&str>,
        prompt: Option<&str>,
    ) -> Result<String, String> {
        spawn_for(action, id, name, prompt, None, &config::Prompts::default())
    }

    /// Resolves one action's *default* template the way `spawn_bg` would, with
    /// the binary pinned to `bin` instead of read from `MESA_CLAUDE_BIN` —
    /// through the same [`with_default_bin`] seam the real path uses.
    fn default_script(
        action: &str,
        bin: &str,
        id: Option<i64>,
        name: Option<&str>,
        prompt: Option<&str>,
    ) -> String {
        let script = config::resolve(
            action,
            config::default_command(action).unwrap(),
            &config::Vars {
                id,
                name,
                prompt,
                // The queue-watcher default carries the router's pick, which
                // is `opus` when routing is off or failed.
                model: (action == config::TODO_WATCHER).then_some("opus"),
                ..Default::default()
            },
        )
        .unwrap();
        with_default_bin(script, bin)
    }

    #[test]
    fn spawn_bg_runs_in_dir_and_parses_receipt() {
        let dir = tempfile::tempdir().unwrap();
        let bin = stub_claude(
            dir.path(),
            r#"[ "$1" = "--bg" ] || exit 1; echo "backgrounded · deadbeef (idle — send a prompt to start)""#,
        );
        let script = default_script(config::TODO_WATCHER, &bin, Some(1), Some("n"), None);
        let id = run_script(&script, dir.path().to_str().unwrap()).unwrap();
        assert_eq!(id.as_deref(), Some("deadbeef"));
    }

    #[test]
    fn spawn_bg_tolerates_a_command_with_no_receipt() {
        // A replacement command that starts a session its own way still
        // succeeds; only its exit code is load-bearing.
        let dir = tempfile::tempdir().unwrap();
        let bin = stub_claude(dir.path(), r#"echo "started, no receipt for you""#);
        assert_eq!(run_script(&bin, dir.path().to_str().unwrap()), Ok(None));
        let failing = stub_claude(dir.path(), r#"echo "nope" >&2; exit 4"#);
        let err = run_script(&failing, dir.path().to_str().unwrap()).unwrap_err();
        assert!(err.contains("nope"), "{err}");
    }

    #[test]
    fn the_default_bin_seam_rewrites_only_a_defaults_leading_claude() {
        // Quoted, so a stub path with a space in it is one word; and only the
        // word `claude` at the very front — a configured first word, or a
        // `claude` that is a prefix of something else, is left alone.
        assert_eq!(
            with_default_bin("claude --bg -- 'p'".into(), "/tmp/my stub/claude"),
            "'/tmp/my stub/claude' --bg -- 'p'"
        );
        assert_eq!(with_default_bin("claude".into(), "/s/c"), "'/s/c'");
        assert_eq!(
            with_default_bin("claude-two --bg".into(), "/s/c"),
            "claude-two --bg"
        );
        assert_eq!(
            with_default_bin("a=''\nclaude -p".into(), "/s/c"),
            "a=''\n'/s/c' -p"
        );
        assert_eq!(
            with_default_bin("mytool claude".into(), "/s/c"),
            "mytool claude"
        );
    }

    #[test]
    fn spawn_bg_passes_model_before_name_and_prompt() {
        // `--model` must land after `--bg` and before the `--` separator, or a
        // prompt-leading `-` swallows it. The stub asserts the full argv. The
        // default is plain Claude Code on Opus since naru task 2273.
        let dir = tempfile::tempdir().unwrap();
        let bin = stub_claude(
            dir.path(),
            r#"[ "$1" = "--bg" ] && [ "$2" = "--model" ] && [ "$3" = "opus" ] &&
              [ "$4" = "--name" ] && [ "$5" = "n" ] && [ "$6" = "--" ] &&
              [ "$7" = "/execute-naru-task 9" ] && [ "$#" = 7 ] ||
              { echo "bad argv: $*" >&2; exit 1; }
echo "backgrounded · 5we00000 · n""#,
        );
        let script = default_script(config::TODO_WATCHER, &bin, Some(9), Some("n"), None);
        let id = run_script(&script, dir.path().to_str().unwrap()).unwrap();
        assert_eq!(id.as_deref(), Some("5we00000"));
    }

    #[test]
    fn spawn_bg_runs_a_configured_command_instead_of_claude() {
        // The end-to-end seam: a config file with its own hook, resolved and
        // executed. A replacement command names its own program, and a name
        // with spaces is one argument to it.
        let _guard = crate::core::attachments::ENV_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("argv.log");
        let tool = stub_claude(
            dir.path(),
            &format!(r#"printf '%s\n' "$@" > "{}""#, log.display()),
        );
        let config_file = dir.path().join("config.json");
        std::fs::write(
            &config_file,
            serde_json::json!({
                "commands": {
                    "queue-watcher": format!("{tool} dispatch --task {{id}} --label {{name}}"),
                }
            })
            .to_string(),
        )
        .unwrap();
        unsafe { std::env::set_var("MESA_CONFIG_FILE", &config_file) };
        let spawned = spawn_bg(
            config::TODO_WATCHER,
            dir.path().to_str().unwrap(),
            Some(42),
            Some("mesa: a name with spaces"),
            None,
            None,
            &config::Prompts::default(),
        );
        // Untouched actions still fall through to the built-in default.
        let fallback = script_for(config::INBOX_WATCHER, Some(7), Some("n"), None).unwrap();
        unsafe { std::env::remove_var("MESA_CONFIG_FILE") };
        assert_eq!(spawned, Ok(None));
        assert_eq!(
            std::fs::read_to_string(&log).unwrap(),
            "dispatch\n--task\n42\n--label\nmesa: a name with spaces\n"
        );
        assert!(
            fallback.contains(" -p ") && fallback.contains("--json-schema"),
            "{fallback:?}"
        );
        assert!(!fallback.contains("--bg"), "{fallback:?}");
    }

    #[test]
    fn spawn_bg_surfaces_a_broken_config_before_running_anything() {
        let _guard = crate::core::attachments::ENV_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir().unwrap();
        let config_file = dir.path().join("config.json");
        std::fs::write(&config_file, "{ not json").unwrap();
        unsafe { std::env::set_var("MESA_CONFIG_FILE", &config_file) };
        let broken = script_for(config::TODO_WATCHER, Some(1), Some("n"), None);
        std::fs::write(
            &config_file,
            r#"{"commands": {"queue-watcher": "tool {oops}"}}"#,
        )
        .unwrap();
        let bad_placeholder = script_for(config::TODO_WATCHER, Some(1), Some("n"), None);
        unsafe { std::env::remove_var("MESA_CONFIG_FILE") };
        assert!(
            broken.unwrap_err().contains("malformed mesa config"),
            "a broken config must not read as unconfigured"
        );
        let err = bad_placeholder.unwrap_err();
        assert!(err.contains("{oops}"), "{err}");
    }

    #[test]
    fn spawn_bg_passes_name_flag_before_prompt_separator() {
        // The queue-watcher default names its model (naru task 2273), so
        // `--model opus` is there; what this pins is `--name` landing before
        // the `--`.
        let dir = tempfile::tempdir().unwrap();
        let bin = stub_claude(
            dir.path(),
            r#"[ "$1" = "--bg" ] && [ "$2" = "--model" ] && [ "$3" = "opus" ] &&
              [ "$4" = "--name" ] && [ "$5" = "proj: do the thing" ] && [ "$6" = "--" ] ||
              { echo "bad argv: $*" >&2; exit 1; }
echo "backgrounded · cf0c3945 · proj: do the thing""#,
        );
        let script = default_script(
            config::TODO_WATCHER,
            &bin,
            Some(1),
            Some("proj: do the thing"),
            None,
        );
        let id = run_script(&script, dir.path().to_str().unwrap()).unwrap();
        assert_eq!(id.as_deref(), Some("cf0c3945"));
    }

    #[test]
    fn a_hook_runs_under_bash_with_its_values_in_place() {
        // A multi-line value runs under bash — so `cd`, `export` and a
        // conditional all work — with each `{placeholder}` already quoted
        // into the text.
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("script.log");
        let template = format!(
            "set -euo pipefail\n\
             printf '%s|%s|%s\\n' {{id}} {{name}} \"$(pwd)\" > {}\n\
             echo \"backgrounded · 5c819700 · {{name}}\"",
            log.display()
        );
        let script = config::resolve(
            config::TODO_WATCHER,
            &template,
            &config::Vars {
                id: Some(9),
                name: Some("A: do the thing"),
                ..Default::default()
            },
        )
        .unwrap();
        let dir_path = std::fs::canonicalize(dir.path()).unwrap();
        let id = run_script(&script, dir_path.to_str().unwrap()).unwrap();
        assert_eq!(id.as_deref(), Some("5c819700"));
        assert_eq!(
            std::fs::read_to_string(&log).unwrap(),
            format!("9|A: do the thing|{}\n", dir_path.display())
        );
    }

    #[test]
    fn spawn_script_never_parses_an_untrusted_value_as_shell() {
        // The whole safety claim: the value *is* in the script text now, but
        // as a quoted string literal, and it reaches the program as exactly
        // one argument with nothing in it executed. Every one of these runs
        // through a real `bash -c`, in the two positions a hook author writes.
        let dir = tempfile::tempdir().unwrap();
        let pwned = dir.path().join("pwned");
        for hostile in [
            format!("\"; touch {} #", pwned.display()),
            format!("`touch {}`", pwned.display()),
            format!("$(touch {})", pwned.display()),
            format!("'; touch {}; '", pwned.display()),
            "it's a name".to_string(),
            "a name with spaces and a \"quote\"".to_string(),
            format!("one line\ntouch {}", pwned.display()),
            "trailing backslash \\".to_string(),
        ] {
            let log = dir.path().join("name.log");
            let vars = config::Vars {
                id: Some(1),
                name: Some(&hostile),
                ..Default::default()
            };
            for position in ["{name}", "\"{name}\""] {
                let template = format!("set -eu\nprintf '%s' {position} > {}", log.display());
                let script = config::resolve(config::TODO_WATCHER, &template, &vars).unwrap();
                run_script(&script, dir.path().to_str().unwrap()).unwrap();
                assert!(!pwned.exists(), "the injected command ran: {hostile:?}");
                assert_eq!(
                    std::fs::read_to_string(&log).unwrap(),
                    hostile,
                    "{position}"
                );
            }
        }
    }

    #[test]
    fn spawn_script_reads_an_absent_value_as_the_empty_string() {
        // No name on this call, and queue-watcher never offers a prompt at
        // all: the slot is `''`, one empty argument, under `set -u` too.
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("empty.log");
        let template = format!(
            "set -u\nprintf '[%s][%s]' {{name}} \"{{name}}\" > {}",
            log.display()
        );
        let script = config::resolve(
            config::TODO_WATCHER,
            &template,
            &config::Vars {
                id: Some(1),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(script.contains("printf '[%s][%s]' '' \"\""), "{script}");
        run_script(&script, dir.path().to_str().unwrap()).unwrap();
        assert_eq!(std::fs::read_to_string(&log).unwrap(), "[][]");
    }

    #[test]
    fn spawn_script_reports_no_receipt_and_a_nonzero_exit_like_a_one_liner() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().to_str().unwrap();
        assert_eq!(run_script("echo starting\necho done", path), Ok(None));
        let err = run_script("echo nope >&2\nexit 4", path).unwrap_err();
        assert!(err.contains("nope"), "{err}");
    }

    #[test]
    fn spawn_bg_runs_a_configured_script() {
        // End to end through the config file: a multi-line queue-watcher value
        // is run under bash, and its receipt parsed exactly as a one-line
        // command's would be.
        let _guard = crate::core::attachments::ENV_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("spawn.log");
        let config_file = dir.path().join("config.json");
        std::fs::write(
            &config_file,
            serde_json::json!({
                "commands": {
                    "queue-watcher": format!(
                        "cd \"$(pwd)\"\nexport PICKED=yes\nprintf '%s|%s\\n' \"$PICKED\" \"{{name}}\" > {}\necho 'backgrounded · 5c819701'",
                        log.display()
                    ),
                }
            })
            .to_string(),
        )
        .unwrap();
        unsafe { std::env::set_var("MESA_CONFIG_FILE", &config_file) };
        let spawned = spawn_bg(
            config::TODO_WATCHER,
            dir.path().to_str().unwrap(),
            Some(1),
            Some("look at the tests"),
            None,
            None,
            &config::Prompts::default(),
        );
        unsafe { std::env::remove_var("MESA_CONFIG_FILE") };
        assert_eq!(spawned, Ok(Some("5c819701".to_string())));
        assert_eq!(
            std::fs::read_to_string(&log).unwrap(),
            "yes|look at the tests\n"
        );
    }

    // ---- liveness enrichment (mesa task 802) ----------------------------

    /// macOS-style `ps -A -o pid=,ppid=,etime=,comm=,args=`: right-aligned
    /// pids, an absolute `comm` (truncated to 16 chars once it is not the
    /// last column) and the full command line after it. Linux prints a bare
    /// `zsh`; both must count.
    const PS_OUTPUT: &str = "\
  501     1 01-00:27:14 /sbin/launchd    /sbin/launchd
86593     1    02:13:04 /Applications/Cl /Applications/Claude.app/Contents/MacOS/claude
86601 86593       03:20 /usr/bin/caffein /usr/bin/caffeinate -i
86602 86593       01:05 /bin/zsh         /bin/zsh -c ls -la /repo
86603 86593       00:07 /bin/zsh         /bin/zsh -c cargo test
86610 86593       04:00 node             node server.js
90001     1    09:09:09 bash             bash
";

    #[test]
    fn close_guard_excludes_the_callers_own_shell() {
        let table = parse_proc_table(
            "100 1 01:00 claude claude\n\
             101 100 00:05 /bin/zsh /bin/zsh -c naru task update 1 --status done\n\
             102 101 00:01 naru naru task update 1 --status done\n\
             103 100 00:30 /bin/zsh /bin/zsh -c sleep 300\n",
        );
        let caller = ancestor_pids(&table, 102);
        assert_eq!(caller, vec![102, 101, 100, 1]);
        let shells = blocking_shells(100, &table, &caller);
        assert_eq!(shells.len(), 1);
        assert_eq!(shells[0].0, 103);
        assert_eq!(blocking_shells(100, &table, &[]).len(), 2);
    }

    #[test]
    fn a_subagent_running_task_update_is_the_caller() {
        let closing = serde_json::json!({"type":"assistant","message":{"content":[
            {"type":"tool_use","name":"Bash","input":{"command":"naru task update 7 --status done"}}]}});
        let other = serde_json::json!({"type":"assistant","message":{"content":[
            {"type":"tool_use","name":"Bash","input":{"command":"cargo test"}}]}});
        let text = serde_json::json!({"type":"assistant","message":{"content":[
            {"type":"text","text":"task update"}]}});
        let user = serde_json::json!({"type":"user","message":{"content":"task update"}});
        let sibling = serde_json::json!({"type":"assistant","message":{"content":[
            {"type":"tool_use","name":"Bash","input":{"command":"naru task update 8 --status in_progress"}}]}});
        let other_id = serde_json::json!({"type":"assistant","message":{"content":[
            {"type":"tool_use","name":"Bash","input":{"command":"naru task update 77 --status done"}}]}});
        assert!(is_closing_subagent(&closing, 7));
        assert!(!is_closing_subagent(&closing, 8));
        assert!(!is_closing_subagent(&sibling, 8));
        assert!(!is_closing_subagent(&sibling, 7));
        assert!(!is_closing_subagent(&other_id, 7));
        assert!(!is_closing_subagent(&other, 7));
        assert!(!is_closing_subagent(&text, 7));
        assert!(!is_closing_subagent(&user, 7));
    }

    #[test]
    fn shell_display_unwraps_the_snapshot_wrapper() {
        let wrapped = "/bin/zsh -c source /Users/x/.claude/shell-snapshots/snapshot-zsh-1.sh 2>/dev/null || true && setopt NO_EXTENDED_GLOB && eval 'cargo test -- --nocapture' < /dev/null && pwd -P >| /tmp/cwd";
        assert_eq!(shell_display(wrapped), "cargo test -- --nocapture");
        let dq = "zsh -c source /h/.claude/shell-snapshots/s.sh && eval \"sleep 300\" < /dev/null";
        assert_eq!(shell_display(dq), "sleep 300");
        assert_eq!(
            shell_display("/bin/zsh -c sleep 300"),
            "/bin/zsh -c sleep 300"
        );
        assert_eq!(shell_display(&"x".repeat(300)).chars().count(), 120);
    }

    #[test]
    fn close_refusal_lists_each_blocker_and_the_way_out() {
        let b = CloseBlockers {
            shells: vec![(4242, "x".repeat(300))],
            subagents: vec![("agent-abc".into(), "explorer".into(), "scan".into())],
        };
        let msg = b.refusal_message();
        assert!(msg.contains("TaskStop abc"));
        assert!(!msg.contains("agent-abc"));
        assert!(msg.contains("shell pid 4242"));
        assert!(msg.contains("kill 4242"));
        assert!(!msg.contains(&"x".repeat(121)));
        assert!(msg.contains("then re-run this close"), "{msg}");
        assert!(msg.ends_with("or pass --force \"<reason>\" to close anyway"));
        assert_eq!(b.summary(), "1 shell(s), 1 subagent(s)");
        assert!(CloseBlockers::default().is_empty());
    }

    /// The count half of [`shell_children`], which is what `live_shells` is.
    fn shell_count(pid: i64, table: &[ProcRow]) -> usize {
        shell_children(pid, table, SystemTime::now()).len()
    }

    #[test]
    fn counts_only_allowlisted_shell_children() {
        let table = parse_proc_table(PS_OUTPUT);
        // Two zsh children; caffeinate (every working session has one) and
        // node are not work, and an unrelated top-level bash is not a child.
        assert_eq!(shell_count(86593, &table), 2);
        // A session with no children at all, and a pid nothing reports.
        assert_eq!(shell_count(86610, &table), 0);
        assert_eq!(shell_count(4242, &table), 0);
        // Every row survived the padded numeric columns `ps` actually emits —
        // a per-character split drops the padded ones and reports 0 shells on
        // a real machine while a single-spaced fixture passes (caught by
        // queue-watcher-check.sh, not by this test's shell rows).
        assert_eq!(table.len(), 7);
        assert_eq!(shell_count(1, &table), 1); // the top-level bash
    }

    /// The card each shell child renders as (mesa task 1277): the **command
    /// line**, not the program every Bash call shares, and a start time
    /// counted back from `etime` against the caller's own `now`.
    #[test]
    fn a_shell_child_is_named_by_its_command_line_and_dated_by_etime() {
        let table = parse_proc_table(PS_OUTPUT);
        let now = SystemTime::now();
        let children = shell_children(86593, &table, now);
        assert_eq!(children.len(), 2);
        assert_eq!(children[0].name, "/bin/zsh -c ls -la /repo");
        assert_eq!(children[1].name, "/bin/zsh -c cargo test");
        assert!(children.iter().all(|c| c.kind == AgentChildKind::Shell));
        assert!(children.iter().all(|c| c.state == AgentChildState::Running));
        // A running Bash call has produced nothing to show, and holds no
        // context window of its own.
        assert!(children.iter().all(|c| c.detail.is_none()));
        assert!(children.iter().all(|c| c.context_tokens.is_none()));
        // …and no id (mesa task 1278): a `ps` row carries nothing
        // transcript-derived, so a shell's whole identity is the command
        // line above. The pane a card opens keys itself off that.
        assert!(children.iter().all(|c| c.id.is_none()));
        // 01:05 ago and 00:07 ago, on mesa's own stored-timestamp clock.
        assert_eq!(children[0].started_at, started_ago(now, 65));
        assert_eq!(children[1].started_at, started_ago(now, 7));
        assert!(children[0].started_at < children[1].started_at);
    }

    #[test]
    fn etime_parses_every_shape_ps_prints() {
        assert_eq!(parse_etime("00:07"), Some(7));
        assert_eq!(parse_etime("01:05"), Some(65));
        assert_eq!(parse_etime("02:13:04"), Some(7_984));
        assert_eq!(parse_etime("01-00:27:14"), Some(88_034));
        // Anything else costs the row its start time, never the row itself.
        assert_eq!(parse_etime("-"), None);
        assert_eq!(parse_etime("7"), None);
        assert_eq!(parse_etime("a:b"), None);
    }

    #[test]
    fn proc_table_parse_is_lenient_and_basename_matched() {
        // Garbage lines are skipped rather than failing the whole probe, and
        // a bare `bash` (Linux `comm`) counts the same as `/bin/bash`.
        let table = parse_proc_table(
            "nope\n\n123 456 00:01 /bin/bash /bin/bash -c x\n789 456 00:02 bash bash\nx y z zsh zsh\n",
        );
        assert_eq!(table.len(), 2);
        assert_eq!(shell_count(456, &table), 2);
        // A row with no argv column at all is named by its program rather
        // than dropped.
        assert_eq!(
            shell_children(456, &table, SystemTime::now())[1].name,
            "bash"
        );
        assert!(parse_proc_table("").is_empty());
    }

    #[test]
    fn a_process_is_not_its_own_shell_child() {
        // A self-parenting row (pid 1's ppid is itself on some systems) must
        // not make a session look busy.
        let table = parse_proc_table("7 7 00:01 /bin/zsh /bin/zsh -c true\n");
        assert_eq!(shell_count(7, &table), 0);
    }

    /// What `live_subagents` counts: the **running** children only.
    fn live_subagents(root: &Path, session_id: &str, now: SystemTime) -> u32 {
        subagent_children(root, session_id, now, None)
            .iter()
            .filter(|child| child.state == AgentChildState::Running)
            .count() as u32
    }

    #[test]
    fn counts_subagent_transcripts_by_recent_mtime() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let session = "e34b8ed9-d391-4797-9d39-546d5b463357";
        let subagents = root.join("-Users-x-proj").join(session).join("subagents");
        std::fs::create_dir_all(&subagents).unwrap();
        std::fs::write(subagents.join("agent-1.jsonl"), "{}").unwrap();
        std::fs::write(subagents.join("agent-2.jsonl"), "{}").unwrap();
        // Not a transcript, and a *different* session's transcript.
        std::fs::write(subagents.join("notes.txt"), "x").unwrap();
        let other = root
            .join("-Users-x-other")
            .join("someone-else")
            .join("subagents");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("agent-9.jsonl"), "{}").unwrap();

        let now = SystemTime::now();
        assert_eq!(live_subagents(root, session, now), 2);
        // Same files, read from far enough in the future that every mtime is
        // older than the shared cc::ACTIVE_SECS window: nothing is live.
        let later = now + std::time::Duration::from_secs(cc::ACTIVE_SECS as u64 + 10);
        assert_eq!(live_subagents(root, session, later), 0);
        // A stale one is not listed as a card either — the window is what
        // makes a finished subagent eventually drop off.
        assert!(subagent_children(root, session, later, None).is_empty());
        // Unknown session, and a projects dir that isn't there at all.
        assert_eq!(live_subagents(root, "no-such-session", now), 0);
        assert_eq!(live_subagents(&root.join("gone"), session, now), 0);
    }

    #[test]
    fn a_fresh_subagent_that_ended_its_turn_is_not_live() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let session = "e34b8ed9-d391-4797-9d39-546d5b463357";
        let subagents = root.join("-Users-x-proj").join(session).join("subagents");
        std::fs::create_dir_all(&subagents).unwrap();
        let user = r#"{"type":"user","message":{"role":"user","content":"go"}}"#;
        let done = r#"{"type":"assistant","message":{"stop_reason":"end_turn"}}"#;
        let tool = r#"{"type":"assistant","message":{"stop_reason":"tool_use"}}"#;
        let now = SystemTime::now();

        // The last line is the subagent's final report: finished, not live.
        let path = subagents.join("agent-1.jsonl");
        std::fs::write(&path, format!("{user}\n{done}\n\n")).unwrap();
        assert_eq!(live_subagents(root, session, now), 0);
        // ...but it is still a card, marked finished, until its mtime falls
        // out of the window (mesa task 1277).
        let children = subagent_children(root, session, now, None);
        assert_eq!(children.len(), 1);
        assert_eq!(children[0].state, AgentChildState::Finished);

        // An end_turn earlier in the file, but a tool call last: still live.
        std::fs::write(&path, format!("{user}\n{done}\n{tool}\n")).unwrap();
        assert_eq!(live_subagents(root, session, now), 1);
        assert_eq!(
            subagent_children(root, session, now, None)[0].state,
            AgentChildState::Running
        );
    }

    /// A subagent's card (mesa task 1277): named by the `.meta.json`
    /// sidecar's `agentType`, dated by the transcript's first timestamp, and
    /// carrying the last thing it did plus the context it holds.
    #[test]
    fn a_subagent_child_reads_its_sidecar_and_its_transcript() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let session = "e34b8ed9-d391-4797-9d39-546d5b463357";
        let subagents = root.join("-Users-x-proj").join(session).join("subagents");
        std::fs::create_dir_all(&subagents).unwrap();
        let path = subagents.join("agent-9f3a.jsonl");
        std::fs::write(
            &path,
            concat!(
                r#"{"type":"user","timestamp":"2026-09-21T13:00:15.500Z","message":{"role":"user","content":"go"}}"#,
                "\n",
                r#"{"type":"assistant","timestamp":"2026-09-21T13:00:20.000Z","message":{"stop_reason":"tool_use","usage":{"input_tokens":10,"cache_read_input_tokens":4000,"cache_creation_input_tokens":90},"content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"ls"}}]}}"#,
                "\n",
            ),
        )
        .unwrap();
        std::fs::write(
            subagents.join("agent-9f3a.meta.json"),
            r#"{"agentType":"diff-reviewer","description":"review","spawnDepth":1}"#,
        )
        .unwrap();

        let now = SystemTime::now();
        let children = subagent_children(root, session, now, None);
        assert_eq!(children.len(), 1);
        let child = &children[0];
        assert_eq!(child.kind, AgentChildKind::Subagent);
        assert_eq!(child.name, "diff-reviewer");
        assert_eq!(child.state, AgentChildState::Running);
        // No prose on that line, so the tool it called is what it last did.
        assert_eq!(child.detail.as_deref(), Some("Bash"));
        assert_eq!(child.context_tokens, Some(4100));
        assert_eq!(child.started_at.as_deref(), Some("2026-09-21 13:00:15"));

        // A missing sidecar costs the card its label, never the card: the
        // file stem stands in.
        std::fs::remove_file(subagents.join("agent-9f3a.meta.json")).unwrap();
        assert_eq!(
            subagent_children(root, session, now, None)[0].name,
            "agent-9f3a"
        );
        // ...and so does an unparseable one.
        std::fs::write(subagents.join("agent-9f3a.meta.json"), "{ not json").unwrap();
        assert_eq!(
            subagent_children(root, session, now, None)[0].name,
            "agent-9f3a"
        );
    }

    #[test]
    fn enrichment_fails_open_and_never_errors() {
        // No projects dir on disk and pids that don't exist: the counts are
        // simply 0 and the session list is still returned intact.
        let _guard = crate::core::attachments::ENV_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir().unwrap();
        unsafe { std::env::set_var("MESA_CC_PROJECTS_DIR", dir.path().join("absent")) };
        let bin = stub_claude(dir.path(), &format!("cat <<'JSON'\n{SESSIONS_JSON}\nJSON"));
        let sessions = list_sessions(&bin);
        unsafe { std::env::remove_var("MESA_CC_PROJECTS_DIR") };
        let sessions = sessions.unwrap();
        assert_eq!(sessions.len(), 2);
        // A missing projects dir is 0 subagents, not an Err. (`live_shells`
        // is asserted only through the pure counter above — these synthetic
        // pids could belong to anything on the machine running the tests.)
        assert!(sessions.iter().all(|s| s.live_subagents == 0));
        // Same rule for the pulse: no transcript to read is silence, not an
        // Err — the queue watcher reads this list.
        assert!(sessions.iter().all(|s| s.last_response.is_none()));
        assert!(sessions.iter().all(|s| s.context_tokens.is_none()));
        // Nothing to list either — an empty list, never a missing key.
        assert!(sessions.iter().all(|s| s.children.is_empty()));
    }

    #[test]
    fn liveness_counts_serialize_camel_case_and_default_when_absent() {
        // The CLI payload never carries these — parsing must not require them
        // — but the web UI reads them as `liveShells`/`liveSubagents`, and the
        // pulse pair as `lastResponse`/`contextTokens`.
        let sessions = parse_sessions(SESSIONS_JSON.as_bytes()).unwrap();
        assert_eq!(sessions[0].live_shells, 0);
        assert_eq!(sessions[0].live_subagents, 0);
        assert_eq!(sessions[0].last_response, None);
        assert_eq!(sessions[0].context_tokens, None);
        let mut session = sessions[1].clone();
        session.live_shells = 3;
        session.live_subagents = 1;
        session.last_response = Some("on it".into());
        session.context_tokens = Some(6000);
        let json = serde_json::to_value(&session).unwrap();
        assert_eq!(json["liveShells"], 3);
        assert_eq!(json["liveSubagents"], 1);
        assert_eq!(json["lastResponse"], "on it");
        assert_eq!(json["contextTokens"], 6000);
        // `children` is always on the wire, empty when nothing is live — the
        // page renders a list, not an optional one (mesa task 1277).
        assert_eq!(json["children"], serde_json::json!([]));
        session.children = vec![AgentChild {
            id: Some("agent-implementer-1a2b3c".into()),
            kind: AgentChildKind::Subagent,
            name: "implementer".into(),
            detail: Some("Edit".into()),
            started_at: Some("2026-09-21 13:00:15".into()),
            context_tokens: Some(4100),
            model: Some("claude-sonnet-5".into()),
            description: None,
            command: None,
            state: AgentChildState::Finished,
        }];
        let json = serde_json::to_value(&session).unwrap();
        assert_eq!(json["children"][0]["kind"], "subagent");
        assert_eq!(json["children"][0]["state"], "finished");
        assert_eq!(json["children"][0]["startedAt"], "2026-09-21 13:00:15");
        assert_eq!(json["children"][0]["contextTokens"], 4100);
        // The pane id (mesa task 1278): the transcript stem for a subagent,
        // and explicitly null — not absent — for a shell, which has none.
        assert_eq!(json["children"][0]["id"], "agent-implementer-1a2b3c");
    }

    fn shell_at(started_at: Option<&str>) -> AgentChild {
        AgentChild {
            id: None,
            kind: AgentChildKind::Shell,
            name: "/bin/zsh -c source snapshot && eval".into(),
            detail: None,
            started_at: started_at.map(str::to_string),
            context_tokens: None,
            model: None,
            description: None,
            command: None,
            state: AgentChildState::Running,
        }
    }

    fn call(command: &str) -> cc::PendingBash {
        cc::PendingBash {
            description: Some(format!("run {command}")),
            command: Some(command.to_string()),
            at: None,
        }
    }

    fn call_at(command: &str, at: i64) -> cc::PendingBash {
        cc::PendingBash {
            at: Some(at),
            ..call(command)
        }
    }

    /// A shell in a running subagent while the session has a pending call of
    /// its own: both pools feed the pairing, ordered by dispatch time.
    #[test]
    fn pools_session_and_subagent_pending_calls_by_dispatch_time() {
        let pooled = pool_pending(
            vec![call_at("session-late", 200)],
            vec![call_at("sub-early", 100), call("no-stamp")],
        );
        let names: Vec<_> = pooled
            .iter()
            .map(|c| c.command.as_deref().unwrap())
            .collect();
        assert_eq!(names, ["sub-early", "session-late", "no-stamp"]);

        let mut shells = vec![
            shell_at(Some("2026-09-28 10:00:30")),
            shell_at(Some("2026-09-28 10:00:10")),
        ];
        pair_shells(
            &mut shells,
            &pool_pending(
                vec![call_at("session-late", 200)],
                vec![call_at("sub-early", 100)],
            ),
        );
        assert_eq!(
            shells[1].command.as_deref(),
            Some("sub-early"),
            "older shell"
        );
        assert_eq!(shells[0].command.as_deref(), Some("session-late"));
    }

    /// Mesa task 1484: the oldest shell takes the oldest of the newest N
    /// pending calls; surplus older calls and unmatched shells stay unpaired.
    #[test]
    fn pairs_shells_oldest_first_with_the_newest_pending_calls() {
        let mut shells = vec![
            shell_at(Some("2026-09-28 10:00:30")),
            shell_at(Some("2026-09-28 10:00:10")),
        ];
        pair_shells(&mut shells, &[call("stale"), call("first"), call("second")]);
        assert_eq!(shells[1].command.as_deref(), Some("first"), "older shell");
        assert_eq!(shells[0].command.as_deref(), Some("second"));
        assert_eq!(shells[1].description.as_deref(), Some("run first"));

        let mut more_shells = vec![shell_at(Some("2026-09-28 10:00:10")), shell_at(None)];
        pair_shells(&mut more_shells, &[call("only")]);
        assert_eq!(more_shells[0].command.as_deref(), Some("only"));
        assert_eq!(more_shells[1].command, None, "no call left for the rest");
    }

    /// Mesa task 1505: a background call stays pending after its launch
    /// result, so the long-lived shell pairs with it even beside a newer
    /// foreground call.
    #[test]
    fn a_background_call_pairs_with_its_long_lived_shell() {
        let mut shells = vec![
            shell_at(Some("2026-09-28 10:00:10")),
            shell_at(Some("2026-09-28 10:05:00")),
        ];
        pair_shells(
            &mut shells,
            &[call_at("sleep 1200", 100), call_at("cargo test", 400)],
        );
        assert_eq!(shells[0].command.as_deref(), Some("sleep 1200"));
        assert_eq!(shells[1].command.as_deref(), Some("cargo test"));
    }

    #[test]
    fn a_subagent_child_carries_its_sidecar_description() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("agent-x1.jsonl");
        std::fs::write(&path, "").unwrap();
        std::fs::write(
            dir.path().join("agent-x1.meta.json"),
            r#"{"agentType":"implementer","description":"Replace fold arrows"}"#,
        )
        .unwrap();
        let child = subagent_child(&path);
        assert_eq!(child.name, "implementer");
        assert_eq!(child.description.as_deref(), Some("Replace fold arrows"));
    }

    #[test]
    fn failures_surface_stderr() {
        let dir = tempfile::tempdir().unwrap();
        let bin = stub_claude(dir.path(), r#"echo "kaboom" >&2; exit 3"#);
        let err = list_sessions(&bin).unwrap_err();
        assert!(err.contains("kaboom"), "{err}");
        let missing = list_sessions("/nonexistent/claude").unwrap_err();
        assert!(missing.contains("failed to run claude"), "{missing}");
    }

    /// The delegate verdict (mesa task 1359): an ended turn never runs; a
    /// pending tool call runs for up to 30 minutes of silence; anything else
    /// only inside the Agents panel's own freshness window.
    #[test]
    fn delegate_running_holds_a_pending_tool_call_for_thirty_minutes() {
        let rec =
            |stop: &str| serde_json::json!({"type": "assistant", "message": {"stop_reason": stop}});
        let result = serde_json::json!({"type": "user", "message": {"content": "tool_result"}});
        assert!(!delegate_running(0, Some(&rec("end_turn"))));
        assert!(delegate_running(
            cc::ACTIVE_SECS + 1,
            Some(&rec("tool_use"))
        ));
        assert!(delegate_running(
            DELEGATE_TOOL_CALL_SECS,
            Some(&rec("tool_use"))
        ));
        assert!(!delegate_running(
            DELEGATE_TOOL_CALL_SECS + 1,
            Some(&rec("tool_use"))
        ));
        // A tool_result already followed: the old rule.
        assert!(delegate_running(cc::ACTIVE_SECS, Some(&result)));
        assert!(!delegate_running(cc::ACTIVE_SECS + 1, Some(&result)));
        assert!(delegate_running(0, None));
        assert!(!delegate_running(cc::ACTIVE_SECS + 1, None));
    }

    /// The walk half reads the real transcript tail, keeps only running
    /// delegates of the named session, and never a finished one.
    #[test]
    fn running_delegates_reads_the_transcript_tail() {
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("-slug").join("sess-1").join("subagents");
        std::fs::create_dir_all(&sub).unwrap();
        let tool_use = r#"{"type":"assistant","message":{"stop_reason":"tool_use"}}"#;
        let end_turn = r#"{"type":"assistant","message":{"stop_reason":"end_turn"}}"#;
        std::fs::write(sub.join("agent-busy.jsonl"), format!("{tool_use}\n")).unwrap();
        std::fs::write(
            sub.join("agent-done.jsonl"),
            format!("{tool_use}\n{end_turn}\n"),
        )
        .unwrap();
        std::fs::write(sub.join("agent-busy.meta.json"), r#"{"agentType":"crash"}"#).unwrap();
        let now = SystemTime::now();
        let running = running_delegates(dir.path(), "sess-1", now);
        assert_eq!(running.len(), 1, "{running:?}");
        assert_eq!(running[0].name, "crash");
        assert_eq!(running[0].id.as_deref(), Some("agent-busy"));
        // Forty minutes on, the pending call is past its window too.
        let later = now + std::time::Duration::from_secs(40 * 60);
        assert!(running_delegates(dir.path(), "sess-1", later).is_empty());
        assert!(running_delegates(dir.path(), "sess-2", now).is_empty());
    }

    /// Mesa task 1612: a subagent silent past `cc::ACTIVE_SECS` inside a
    /// pending tool call is still a running child and its Bash call is still
    /// in the pairing pool; one that finished is neither.
    #[test]
    fn a_long_running_subagent_stays_listed_and_pooled() {
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("-slug").join("sess-1").join("subagents");
        std::fs::create_dir_all(&sub).unwrap();
        let call = r#"{"type":"assistant","message":{"stop_reason":"tool_use","content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"sleep 600","description":"Waiting"}}]}}"#;
        let end_turn = r#"{"type":"assistant","message":{"stop_reason":"end_turn"}}"#;
        std::fs::write(sub.join("agent-busy.jsonl"), format!("{call}\n")).unwrap();
        std::fs::write(
            sub.join("agent-done.jsonl"),
            format!("{call}\n{end_turn}\n"),
        )
        .unwrap();
        let now = SystemTime::now();
        // Fresh: both cards list (a finished one lingers), only busy pools.
        assert_eq!(subagent_children(dir.path(), "sess-1", now, None).len(), 2);
        // Ten minutes of silence: only the pending-call one remains.
        let later = now + std::time::Duration::from_secs(10 * 60);
        let kids = subagent_children(dir.path(), "sess-1", later, None);
        assert_eq!(kids.len(), 1, "{kids:?}");
        assert_eq!(kids[0].id.as_deref(), Some("agent-busy"));
        let pending = subagent_pending(dir.path(), "sess-1", later, None);
        assert_eq!(pending.len(), 1, "{pending:?}");
        assert_eq!(pending[0].command.as_deref(), Some("sleep 600"));
    }

    const BASH_CALL: &str = r#"{"type":"assistant","message":{"stop_reason":"tool_use","content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"sleep 600","description":"Waiting"}}]}}"#;
    const READ_CALL: &str = r#"{"type":"assistant","message":{"stop_reason":"tool_use","content":[{"type":"tool_use","id":"t1","name":"Read","input":{"file_path":"/x"}}]}}"#;
    const TOOL_RESULT: &str =
        r#"{"type":"user","message":{"role":"user","content":"Exit code 144"}}"#;
    const END_TURN: &str = r#"{"type":"assistant","message":{"stop_reason":"end_turn"}}"#;

    /// A subagent transcript with `body`, its mtime set to `at`.
    fn sub_file(dir: &Path, name: &str, body: &str, at: SystemTime) -> std::path::PathBuf {
        let sub = dir.join("-slug").join("sess-1").join("subagents");
        std::fs::create_dir_all(&sub).unwrap();
        let path = sub.join(format!("{name}.jsonl"));
        std::fs::write(&path, body).unwrap();
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(at)
            .unwrap();
        path
    }

    fn secs_ago(now: SystemTime, secs: u64) -> SystemTime {
        now - std::time::Duration::from_secs(secs)
    }

    fn live(started_at_secs: Option<i64>, shells: u32, waiting: bool) -> SessionLiveness {
        SessionLiveness {
            started_at_secs,
            shells,
            waiting,
        }
    }

    #[test]
    fn a_subagent_written_before_the_session_started_is_orphaned_unless_it_ended_its_turn() {
        let rec = |s: &str| serde_json::from_str::<serde_json::Value>(s).unwrap();
        for last in [BASH_CALL, TOOL_RESULT] {
            let last = rec(last);
            assert!(orphaned(Some(1000), 999, Some(&last)), "{last}");
            // Written at or after the start: it belongs to this process.
            assert!(!orphaned(Some(1000), 1000, Some(&last)), "{last}");
            // No known start: nothing to compare against.
            assert!(!orphaned(None, 0, Some(&last)), "{last}");
        }
        assert!(!orphaned(Some(1000), 10, Some(&rec(END_TURN))));
        // An unreadable last record proves nothing: not orphaned.
        assert!(!orphaned(Some(1000), 10, None));
    }

    #[test]
    fn delegate_alive_drops_orphans_and_a_pending_bash_with_no_shell() {
        let dir = tempfile::tempdir().unwrap();
        let now = SystemTime::now();
        let old = (cc::ACTIVE_SECS + 10) as u64;
        let bash = sub_file(
            dir.path(),
            "agent-bash",
            &format!("{BASH_CALL}\n"),
            secs_ago(now, old),
        );
        let read = sub_file(
            dir.path(),
            "agent-read",
            &format!("{READ_CALL}\n"),
            secs_ago(now, old),
        );
        let age = old as i64;
        let alive = |lv: &SessionLiveness, path: &Path, body: &str| {
            let last = serde_json::from_str::<serde_json::Value>(body).unwrap();
            delegate_alive(Some(lv), path, now, age, Some(&last))
        };
        // Pending Bash, no shell, nobody waiting on a person: dead.
        assert!(!alive(&live(None, 0, false), &bash, BASH_CALL));
        // One live shell, a permission prompt, or a non-Bash call: the old rule.
        assert!(alive(&live(None, 1, false), &bash, BASH_CALL));
        assert!(alive(&live(None, 0, true), &bash, BASH_CALL));
        assert!(alive(&live(None, 0, false), &read, READ_CALL));
        // Inside the freshness window it is still alive.
        let last = serde_json::from_str::<serde_json::Value>(BASH_CALL).unwrap();
        assert!(delegate_alive(
            Some(&live(None, 0, false)),
            &bash,
            now,
            5,
            Some(&last)
        ));
        // Without a row, exactly delegate_running: 30 minutes.
        assert!(delegate_alive(None, &bash, now, age, Some(&last)));
        assert!(!delegate_alive(
            None,
            &bash,
            now,
            DELEGATE_TOOL_CALL_SECS + 1,
            Some(&last)
        ));
        // Orphaned wins over everything, whatever the age.
        let started = now.duration_since(UNIX_EPOCH).unwrap().as_secs() as i64;
        assert!(!alive(&live(Some(started), 1, true), &read, READ_CALL));
    }

    #[test]
    fn an_orphaned_subagent_is_listed_finished_and_counts_as_no_live_work() {
        let dir = tempfile::tempdir().unwrap();
        let now = SystemTime::now();
        sub_file(
            dir.path(),
            "agent-old",
            &format!("{BASH_CALL}\n"),
            secs_ago(now, 20),
        );
        sub_file(dir.path(), "agent-new", &format!("{BASH_CALL}\n"), now);
        let started = now.duration_since(UNIX_EPOCH).unwrap().as_secs() as i64 - 10;
        let lv = live(Some(started), 0, false);
        let mut kids = subagent_children(dir.path(), "sess-1", now, Some(&lv));
        kids.sort_by(|a, b| a.id.cmp(&b.id));
        assert_eq!(kids.len(), 2, "{kids:?}");
        assert_eq!(kids[0].id.as_deref(), Some("agent-new"));
        assert_eq!(kids[0].state, AgentChildState::Running);
        assert_eq!(kids[1].id.as_deref(), Some("agent-old"));
        assert_eq!(kids[1].state, AgentChildState::Finished);
        let pending = subagent_pending(dir.path(), "sess-1", now, Some(&lv));
        assert_eq!(pending.len(), 1, "{pending:?}");
    }

    #[test]
    fn subagent_health_names_orphans_and_sees_a_redispatch() {
        let dir = tempfile::tempdir().unwrap();
        let now = SystemTime::now();
        let mut session = watch_session(Some("working"), Some(1), vec![]);
        session.session_id = "sess-1".into();
        session.started_at = secs_ago(now, 600)
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64
            * 1000;
        let sub = |name: &str, body: &str, ago: u64| {
            let path = sub_file(dir.path(), name, body, secs_ago(now, ago));
            std::fs::write(
                path.with_extension("meta.json"),
                format!(r#"{{"agentType":"{name}"}}"#),
            )
            .unwrap();
        };
        sub("crash-a", &format!("{BASH_CALL}\n"), 3600);
        sub("crash-b", &format!("{TOOL_RESULT}\n"), 1200);
        sub("done", &format!("{END_TURN}\n"), 3000);
        sub("ancient", &format!("{BASH_CALL}\n"), 25 * 3600);
        let health = subagent_health_in(dir.path(), &session, now);
        assert_eq!(health.orphaned, vec!["crash-a", "crash-b"]);
        assert!(!health.redispatched);
        assert!(health.last_write.is_some());
        // A subagent written after the resume: redispatched.
        sub("fresh", &format!("{BASH_CALL}\n"), 30);
        let health = subagent_health_in(dir.path(), &session, now);
        assert!(health.redispatched);
        assert!(health.last_write.unwrap() >= secs_ago(now, 31));
        // Nothing on disk: empty, not an error.
        let empty = subagent_health_in(&dir.path().join("gone"), &session, now);
        assert_eq!(empty, SubagentHealth::default());
    }
}
