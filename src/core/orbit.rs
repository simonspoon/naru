//! The agent watcher's whole-machine feed (naru task 2540,
//! `docs/agent-watcher.md`): Naru's live voice, every running job — a task
//! being worked or a running workflow run — with its sub-agents, and
//! everything queued, each tagged with its project's colour.
//!
//! [`build`] is **pure**: the API handler reads the store, the Claude Code
//! session list and the watcher rows, and hands them over as [`Inputs`].
//! Nothing here is stored; every value is derived on each read.

use std::collections::{HashMap, HashSet};

use crate::core::Result;
use crate::core::cc;
use crate::core::receipt;
use crate::core::store::Store;
use crate::core::types::{
    AcceptanceTick, AgentOrbit, AgentSession, AgentWatchKind, AgentWatchRow, LiveRole, LiveSession,
    LiveTurn, OrbitAgent, OrbitJob, OrbitNaru, OrbitProject, OrbitQueued, OrbitTool, OrbitTurn,
    Project, Status, Task, TaskNote, TickStatus, Workflow, WorkflowRun, WorkflowStepStatus,
};

/// One colour per project, chosen by `project id % len` — so a project keeps
/// its colour however the list is ordered or filtered. Naru's own purple
/// (`#a371f7`, the centre) is deliberately not in it.
pub const PROJECT_COLORS: [&str; 8] = [
    "#3fb950", "#58a6ff", "#d29922", "#f778ba", "#f0883e", "#39c5cf", "#ff7b72", "#8ddb8c",
];
/// The colour of a workflow that belongs to no project.
pub const GLOBAL_COLOR: &str = "#8b949e";
/// An unfinished sub-agent silent this long reads `waiting`, not `working`
/// (the agent watcher's `QUIET_GAP_S`).
pub const QUIET_SECS: i64 = 60;
/// An unplayed Naru turn younger than this means the voice is `speaking`;
/// an older one was never played (no browser held the conversation).
pub const SPEAKING_SECS: i64 = 30;
/// A node carries the tool calls it started this recently (naru task 2568):
/// enough to span a few 5 s polls, so the page sees each call at least once.
pub const TOOL_SECS: i64 = 30;
/// At most this many of them per node, the newest kept.
pub const TOOL_MAX: usize = 24;

/// A watcher row's tool calls started in the last [`TOOL_SECS`], oldest
/// first, the newest [`TOOL_MAX`] kept.
fn recent_tools<'a>(rows: impl Iterator<Item = &'a AgentWatchRow>, now: i64) -> Vec<OrbitTool> {
    let mut tools: Vec<OrbitTool> = rows
        .flat_map(|r| &r.tools)
        .filter(|(at, ..)| now - at <= TOOL_SECS)
        .map(|(at, _, name, summary, error)| OrbitTool {
            at: *at,
            name: name.clone(),
            summary: summary.clone(),
            error: *error,
        })
        .collect();
    tools.sort_by_key(|t| t.at);
    tools.drain(..tools.len().saturating_sub(TOOL_MAX));
    tools
}

/// The session's own watcher row (its main thread).
fn session_row<'a>(
    rows: &'a [AgentWatchRow],
    session_id: &'a str,
) -> impl Iterator<Item = &'a AgentWatchRow> + 'a {
    rows.iter()
        .filter(move |r| r.kind == AgentWatchKind::Session && r.session_id == session_id)
}

/// The project's colour (see [`PROJECT_COLORS`]).
pub fn project_color(project_id: i64) -> &'static str {
    PROJECT_COLORS[project_id.rem_euclid(PROJECT_COLORS.len() as i64) as usize]
}

/// Everything [`build`] reads.
pub struct Inputs {
    pub now: i64,
    /// Visible projects, in list order.
    pub projects: Vec<Project>,
    /// Every task of a visible project.
    pub tasks: Vec<Task>,
    /// Visible workflows.
    pub workflows: Vec<Workflow>,
    /// `running` workflow runs, each with its workflow's runnable node count
    /// (every node but `comment`).
    pub runs: Vec<(WorkflowRun, i64)>,
    /// Run ids with a pending gate.
    pub gated_runs: HashSet<i64>,
    /// Task ids with an open `naru ask` question.
    pub asked_tasks: HashSet<i64>,
    /// The notes of every `in_progress` task, oldest first: its line ticks
    /// (naru task 3122) and its `stage <word>` notes (naru task 3157).
    pub notes: HashMap<i64, Vec<TaskNote>>,
    /// The live session and its newest few turns.
    pub live: Option<(LiveSession, Vec<LiveTurn>)>,
    /// The Claude Code session list, or `None` when it could not be read.
    pub sessions: Option<Vec<AgentSession>>,
    /// The agent watcher's rows for those sessions (only subagent rows are
    /// read).
    pub watch_rows: Vec<AgentWatchRow>,
}

/// How many of the live session's newest turns [`from_store`] reads to find
/// the newest Naru turn.
const LIVE_TURNS_READ: i64 = 8;
/// How many of those turns the hover block shows, and how long each may be.
const TURNS_SHOWN: usize = 5;
pub const TURN_CHARS: usize = 400;

/// Reads the store half of [`Inputs`] and builds the feed. `sessions` and
/// `watch_rows` come from the agents surface (the API's 2 s-cached panel
/// list); `None` sessions = the list could not be read.
pub fn from_store(
    store: &Store,
    now: i64,
    sessions: Option<Vec<AgentSession>>,
    watch_rows: Vec<AgentWatchRow>,
) -> Result<AgentOrbit> {
    let live = match store.current_live_session()? {
        Some(s) => {
            let turns = store.last_live_turns(s.id, LIVE_TURNS_READ)?;
            Some((s, turns))
        }
        None => None,
    };
    let tasks = store.list_tasks(None)?;
    let mut notes = HashMap::new();
    for t in &tasks {
        if t.status == Status::InProgress {
            notes.insert(t.id, store.list_task_notes(t.id)?);
        }
    }
    Ok(build(Inputs {
        now,
        projects: store.list_projects()?,
        tasks,
        workflows: store.list_workflows(None)?,
        runs: store.running_workflow_runs()?,
        gated_runs: store
            .list_workflow_gates(None, false)?
            .into_iter()
            .map(|g| g.run_id)
            .collect(),
        asked_tasks: store
            .list_questions(Some("open"), None, false)?
            .into_iter()
            .filter_map(|q| q.task_id)
            .collect(),
        notes,
        live,
        sessions,
        watch_rows,
    }))
}

pub fn build(i: Inputs) -> AgentOrbit {
    let names: HashMap<i64, &str> = i.projects.iter().map(|p| (p.id, p.name.as_str())).collect();
    let mut used: HashSet<i64> = HashSet::new();
    let sessions = i.sessions.as_deref().unwrap_or(&[]);

    let mut jobs = Vec::new();
    for t in &i.tasks {
        if t.status != Status::InProgress || !names.contains_key(&t.project_id) {
            continue;
        }
        let children: Vec<&Task> = i
            .tasks
            .iter()
            .filter(|c| c.parent_id == Some(t.id) && c.status != Status::Cancelled)
            .collect();
        let project_name = names[&t.project_id];
        let matched = sessions_for(sessions, t, project_name);
        // An umbrella (a parent with subtasks) nobody works directly is shown
        // through its children, the queue-watcher's leaf rule.
        if !children.is_empty() && matched.is_empty() {
            continue;
        }
        used.insert(t.project_id);
        jobs.push(task_job(
            t,
            project_name,
            &children,
            &matched,
            &i.watch_rows,
            i.asked_tasks.contains(&t.id),
            i.notes.get(&t.id).map_or(&[], Vec::as_slice),
            i.now,
        ));
    }

    let workflows: HashMap<i64, &Workflow> = i.workflows.iter().map(|w| (w.id, w)).collect();
    for (run, nodes) in &i.runs {
        let Some(wf) = workflows.get(&run.workflow_id) else {
            continue;
        };
        if let Some(p) = wf.project_id {
            used.insert(p);
        }
        jobs.push(workflow_job(
            run,
            *nodes,
            wf,
            &names,
            i.gated_runs.contains(&run.id),
        ));
    }

    let mut queue = Vec::new();
    for t in &i.tasks {
        if t.status != Status::Todo || !names.contains_key(&t.project_id) {
            continue;
        }
        used.insert(t.project_id);
        queue.push(OrbitQueued {
            kind: "task".into(),
            id: t.id,
            title: t.name.clone(),
            project_id: Some(t.project_id),
            project_name: Some(names[&t.project_id].to_string()),
            color: project_color(t.project_id).into(),
            blocked: t.blocked,
            next_run_at: None,
        });
    }
    let running: HashSet<i64> = i.runs.iter().map(|(r, _)| r.workflow_id).collect();
    for w in &i.workflows {
        // A timed workflow is the one kind with a "next run"; one running
        // now is a job, not queued.
        if !w.enabled || w.trigger != Some(crate::core::types::WorkflowTrigger::Time) {
            continue;
        }
        if running.contains(&w.id) {
            continue;
        }
        if let Some(p) = w.project_id {
            used.insert(p);
        }
        queue.push(OrbitQueued {
            kind: "workflow".into(),
            id: w.id,
            title: w.name.clone(),
            project_id: w.project_id,
            project_name: w
                .project_id
                .and_then(|p| names.get(&p))
                .map(|n| n.to_string()),
            color: w.project_id.map_or(GLOBAL_COLOR, project_color).into(),
            blocked: false,
            next_run_at: w.next_run_at.clone(),
        });
    }

    AgentOrbit {
        now: i.now,
        naru: naru_state(i.live.as_ref(), sessions, &i.watch_rows, i.now),
        agents_available: i.sessions.is_some(),
        jobs,
        queue,
        projects: i
            .projects
            .iter()
            .filter(|p| used.contains(&p.id))
            .map(|p| OrbitProject {
                id: p.id,
                name: p.name.clone(),
                color: project_color(p.id).into(),
            })
            .collect(),
    }
}

/// The sessions working task `t` ([`session_for`]). By name alone only the
/// newest counts: an earlier attempt's session, left `blocked` on its
/// question, carries the same name (naru task 2859).
fn sessions_for<'a>(
    sessions: &'a [AgentSession],
    t: &Task,
    project: &str,
) -> Vec<(&'a AgentSession, Option<String>)> {
    let mut matched: Vec<_> = sessions
        .iter()
        .filter_map(|s| session_for(s, t, project))
        .collect();
    let by_name =
        |(s, stage): &(&AgentSession, Option<String>)| stage.is_none() && s.task_id.is_none();
    let newest = matched
        .iter()
        .filter(|m| by_name(m))
        .map(|(s, _)| s.started_at)
        .max();
    matched.retain(|m| !by_name(m) || Some(m.0.started_at) == newest);
    matched
}

/// Whether `s` works task `t`, and the stage its name declares. A session is
/// matched by the task's `owner` (`AgentSession::task_id`), by a stage
/// driver's `task <id> · <stage> (<agent>)` name, or by the queue-watcher's
/// `<project>: <task name>` name (before any agent has claimed the task).
fn session_for<'a>(
    s: &'a AgentSession,
    t: &Task,
    project: &str,
) -> Option<(&'a AgentSession, Option<String>)> {
    let name = s.name.as_deref().unwrap_or("");
    if let Some((id, stage)) = parse_stage_name(name)
        && id == t.id
    {
        return Some((s, Some(stage)));
    }
    // The name fallback only while neither side is claimed: a name is not
    // unique (two tasks, or two attempts, can share it), an owner is.
    let named = t.owner.is_none()
        && s.task_id.is_none()
        && !name.is_empty()
        && name == format!("{project}: {}", t.name);
    if s.task_id == Some(t.id) || named {
        return Some((s, None));
    }
    None
}

/// `task <id> · <stage> (<agent>)` (`core::stage`) as `(id, stage)`.
fn parse_stage_name(name: &str) -> Option<(i64, String)> {
    let rest = name.strip_prefix("task ")?;
    let (id, rest) = rest.split_once(" · ")?;
    let id = id.parse().ok()?;
    let stage = rest.rsplit_once(" (").map_or(rest, |(s, _)| s).trim();
    (!stage.is_empty()).then(|| (id, stage.to_lowercase()))
}

/// A subagent's role from its `agentType`.
pub fn role_of(agent_type: &str) -> &'static str {
    let a = agent_type.to_lowercase();
    match a.as_str() {
        "recon" | "explore" => "recon",
        "planner" | "plan" | "ux-designer" => "plan",
        "implementer" | "swift-implementer" => "build",
        "diff-reviewer" | "reviewer" | "code-reviewer" => "review",
        "verifier" => "test",
        "ui-verifier" => "check",
        _ if a.contains("review") => "review",
        _ if a.contains("ui-verif") || a.contains("check") => "check",
        _ if a.contains("verif") || a.contains("test") => "test",
        _ if a.contains("implement") || a.contains("build") => "build",
        _ if a.contains("plan") || a.contains("design") => "plan",
        _ if a.contains("recon") || a.contains("explore") || a.contains("search") => "recon",
        _ => "agent",
    }
}

/// The watcher's subagent rows of one session as orbit agents.
fn session_agents<'a>(
    rows: &'a [AgentWatchRow],
    session_id: &'a str,
    now: i64,
) -> impl Iterator<Item = OrbitAgent> + 'a {
    rows.iter()
        .filter(move |r| r.kind == AgentWatchKind::Subagent && r.session_id == session_id)
        .map(move |r| OrbitAgent {
            key: r.key.clone(),
            role: role_of(&r.label).into(),
            label: r.label.clone(),
            detail: r.detail.clone(),
            state: if r.finished {
                "done"
            } else if r.last_event_at.is_some_and(|at| now - at <= QUIET_SECS) {
                "working"
            } else {
                "waiting"
            }
            .into(),
            started_at: r.started_at,
            last_event_at: r.last_event_at,
            tools: recent_tools(std::iter::once(r), now),
        })
}

/// The job stage a role (or a stage driver's stage name) stands for.
fn stage_of(role: &str) -> &'static str {
    match role_of(role) {
        "recon" => "recon",
        "plan" => "plan",
        "build" => "build",
        "review" => "review",
        "test" | "check" => "verify",
        _ => "working",
    }
}

/// A declared stage (a stage driver's name or a `stage <word>` note, naru
/// task 3157): an exact known synonym normalised (`testing` → `verify`,
/// `implement` → `build`), else the free word itself, lowercased; `None`
/// past two words or 20 chars, and for `working`/`agent`, which say nothing.
fn declared_stage(word: &str) -> Option<String> {
    let word = word.trim().to_lowercase();
    let words: Vec<&str> = word.split_whitespace().collect();
    if words.is_empty() || words.len() > 2 || word.chars().count() > 20 {
        return None;
    }
    let known = match word.as_str() {
        "working" | "agent" => return None,
        "recon" | "explore" | "looking" => "recon",
        "plan" | "planner" | "planning" | "design" => "plan",
        "build" | "building" | "implement" | "implementer" | "implementing" => "build",
        "review" | "reviewer" | "reviewing" => "review",
        "verify" | "verifier" | "verifying" | "test" | "testing" | "check" | "checking" => "verify",
        _ => return Some(words.join(" ")),
    };
    Some(known.to_string())
}

/// A `stage <word>` task note's stage (naru task 3157), from its first line.
fn note_stage(body: &str) -> Option<String> {
    let line = body.trim().lines().next()?;
    let head = line.get(..6)?;
    if !head.eq_ignore_ascii_case("stage ") {
        return None;
    }
    declared_stage(&line[6..])
}

/// How far through the usual plan → build → review → verify → deploy loop
/// a stage is, for the estimated progress ring. `working` says nothing.
fn stage_weight(stage: &str) -> f64 {
    match stage {
        "recon" => 0.15,
        "plan" => 0.25,
        "build" => 0.5,
        "review" => 0.7,
        "verify" => 0.85,
        "deploy" => 0.95,
        _ => 0.0,
    }
}

/// The progress a just-started job shows before any stage is seen.
const STARTED: f64 = 0.05;

#[allow(clippy::too_many_arguments)]
fn task_job(
    t: &Task,
    project: &str,
    children: &[&Task],
    matched: &[(&AgentSession, Option<String>)],
    rows: &[AgentWatchRow],
    asked: bool,
    notes: &[TaskNote],
    now: i64,
) -> OrbitJob {
    let checks: Vec<AcceptanceTick> =
        receipt::acceptance_ticks(t.acceptance.as_deref().unwrap_or(""), notes);
    let mut agents: Vec<OrbitAgent> = Vec::new();
    for (s, _) in matched {
        agents.extend(session_agents(rows, &s.session_id, now));
    }
    agents.sort_by_key(|a| (a.started_at.unwrap_or(i64::MAX), a.key.clone()));
    let tools = recent_tools(
        matched
            .iter()
            .flat_map(|(s, _)| session_row(rows, &s.session_id)),
        now,
    );

    // Every stage seen, `(at, stage, running)`, `at` in Unix seconds
    // (naru task 3157): stage-driver sessions (running while listed),
    // sub-agents with a known role, and `stage <word>` notes.
    let drivers: Vec<(i64, String, bool)> = matched
        .iter()
        .filter_map(|(s, stage)| {
            declared_stage(stage.as_deref()?).map(|st| (s.started_at / 1000, st, true))
        })
        .collect();
    let subs: Vec<(i64, String, bool)> = agents
        .iter()
        .map(|a| {
            (
                a.started_at.unwrap_or(0),
                stage_of(&a.role),
                a.state != "done",
            )
        })
        .filter(|(_, st, _)| *st != "working")
        .map(|(at, st, running)| (at, st.to_string(), running))
        .collect();
    let noted: Vec<(i64, String, bool)> = notes
        .iter()
        .filter_map(|n| {
            let st = note_stage(&n.body)?;
            Some((cc::parse_ts(&n.created_at).unwrap_or(0), st, false))
        })
        .collect();
    let newest =
        |it: &mut dyn Iterator<Item = &(i64, String, bool)>| it.max_by_key(|(at, ..)| *at).cloned();
    // What runs now: the newest stage driver's declared stage (an earlier
    // stage's session can still be listed after the next one starts), else
    // the newest unfinished sub-agent's role. Else the newest finished
    // sub-agent's, so the card keeps its last stage between sub-agents.
    let running = newest(&mut drivers.iter())
        .or_else(|| newest(&mut subs.iter().filter(|(.., r)| *r)))
        .or_else(|| newest(&mut subs.iter()));
    // A `stage` note at least as new as that wins.
    let stage = match (newest(&mut noted.iter()), running) {
        (Some(n), Some(r)) if r.0 > n.0 => r.1,
        (Some(n), _) => n.1,
        (None, Some(r)) => r.1,
        (None, None) => "working".to_string(),
    };
    let mut seen: Vec<(i64, String, bool)> = drivers.into_iter().chain(subs).chain(noted).collect();
    seen.sort_by_key(|(at, ..)| *at);
    let mut stages: Vec<String> = Vec::new();
    for (_, st, _) in seen {
        if !stages.contains(&st) {
            stages.push(st);
        }
    }

    // Acceptance lines are the task's own stages (naru task 3122): progress is
    // the PASS count, a FAIL is not done. Else subtasks, else the estimate.
    let (progress, estimated) = if !checks.is_empty() {
        let passed = checks
            .iter()
            .filter(|c| c.status == TickStatus::Pass)
            .count();
        (passed as f64 / checks.len() as f64, false)
    } else if children.is_empty() {
        let seen = agents
            .iter()
            .map(|a| stage_weight(stage_of(&a.role)))
            .chain([stage_weight(&stage), STARTED])
            .fold(0.0, f64::max);
        (seen, true)
    } else {
        let done = children.iter().filter(|c| c.status == Status::Done).count();
        (done as f64 / children.len() as f64, false)
    };

    let session_state = |s: &AgentSession| {
        if s.stalled {
            "stalled"
        } else if s.state.as_deref() == Some("blocked") || s.waiting_for.is_some() {
            "waiting"
        } else if s.pid.is_none()
            || matches!(s.state.as_deref(), Some("done" | "failed" | "stopped"))
                && s.live_shells == 0
                && s.live_subagents == 0
        {
            "idle"
        } else {
            "working"
        }
    };
    // An open ask waits on the person whatever the sessions do; else the
    // most urgent state of any matched session wins.
    let state = if asked {
        "waiting"
    } else {
        ["waiting", "stalled", "working"]
            .into_iter()
            .find(|st| matched.iter().any(|(s, _)| session_state(s) == *st))
            .unwrap_or("idle")
    };

    let first = matched.iter().map(|(s, _)| *s).min_by_key(|s| s.started_at);
    OrbitJob {
        kind: "task".into(),
        id: t.id,
        workflow_id: None,
        title: t.name.clone(),
        project_id: Some(t.project_id),
        project_name: Some(project.to_string()),
        color: project_color(t.project_id).into(),
        stage,
        stages,
        progress,
        progress_estimated: estimated,
        state: state.into(),
        session_id: first.map(|s| s.session_id.clone()),
        started_at: first
            .map(|s| s.started_at / 1000)
            .or_else(|| t.claimed_at.as_deref().and_then(cc::parse_ts)),
        agents,
        tools,
        checks,
    }
}

fn workflow_job(
    run: &WorkflowRun,
    nodes: i64,
    wf: &Workflow,
    names: &HashMap<i64, &str>,
    gated: bool,
) -> OrbitJob {
    let finished = run
        .steps
        .iter()
        .filter(|s| s.status != WorkflowStepStatus::Running)
        .count();
    let running = run
        .steps
        .iter()
        .find(|s| s.status == WorkflowStepStatus::Running);
    let total = (nodes as usize).max(run.steps.len()).max(1);
    OrbitJob {
        kind: "workflow".into(),
        id: run.id,
        workflow_id: Some(wf.id),
        title: wf.name.clone(),
        project_id: wf.project_id,
        project_name: wf
            .project_id
            .and_then(|p| names.get(&p))
            .map(|n| n.to_string()),
        color: wf.project_id.map_or(GLOBAL_COLOR, project_color).into(),
        stage: running.map_or_else(|| "working".to_string(), |s| s.title.clone()),
        stages: Vec::new(),
        progress: (finished as f64 / total as f64).min(1.0),
        progress_estimated: false,
        state: if gated { "waiting" } else { "working" }.into(),
        session_id: None,
        started_at: cc::parse_ts(&run.started_at),
        agents: run
            .steps
            .iter()
            .filter(|s| s.status != WorkflowStepStatus::Skipped)
            .map(|s| OrbitAgent {
                key: format!("run{}/node{}", run.id, s.node_id),
                role: s.kind.as_str().into(),
                label: s.title.clone(),
                detail: s.error.clone().and_then(|e| cc::sanitize_capped(&e)),
                state: if s.status == WorkflowStepStatus::Running {
                    "working"
                } else {
                    "done"
                }
                .into(),
                started_at: s.started_at,
                last_event_at: None,
                tools: Vec::new(),
            })
            .collect(),
        tools: Vec::new(),
        checks: Vec::new(),
    }
}

/// The Claude Code session a live session's spawn receipt names, looked up
/// in the panel list: a `run:<job>` receipt is the runner row with that
/// `run_id`, a legacy bare `--bg` id the row with that short `id`.
fn naru_session<'a>(receipt: &str, sessions: &'a [AgentSession]) -> Option<&'a str> {
    let hit = match receipt.strip_prefix(crate::core::live::RUN_RECEIPT) {
        Some(job) => sessions.iter().find(|s| s.run_id.as_deref() == Some(job)),
        None => sessions.iter().find(|s| s.id.as_deref() == Some(receipt)),
    };
    hit.map(|s| s.session_id.as_str())
}

fn naru_state(
    live: Option<&(LiveSession, Vec<LiveTurn>)>,
    sessions: &[AgentSession],
    rows: &[AgentWatchRow],
    now: i64,
) -> OrbitNaru {
    let Some((s, turns)) = live else {
        return OrbitNaru {
            active: false,
            state: "off".into(),
            session_id: None,
            project_id: None,
            agent_session_id: None,
            agents: Vec::new(),
            tools: Vec::new(),
            recent: Vec::new(),
        };
    };
    let agent_session = s
        .agent_id
        .as_deref()
        .and_then(|r| naru_session(r, sessions));
    let mut agents: Vec<OrbitAgent> = agent_session
        .map(|sid| session_agents(rows, sid, now).collect())
        .unwrap_or_default();
    agents.sort_by_key(|a| (a.started_at.unwrap_or(i64::MAX), a.key.clone()));
    let tools = agent_session
        .map(|sid| recent_tools(session_row(rows, sid), now))
        .unwrap_or_default();
    let said: Vec<&LiveTurn> = turns.iter().filter(|t| !t.text.trim().is_empty()).collect();
    let recent = said[said.len().saturating_sub(TURNS_SHOWN)..]
        .iter()
        .map(|t| OrbitTurn {
            role: t.role.as_str().into(),
            text: t.text.trim().chars().take(TURN_CHARS).collect(),
        })
        .collect();
    let speaking = turns
        .iter()
        .rev()
        .find(|t| t.role == LiveRole::Naru)
        .is_some_and(|t| {
            t.played_at.is_none()
                && cc::parse_ts(&t.created_at).is_some_and(|at| now - at <= SPEAKING_SECS)
        });
    let state = if speaking {
        "speaking"
    } else if s.resting_since.is_some() {
        "resting"
    } else if s.working_since.is_some() {
        "working"
    } else {
        "listening"
    };
    OrbitNaru {
        active: true,
        state: state.into(),
        session_id: Some(s.id),
        project_id: s.project_id,
        agent_session_id: agent_session.map(str::to_string),
        agents,
        tools,
        recent,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::core::types::{Priority, WorkflowNodeKind, WorkflowStep, WorkflowTrigger};

    fn session(v: serde_json::Value) -> AgentSession {
        let mut base = serde_json::json!({
            "cwd": "/tmp", "kind": "background", "startedAt": 1_000_000,
            "sessionId": "s1", "pid": 42, "status": "busy", "state": "working"
        });
        base.as_object_mut()
            .unwrap()
            .extend(v.as_object().unwrap().clone());
        serde_json::from_value(base).unwrap()
    }

    fn sub_row(session: &str, id: &str, label: &str, finished: bool, last: i64) -> AgentWatchRow {
        serde_json::from_value(serde_json::json!({
            "key": format!("{session}/{id}"), "kind": "subagent", "sessionId": session,
            "parent": session, "label": label, "startedAt": last - 10, "runs": [],
            "lastEventAt": last, "finished": finished, "tools": []
        }))
        .unwrap()
    }

    /// Acceptance lines are a task's stages (naru task 3122): three lines
    /// with one PASS tick are three checks, one passed, and progress is
    /// their PASS count, not the estimate; a task with no bullet line keeps
    /// the estimate and carries no checks.
    #[test]
    fn acceptance_lines_are_checks_and_no_lines_fall_back() {
        let dir = tempfile::tempdir().unwrap();
        let mut st = Store::open(&dir.path().join("t.db")).unwrap();
        let p = st
            .create_project("checks-p", None, None, None, None)
            .unwrap();
        let lined = st
            .create_task(
                p.id,
                "Lined job",
                Priority::Medium,
                &[],
                None,
                Some("Prose is not a check\n- first\n- second\n- third"),
                None,
                Some(Status::InProgress),
            )
            .unwrap();
        st.add_task_note(lined.id, "line 1 FAIL cargo test exit 1", Some("s1"))
            .unwrap();
        st.add_task_note(lined.id, "line 1 PASS cargo test exit 0", Some("s1"))
            .unwrap();
        st.add_task_note(lined.id, "line 3 FAIL shot.png", Some("s1"))
            .unwrap();
        let plain = st
            .create_task(
                p.id,
                "Plain job",
                Priority::Medium,
                &[],
                None,
                None,
                None,
                Some(Status::InProgress),
            )
            .unwrap();
        let orbit = from_store(&st, 1_000, None, Vec::new()).unwrap();
        let job = |id| orbit.jobs.iter().find(|j| j.id == id).unwrap();

        let j = job(lined.id);
        let seen: Vec<(i64, &str, TickStatus, Option<&str>)> = j
            .checks
            .iter()
            .map(|c| (c.line, c.text.as_str(), c.status, c.proof.as_deref()))
            .collect();
        assert_eq!(
            seen,
            vec![
                (1, "first", TickStatus::Pass, Some("cargo test exit 0")),
                (2, "second", TickStatus::Unticked, None),
                (3, "third", TickStatus::Fail, Some("shot.png")),
            ]
        );
        assert!(!j.progress_estimated && (j.progress - 1.0 / 3.0).abs() < 1e-9);

        let j = job(plain.id);
        assert!(j.checks.is_empty());
        assert!(j.progress_estimated && (j.progress - STARTED).abs() < 1e-9);
        assert_eq!(j.stage, "working");
    }

    /// One scenario through the store: a claimed leaf with a build subagent
    /// working and a recon one done, an umbrella nobody works (hidden) whose
    /// child is queued, a blocked queued task, a running workflow run, a
    /// timed workflow, an archived project's work left out, and a live
    /// session that is speaking.
    #[test]
    fn from_store_builds_jobs_queue_colours_and_naru() {
        let dir = tempfile::tempdir().unwrap();
        let mut st = Store::open(&dir.path().join("t.db")).unwrap();
        let p = st
            .create_project("orbit-p", None, None, None, None)
            .unwrap();
        let gone = st
            .create_project("orbit-gone", None, None, None, None)
            .unwrap();
        st.archive_project(gone.id).unwrap();
        let mk = |st: &mut Store, project: i64, d: &str, parent: Option<i64>, status: Status| {
            st.create_task(
                project,
                d,
                Priority::Medium,
                &[],
                parent,
                None,
                None,
                Some(status),
            )
            .unwrap()
        };
        let leaf = mk(&mut st, p.id, "Leaf job", None, Status::Todo);
        st.claim_task(leaf.id, "s1", false).unwrap();
        let umbrella = mk(&mut st, p.id, "Umbrella", None, Status::InProgress);
        let child = mk(
            &mut st,
            p.id,
            "Child queued",
            Some(umbrella.id),
            Status::Todo,
        );
        let blocked = mk(&mut st, p.id, "Blocked queued", None, Status::Todo);
        st.add_dependency(blocked.id, child.id).unwrap();
        mk(&mut st, gone.id, "Archived work", None, Status::InProgress);

        let wf = st.create_workflow(Some(p.id), "Flow", None).unwrap();
        let run = st
            .create_workflow_run(wf.id, WorkflowTrigger::Manual, "")
            .unwrap();
        let step = |title: &str, status| WorkflowStep {
            node_id: 1,
            title: title.into(),
            kind: WorkflowNodeKind::Cli,
            status,
            output: String::new(),
            error: None,
            duration_ms: 0,
            started_at: Some(100),
            log: None,
        };
        st.update_workflow_run_steps(
            run.id,
            &[
                step("first", WorkflowStepStatus::Ok),
                step("second", WorkflowStepStatus::Running),
            ],
        )
        .unwrap();

        let live = st.start_live_session(None).unwrap();
        st.bind_live_agent(live.id, Some("run:j1")).unwrap();
        st.add_live_turn(live.id, LiveRole::User, "hi there", None, None)
            .unwrap();
        st.add_live_turn(live.id, LiveRole::Naru, "hello", None, None)
            .unwrap();

        let now = cc::parse_ts(&st.get_task(leaf.id).unwrap().updated_at).unwrap() + 5;
        let sessions = vec![
            session(serde_json::json!({"taskId": leaf.id})),
            session(serde_json::json!({"sessionId": "naru-s", "kind": "runner", "runId": "j1"})),
        ];
        let rows = vec![
            sub_row("s1", "a", "recon", true, now - 300),
            sub_row("s1", "b", "implementer", false, now - 5),
            sub_row("other", "c", "verifier", false, now - 5),
            sub_row("naru-s", "d", "general-purpose", false, now - 5),
        ];
        // Tool calls (naru task 2568): each node carries its own recent ones.
        let mut rows = rows;
        let tool = |at: i64, name: &str, error: bool| {
            serde_json::json!([at, at + 1, name, format!("{name} input"), error])
        };
        rows[1].tools =
            serde_json::from_value(serde_json::json!([tool(now - 2, "Read", false)])).unwrap();
        let main = |sid: &str, tools: serde_json::Value| -> AgentWatchRow {
            serde_json::from_value(serde_json::json!({
                "key": sid, "kind": "session", "sessionId": sid, "label": "main",
                "runs": [], "finished": false, "tools": tools
            }))
            .unwrap()
        };
        rows.push(main(
            "s1",
            serde_json::json!([
                tool(now - TOOL_SECS - 1, "Grep", false),
                tool(now - 3, "Bash", true),
                tool(now - 4, "Edit", false)
            ]),
        ));
        rows.push(main(
            "naru-s",
            serde_json::json!([tool(now - 1, "WebFetch", false)]),
        ));
        let o = from_store(&st, now, Some(sessions), rows).unwrap();

        assert!(o.agents_available);
        assert_eq!(o.naru.state, "speaking");
        assert!(o.naru.active);
        // Naru's own sub-agents come from its run's session, never a task's.
        assert_eq!(o.naru.agent_session_id.as_deref(), Some("naru-s"));
        let naru_agents: Vec<&str> = o.naru.agents.iter().map(|a| a.key.as_str()).collect();
        assert_eq!(naru_agents, vec!["naru-s/d"]);
        let names = |t: &[OrbitTool]| -> Vec<(String, bool)> {
            t.iter().map(|t| (t.name.clone(), t.error)).collect()
        };
        assert_eq!(names(&o.naru.tools), vec![("WebFetch".into(), false)]);
        let recent: Vec<(&str, &str)> = o
            .naru
            .recent
            .iter()
            .map(|t| (t.role.as_str(), t.text.as_str()))
            .collect();
        assert_eq!(recent, vec![("user", "hi there"), ("naru", "hello")]);
        let ids: Vec<(String, i64)> = o.jobs.iter().map(|j| (j.kind.clone(), j.id)).collect();
        assert_eq!(
            ids,
            vec![("task".into(), leaf.id), ("workflow".into(), run.id)]
        );
        let j = &o.jobs[0];
        assert_eq!((j.stage.as_str(), j.state.as_str()), ("build", "working"));
        assert!(j.progress_estimated && (j.progress - 0.5).abs() < 1e-9);
        assert_eq!(j.color, project_color(p.id));
        let agents: Vec<(&str, &str)> = j
            .agents
            .iter()
            .map(|a| (a.role.as_str(), a.state.as_str()))
            .collect();
        assert_eq!(agents, vec![("recon", "done"), ("build", "working")]);
        // The job's main-thread calls, oldest first, the stale one dropped;
        // a sub-agent's calls stay on the sub-agent.
        assert_eq!(
            names(&j.tools),
            vec![("Edit".into(), false), ("Bash".into(), true)]
        );
        assert_eq!(j.tools[0].summary, "Edit input");
        assert_eq!(names(&j.agents[1].tools), vec![("Read".into(), false)]);
        assert!(j.agents[0].tools.is_empty());
        let w = &o.jobs[1];
        assert_eq!((w.stage.as_str(), w.progress), ("second", 0.5));
        assert_eq!(w.agents.len(), 2);

        let queued: Vec<(i64, bool)> = o.queue.iter().map(|q| (q.id, q.blocked)).collect();
        assert_eq!(queued, vec![(child.id, false), (blocked.id, true)]);
        assert_eq!(o.projects.len(), 1);
        assert_eq!(o.projects[0].color, project_color(p.id));

        // No session list: the job is still there, idle, with no agents.
        let o = from_store(&st, now, None, Vec::new()).unwrap();
        assert!(!o.agents_available);
        assert_eq!(
            (o.jobs[0].state.as_str(), o.jobs[0].agents.len()),
            ("idle", 0)
        );
    }

    /// The `<project>: <task name>` fallback never re-binds a session that
    /// already owns a task, and a stage-driver name wins with its stage.
    #[test]
    fn session_matching_rules() {
        let dir = tempfile::tempdir().unwrap();
        let mut st = Store::open(&dir.path().join("t.db")).unwrap();
        let p = st.create_project("pm", None, None, None, None).unwrap();
        let t = st
            .create_task(
                p.id,
                "Same name",
                Priority::Medium,
                &[],
                None,
                None,
                None,
                None,
            )
            .unwrap();
        let named = session(serde_json::json!({"name": "pm: Same name"}));
        assert!(session_for(&named, &t, "pm").is_some());
        let owned = session(serde_json::json!({"name": "pm: Same name", "taskId": t.id + 1}));
        assert!(session_for(&owned, &t, "pm").is_none());
        let staged =
            session(serde_json::json!({"name": format!("task {} · verify (verifier)", t.id)}));
        assert_eq!(
            session_for(&staged, &t, "pm").unwrap().1.as_deref(),
            Some("verify")
        );
    }

    /// naru task 2859: an earlier attempt's `blocked` session, matched by
    /// name only, never turns a working job amber; a real prompt or an open
    /// ask does, until resolved.
    #[test]
    fn needs_you_only_for_a_pending_prompt_or_open_ask() {
        let dir = tempfile::tempdir().unwrap();
        let mut st = Store::open(&dir.path().join("t.db")).unwrap();
        let p = st.create_project("pm", None, None, None, None).unwrap();
        let t = st
            .create_task(
                p.id,
                "Same name",
                Priority::Medium,
                &[],
                None,
                None,
                None,
                Some(Status::InProgress),
            )
            .unwrap();
        let old = session(serde_json::json!({
            "sessionId": "old", "name": "pm: Same name", "state": "blocked",
            "status": "idle", "startedAt": 1
        }));
        let new = serde_json::json!({"sessionId": "new", "name": "pm: Same name", "startedAt": 2});
        let state = |st: &Store, sessions: Vec<AgentSession>| {
            let orbit = from_store(st, 100, Some(sessions), Vec::new()).unwrap();
            orbit.jobs[0].state.clone()
        };
        // Neither has claimed yet: the newest by name wins.
        assert_eq!(
            state(&st, vec![old.clone(), session(new.clone())]),
            "working"
        );

        st.claim_task(t.id, "new", false).unwrap();
        let mut owner = new;
        owner["taskId"] = t.id.into();
        let working = session(owner.clone());
        assert_eq!(state(&st, vec![old.clone(), working.clone()]), "working");
        // Waiting on its own background shell.
        owner["state"] = "done".into();
        owner["liveShells"] = 1.into();
        assert_eq!(
            state(&st, vec![old.clone(), session(owner.clone())]),
            "working"
        );
        // The owner gone from the list: the old one does not stand in.
        assert_eq!(state(&st, vec![old]), "idle");

        owner["state"] = "blocked".into();
        owner["waitingFor"] = "permission prompt".into();
        assert_eq!(state(&st, vec![session(owner)]), "waiting");
        assert_eq!(state(&st, vec![working.clone()]), "working");

        let q = st
            .add_question("which?", Some(t.id), None, "question", &[])
            .unwrap();
        assert_eq!(state(&st, vec![working.clone()]), "waiting");
        st.answer_question(q.id, "that one").unwrap();
        assert_eq!(state(&st, vec![working]), "working");
    }

    /// naru task 3157: the stage is the newer of the newest `stage <word>`
    /// note and what runs (a stage driver, else the newest unfinished
    /// sub-agent); the last stage sticks after its sub-agent finishes; a
    /// free word such as `deploy` is kept; `stages` lists each distinct
    /// stage once, in first-seen order.
    #[test]
    fn stage_notes_subagents_and_the_trail() {
        let dir = tempfile::tempdir().unwrap();
        let mut st = Store::open(&dir.path().join("t.db")).unwrap();
        let p = st.create_project("pm", None, None, None, None).unwrap();
        let t = st
            .create_task(
                p.id,
                "Staged",
                Priority::Medium,
                &[],
                None,
                Some("- one"),
                None,
                Some(Status::InProgress),
            )
            .unwrap();
        let t0 = cc::parse_ts("2026-12-01 10:00:00").unwrap();
        let note = |dt: i64, body: &str| TaskNote {
            id: dt,
            task_id: t.id,
            body: body.into(),
            session: None,
            created_at: format!("2026-12-01 10:{:02}:{:02}", dt / 60, dt % 60),
        };
        let s = session(serde_json::json!({"taskId": t.id}));
        let matched = vec![(&s, None)];
        // `sub_row` starts a row 10 s before `last`.
        let sub = |id: &str, label: &str, started: i64, finished: bool| {
            sub_row("s1", id, label, finished, t0 + started + 10)
        };
        let job =
            |rows: &[AgentWatchRow], notes: &[TaskNote], m: &[(&AgentSession, Option<String>)]| {
                let j = task_job(&t, "pm", &[], m, rows, false, notes, t0 + 600);
                (j.stage, j.stages)
            };

        // A newer `stage` note beats an older running sub-agent.
        let rows = vec![sub("a", "implementer", 10, false)];
        let notes = vec![note(20, "stage deploy")];
        assert_eq!(job(&rows, &notes, &matched).0, "deploy");
        // A newer sub-agent beats an older note.
        let rows = vec![sub("a", "implementer", 30, false)];
        assert_eq!(job(&rows, &notes, &matched).0, "build");
        // The last stage sticks after its sub-agent finished, newer than the note.
        let rows = vec![sub("a", "diff-reviewer", 30, true)];
        assert_eq!(job(&rows, &notes, &matched).0, "review");
        assert_eq!(job(&rows, &[], &matched).0, "review");
        // A declared free word stays as given; synonyms normalise; prose is no stage.
        assert_eq!(job(&[], &[note(5, "Stage Deploy")], &matched).0, "deploy");
        assert_eq!(job(&[], &[note(5, "stage testing")], &matched).0, "verify");
        assert_eq!(
            job(
                &[],
                &[note(5, "stage driver ran three more steps")],
                &matched
            )
            .0,
            "working"
        );
        // Exact synonyms only: a free word that merely contains one is kept.
        for (body, want) in [
            ("stage latest", "latest"),
            ("stage research", "research"),
            ("stage merge main", "merge main"),
            ("stage deploy\nthen merged", "deploy"),
            ("stage working", "working"),
        ] {
            assert_eq!(job(&[], &[note(5, body)], &matched).0, want, "{body}");
        }
        assert_eq!(
            job(&[], &[note(5, "stage working")], &matched).1,
            Vec::<String>::new()
        );
        assert_eq!(job(&[], &[], &matched), ("working".into(), vec![]));
        // A stage driver declaring `deploy` keeps it too.
        let d = session(serde_json::json!({"sessionId": "d", "startedAt": (t0 + 50) * 1000}));
        assert_eq!(job(&[], &[], &[(&d, Some("deploy".into()))]).0, "deploy");

        // The trail: distinct stages in first-seen order.
        let rows = vec![
            sub("a", "planner", 0, true),
            sub("b", "implementer", 60, true),
            sub("c", "diff-reviewer", 120, true),
            sub("d", "implementer", 180, true),
            sub("e", "verifier", 240, false),
        ];
        let notes = vec![note(300, "line 1 PASS x"), note(360, "stage deploy")];
        assert_eq!(
            job(&rows, &notes, &matched),
            (
                "deploy".into(),
                vec!["plan", "build", "review", "verify", "deploy"]
                    .into_iter()
                    .map(String::from)
                    .collect()
            )
        );
        let j = task_job(&t, "pm", &[], &matched, &rows, false, &notes, t0 + 600);
        assert_eq!(j.checks.len(), 1);
    }

    #[test]
    fn naru_states() {
        assert_eq!(naru_state(None, &[], &[], 0).state, "off");
    }

    #[test]
    fn colors_are_stable_per_project_id() {
        assert_eq!(
            project_color(2),
            project_color(2 + PROJECT_COLORS.len() as i64)
        );
        assert_ne!(project_color(1), project_color(2));
        assert!(!PROJECT_COLORS.contains(&"#a371f7"));
    }

    #[test]
    fn stage_names_parse() {
        assert_eq!(
            parse_stage_name("task 12 · build (implementer)"),
            Some((12, "build".into()))
        );
        assert_eq!(
            parse_stage_name("task 7 · Review"),
            Some((7, "review".into()))
        );
        assert_eq!(parse_stage_name("naru: task 7 · x"), None);
        assert_eq!(parse_stage_name("task x · build (a)"), None);
    }

    #[test]
    fn roles_map_known_agent_types() {
        for (t, r) in [
            ("recon", "recon"),
            ("Explore", "recon"),
            ("planner", "plan"),
            ("implementer", "build"),
            ("swift-implementer", "build"),
            ("diff-reviewer", "review"),
            ("verifier", "test"),
            ("ui-verifier", "check"),
            ("general-purpose", "agent"),
        ] {
            assert_eq!(role_of(t), r, "{t}");
        }
        assert_eq!(stage_of("check"), "verify");
        assert_eq!(stage_of("implement"), "build");
    }
}
