use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export, export_to = "../frontend/src/types/")]
pub enum Status {
    Backlog,
    Todo,
    InProgress,
    Done,
    Cancelled,
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Status::Backlog => "backlog",
            Status::Todo => "todo",
            Status::InProgress => "in_progress",
            Status::Done => "done",
            Status::Cancelled => "cancelled",
        }
    }

    pub fn parse(s: &str) -> Option<Status> {
        match s {
            "backlog" => Some(Status::Backlog),
            "todo" | "queued" | "q" => Some(Status::Todo),
            "in_progress" => Some(Status::InProgress),
            "done" => Some(Status::Done),
            "cancelled" => Some(Status::Cancelled),
            _ => None,
        }
    }

    /// A dependency with this status no longer blocks dependents.
    pub fn is_complete(self) -> bool {
        matches!(self, Status::Done | Status::Cancelled)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export, export_to = "../frontend/src/types/")]
pub enum Priority {
    Low,
    Medium,
    High,
}

impl Priority {
    pub fn as_str(self) -> &'static str {
        match self {
            Priority::Low => "low",
            Priority::Medium => "medium",
            Priority::High => "high",
        }
    }

    pub fn parse(s: &str) -> Option<Priority> {
        match s {
            "low" => Some(Priority::Low),
            "medium" => Some(Priority::Medium),
            "high" => Some(Priority::High),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct Project {
    /// ids are SQLite rowids, well within JS safe-integer range, so they are
    /// exported as `number` rather than ts-rs's default `bigint` for i64.
    #[ts(type = "number")]
    pub id: i64,
    pub name: String,
    pub description: Option<String>,
    /// Root (first) commit hash of the source repo this project tracks, if any.
    /// Stable across clones/worktrees/moved folders, so every checkout of the
    /// same source resolves to one project. Set at create time or via update;
    /// unique across projects (a commit binds to exactly one project).
    pub root_commit: Option<String>,
    /// Last-known working folder of this project on this machine (the repo
    /// toplevel). Machine-local convenience, not identity (that is
    /// `root_commit`): it anchors the Agents surface — which Claude Code
    /// sessions belong here, and where new ones start. Auto-learned on
    /// `project create` and refreshed by `project resolve`.
    pub local_path: Option<String>,
    /// Hides the project from unscoped views (project list, unscoped task
    /// list/next, sidebar main list) without deleting anything. Flipped via
    /// `Store::archive_project` / `unarchive_project`; every query scoped to
    /// an explicit project id/name is unaffected.
    pub archived: bool,
    /// Manual list position (task 666), the project-level twin of
    /// `Task::sort_order`: `Store::list_projects` orders by it, so the CLI,
    /// the API and the left nav all render one agreed order. Fractional —
    /// a drag writes the midpoint between its new neighbours rather than
    /// renumbering the list, so one drag is one write. Backfilled from `id`,
    /// so an un-dragged install is still in creation order.
    pub sort_order: f64,
    /// Parent project (task 668), or `null` at top level. A pure **grouping**
    /// relation: the left nav renders the result as a tree, and nothing rolls
    /// up — a child keeps its own tasks, workflows, `root_commit` and
    /// `local_path`. Arbitrary depth; `Store` rejects self-parenting and any
    /// cycle. The one place it changes behaviour beyond display is visibility:
    /// an unscoped read hides a project iff it is archived **or any ancestor
    /// is** (`docs/archiving.md`).
    #[ts(type = "number | null")]
    pub parent_id: Option<i64>,
    /// Opt-in (task 1550): this project owns the notebook for every folder
    /// under its `local_path` (or a previous path), nested to any depth, git
    /// repo or not — the nearest such ancestor wins over the root-commit
    /// resolution (`docs/project-memory.md`). Default false.
    pub shared_notebook: bool,
    /// Folders this project's `local_path` used to be (task 1262), oldest
    /// first. Derived on every read from the `project_paths` table, never a
    /// column on `projects`: it is a set, and a project may have moved any
    /// number of times.
    ///
    /// It exists because `cc_sessions.cwd` is transcript data matched against
    /// `local_path` by exact string equality — move the folder and every
    /// older session stops counting toward the project's CC dashboard. The
    /// dashboard matches the current path *and* these, so the history
    /// survives the move (and survives `mesa cc reset`, which re-ingests the
    /// old cwd from the transcripts). Never contains the current
    /// `local_path`: `Store::update_project` moves the outgoing value in and
    /// takes the incoming one out.
    pub previous_paths: Vec<String>,
    /// How to restart this project's long-running dev server once a queued
    /// task lands (naru task 2647, `docs/run-profile.md`); `null` = none, and
    /// nothing is ever restarted. Set only from the CLI (`project update
    /// --run-restart`): it is a shell command, so the API never writes it.
    pub run_profile: Option<RunProfile>,
}

/// A project's run profile (naru task 2647): after the queue watcher sees a
/// dispatched task of the project close with a commit citing it, it runs
/// `restart` detached under `bash -c` in `dir` (else the project's
/// `local_path`) and, if `health` is set, polls that URL for a 2xx.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct RunProfile {
    pub restart: String,
    pub dir: Option<String>,
    pub health: Option<String>,
}

/// One recent tool call in an [`AgentSession`]'s trail (naru task 1879).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
#[serde(rename_all = "camelCase")]
pub struct AgentStep {
    /// The tool's description (or `TodoWrite` active form), else a `Bash`
    /// call's first command line, else the tool name; capped at 120 chars.
    pub text: String,
    /// When the call was written, `YYYY-MM-DD HH:MM:SS` UTC; `null` if the
    /// line had no timestamp.
    #[serde(default)]
    pub at: Option<String>,
}

/// One live Claude Code session as reported by `claude agents --json`.
/// Parsed from that external CLI output and re-served to the web UI verbatim,
/// so field names stay camelCase end to end (serde renames both directions).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
#[serde(rename_all = "camelCase")]
pub struct AgentSession {
    /// OS process id; absent once the session's process has exited.
    #[ts(type = "number | null")]
    #[serde(default)]
    pub pid: Option<i64>,
    /// Short job id (`claude attach <id>`); background sessions only, so this
    /// is also the "attachable" marker.
    #[serde(default)]
    pub id: Option<String>,
    pub cwd: String,
    /// `background` (started with `--bg`, attachable), `interactive`
    /// (someone's own terminal — listed, but not attachable) or `runner` (a
    /// `naru run` job, naru task 1829 — listed from the runs directory, not
    /// attachable: `id` stays `null`).
    pub kind: String,
    /// Session start, milliseconds since epoch.
    #[ts(type = "number")]
    pub started_at: i64,
    pub session_id: String,
    #[serde(default)]
    pub name: Option<String>,
    /// e.g. `busy` | `idle`; absent once the process has exited.
    #[serde(default)]
    pub status: Option<String>,
    /// e.g. `working` | `blocked` | `done` | `failed` | `stopped`.
    #[serde(default)]
    pub state: Option<String>,
    /// What a blocked session is waiting on (e.g. "permission prompt").
    #[serde(default)]
    pub waiting_for: Option<String>,
    /// **mesa-derived, not from the CLI payload** (hence `serde(default)`, so
    /// parsing `claude agents --json` still works): how many shell children
    /// this session's process currently has. Claude Code runs one
    /// `/bin/zsh -c …` child per Bash tool call, so a nonzero count means a
    /// Bash call is in flight *right now* — even when `state` says `done`.
    #[serde(default)]
    pub live_shells: u32,
    /// **mesa-derived, not from the CLI payload.** How many of this session's
    /// subagent transcripts were written within `cc::ACTIVE_SECS`. Subagents
    /// run in-process (no child process), so their jsonl mtimes are the only
    /// available liveness signal.
    #[serde(default)]
    pub live_subagents: u32,
    /// **mesa-derived, not from the CLI payload.** The tail of what this
    /// session's assistant last said, read live off its transcript and
    /// **bounded** by `cc::sanitize_capped` — it is untrusted model-authored
    /// text on a 3-second poll, so it is capped and stripped of control
    /// characters exactly as a stored preview is. `null` when the transcript
    /// is missing or has no assistant prose in its window.
    #[serde(default)]
    pub last_response: Option<String>,
    /// **mesa-derived, not from the CLI payload.** The context window this
    /// session currently occupies: the newest assistant message's
    /// `input + cache_read + cache_creation` tokens. Not a sum across
    /// messages and not output tokens — a context window is the size of the
    /// newest *request's* input. `null` when no usage is in the window.
    #[ts(type = "number | null")]
    #[serde(default)]
    pub context_tokens: Option<i64>,
    /// **mesa-derived, not from the CLI payload.** The model this session is
    /// running on now: the one named by the newest assistant message in its
    /// transcript window that names any. One model, never a list — a session
    /// that switched models mid-conversation reports the current one. `null`
    /// when the transcript is missing or names none.
    #[serde(default)]
    pub model: Option<String>,
    /// **mesa-derived, not from the CLI payload.** The work this session holds
    /// in flight right now, one card per item (mesa task 1277): every subagent
    /// transcript inside `cc::ACTIVE_SECS` and every live shell child. The
    /// list is the detailed twin of `live_shells`/`live_subagents`, never a
    /// replacement — the counts keep their exact meaning, and a **finished**
    /// subagent still inside the freshness window is listed here while
    /// counting toward neither.
    ///
    /// Always present, empty when there is nothing live. Subagents come first,
    /// then shells; the page decides the order it renders (`agentChild.ts`).
    #[serde(default)]
    pub children: Vec<AgentChild>,
    /// **mesa-derived, not from the CLI payload** (mesa task 1484). What the
    /// session says it is doing right now, for the Agents panel's headline:
    /// the in-progress `activeForm` of its newest `TodoWrite`, else the
    /// newest `description` a tool call carried. `null` when neither is in
    /// the transcript window — the page then falls back to `last_response`.
    /// Bounded by `cc::sanitize_capped`.
    #[serde(default)]
    pub activity: Option<String>,
    /// **naru-derived** (task 1879): when the step that produced `activity`
    /// began — the transcript timestamp of that `TodoWrite` or tool call, in
    /// the stored `YYYY-MM-DD HH:MM:SS` UTC text. `null` when `activity` is
    /// `null` or the line carried no timestamp.
    #[serde(default)]
    pub activity_since: Option<String>,
    /// **naru-derived** (task 1879): the last up to five main-thread tool
    /// calls in the transcript window, oldest first. Always present, empty
    /// when there are none. Every string is bounded.
    #[serde(default)]
    pub recent_steps: Vec<AgentStep>,
    /// **mesa-derived** (task 1484): the id of the task whose `owner` is this
    /// session's id, when one claimed its work that way. `null` is the common
    /// case — the page then shows the workspace instead.
    #[ts(type = "number | null")]
    #[serde(default)]
    pub task_id: Option<i64>,
    /// The `task_id` task's derived name, so the card can label the link.
    #[serde(default)]
    pub task_name: Option<String>,
    /// **naru-derived** (task 1829): the run's job id, set only on a `runner`
    /// row (`naru run show <id>`); `null` for every `claude agents` row.
    #[serde(default)]
    pub run_id: Option<String>,
    /// **naru-derived** (tasks 1953, 2985): the stall sentinel has seen this
    /// session, dispatched or not, silent past `watchers.stall-minutes` (or
    /// the shorter resume clock) while the task it owns is still
    /// `in_progress`. `false` for every other row.
    #[serde(default)]
    pub stalled: bool,
}

/// Which of the two kinds of work an [`AgentChild`] is. Exactly two: a
/// subagent (a sidechain transcript, no process of its own) and a shell (one
/// `/bin/zsh -c …` child, i.e. a Bash tool call in flight).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "kebab-case")]
#[ts(export, export_to = "../frontend/src/types/")]
pub enum AgentChildKind {
    Subagent,
    Shell,
}

/// Whether an [`AgentChild`] is still working. A shell is only ever
/// `Running` — it disappears from `ps` the moment it returns — while a
/// subagent that has handed back its report reads `Finished` and lingers
/// until its transcript falls out of the `cc::ACTIVE_SECS` window, exactly as
/// the live count already behaves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "kebab-case")]
#[ts(export, export_to = "../frontend/src/types/")]
pub enum AgentChildState {
    Running,
    Finished,
}

/// One piece of work hanging off a live session (mesa task 1277) — a subagent
/// or a shell — as the Agents panel's child cards show it.
///
/// Every field but `kind`/`name`/`state` is optional because each is a
/// best-effort read of something outside mesa (a transcript tail, a `ps`
/// row): an unreadable file yields a child with what is known rather than no
/// child at all.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
#[serde(rename_all = "camelCase")]
pub struct AgentChild {
    /// This child's own identity, where it has one: a subagent's transcript
    /// file stem (`agent-<name>-<hex>`), which is what
    /// `GET /api/cc/sessions/{id}/subagents/{agent_id}/chat` takes to open it
    /// in a read-only pane (mesa task 1278). A bounded pointer, so it belongs
    /// on the record beside the rest of the card.
    ///
    /// `None` for a shell, and not an omission: a `ps` row carries nothing
    /// transcript-derived, so a Bash call in flight has no identity beyond
    /// the command line already in `name`.
    #[serde(default)]
    pub id: Option<String>,
    pub kind: AgentChildKind,
    /// A subagent's `agentType` (from the transcript's `.meta.json` sidecar,
    /// falling back to the file stem), or a shell's command line. Bounded by
    /// `cc::sanitize_capped` like every other string mesa lifts out of an
    /// external file — untrusted text on a poll.
    pub name: String,
    /// The last thing a subagent did: its newest assistant prose, else the
    /// tool that message called. `None` for a shell — a Bash call in flight
    /// has produced no output yet — and for a subagent that has said nothing.
    #[serde(default)]
    pub detail: Option<String>,
    /// When this child started, as mesa's own stored timestamp text
    /// (`YYYY-MM-DD HH:MM:SS`, UTC) so the page parses it exactly as it parses
    /// a db timestamp. `None` when neither the transcript nor `ps` says.
    #[serde(default)]
    pub started_at: Option<String>,
    /// A subagent's occupied context window, the same
    /// `input + cache_read + cache_creation` figure a session's own
    /// `context_tokens` is. Always `None` for a shell.
    #[ts(type = "number | null")]
    #[serde(default)]
    pub context_tokens: Option<i64>,
    /// The model a subagent is running on now, the same "newest message that
    /// names one" figure a session's own `model` is. Always `None` for a
    /// shell: a `ps` row is all there is of one, and it names no model.
    #[serde(default)]
    pub model: Option<String>,
    /// What this child is for, in plain English (mesa task 1484). A
    /// subagent: the `description` in its `.meta.json` sidecar. A shell: the
    /// `description` on the parent's pending `Bash` call it was paired with
    /// (`agents::pair_shells`). `None` when unknown.
    #[serde(default)]
    pub description: Option<String>,
    /// A shell's real command, from the paired pending `Bash` call rather than
    /// the `zsh -c 'source …'` wrapper `ps` shows. `None` for a subagent and
    /// for a shell no pending call could be paired with.
    #[serde(default)]
    pub command: Option<String>,
    pub state: AgentChildState,
}

/// The Agents view for one project: the folder sessions are matched under
/// (the project's `local_path`) and the live sessions running there. `path`
/// is null when the project has no `local_path` — then `agents` is empty and
/// the UI explains how to link a folder.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct ProjectAgents {
    pub path: Option<String>,
    pub agents: Vec<AgentSession>,
}

/// The agent watcher's payload (naru task 1909, `docs/agent-watcher.md`): one
/// row per live session, subagent and shell, with the times the page needs to
/// draw a timeline. All times are Unix seconds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
#[serde(rename_all = "camelCase")]
pub struct AgentWatch {
    /// The server's clock when the payload was built.
    #[ts(type = "number")]
    pub now: i64,
    /// The window the rows' `runs` were clipped to (clamped 1..=60).
    #[ts(type = "number")]
    pub window_minutes: i64,
    pub rows: Vec<AgentWatchRow>,
}

/// The agent watcher's whole-machine feed (naru task 2540,
/// `docs/agent-watcher.md`): Naru's live voice at the centre, every running
/// job (task or workflow run) with its sub-agents, and everything queued.
/// A **view, never stored** — assembled per request by `core::orbit`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
#[serde(rename_all = "camelCase")]
pub struct AgentOrbit {
    /// The server's clock when the payload was built, Unix seconds.
    #[ts(type = "number")]
    pub now: i64,
    pub naru: OrbitNaru,
    /// False when the Claude Code session list could not be read (no
    /// `claude` binary): jobs are then still listed, with no sub-agents and
    /// state `idle`, rather than the whole feed failing.
    pub agents_available: bool,
    pub jobs: Vec<OrbitJob>,
    pub queue: Vec<OrbitQueued>,
    /// Every project a job or queued item names, with its colour, ordered by
    /// the project list's `sort_order`.
    pub projects: Vec<OrbitProject>,
}

/// The live voice at the centre of the orbit.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
#[serde(rename_all = "camelCase")]
pub struct OrbitNaru {
    /// A live session is running.
    pub active: bool,
    /// `off` (no session), `speaking` (a Naru turn younger than
    /// `orbit::SPEAKING_SECS` has not been played yet), `working` (the agent
    /// holds a turn: `working_since`), `resting` (`resting_since`), else
    /// `listening` (waiting on the person).
    pub state: String,
    #[ts(type = "number | null")]
    pub session_id: Option<i64>,
    #[ts(type = "number | null")]
    pub project_id: Option<i64>,
    /// The Claude Code session driving the conversation (naru task 2551):
    /// the panel row its spawn receipt names (`orbit::naru_session`), when
    /// one is bound and listed.
    pub agent_session_id: Option<String>,
    /// That session's sub-agents — its delegates, forks and background
    /// agents — read exactly as a task job's are.
    pub agents: Vec<OrbitAgent>,
    /// That session's own tool calls started in the last `orbit::TOOL_SECS`,
    /// oldest first.
    #[serde(default)]
    pub tools: Vec<OrbitTool>,
    /// The conversation's newest few turns with text, oldest first, each
    /// capped at `orbit::TURN_CHARS` characters.
    pub recent: Vec<OrbitTurn>,
}

/// One turn of the live conversation as the orbit's hover block shows it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
#[serde(rename_all = "camelCase")]
pub struct OrbitTurn {
    /// `user` or `naru`.
    pub role: String,
    pub text: String,
}

/// A project as the orbit colours it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
#[serde(rename_all = "camelCase")]
pub struct OrbitProject {
    #[ts(type = "number")]
    pub id: i64,
    pub name: String,
    /// `#rrggbb`, `orbit::project_color`: stable per project id.
    pub color: String,
}

/// One running job: a task being worked, or a running workflow run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
#[serde(rename_all = "camelCase")]
pub struct OrbitJob {
    /// `task` or `workflow`.
    pub kind: String,
    /// The task id, or the workflow run id.
    #[ts(type = "number")]
    pub id: i64,
    /// The workflow id, for a `workflow` job.
    #[ts(type = "number | null")]
    pub workflow_id: Option<i64>,
    /// The task's derived name, or the workflow's name.
    pub title: String,
    #[ts(type = "number | null")]
    pub project_id: Option<i64>,
    pub project_name: Option<String>,
    /// The project's colour, or `orbit::GLOBAL_COLOR` for a global workflow.
    pub color: String,
    /// A task: `plan` `recon` `build` `review` `verify`, a free word a stage
    /// driver or a `stage <word>` note declared (e.g. `deploy`, naru task
    /// 3157), or `working` when no stage was ever seen; the last stage stays
    /// between sub-agents. A workflow: the running node's title (`working`
    /// between nodes).
    pub stage: String,
    /// A task's distinct stages in first-seen order (its sub-agents' roles,
    /// stage drivers' stages and `stage <word>` notes): what it actually went
    /// through. Empty for a workflow job.
    #[serde(default)]
    pub stages: Vec<String>,
    /// 0..=1.
    pub progress: f64,
    /// True when `progress` is a guess from the stages seen so far rather
    /// than a count (subtasks done, workflow nodes run).
    pub progress_estimated: bool,
    /// `working`, `waiting` (on the person: a blocked session or a pending
    /// gate), `stalled` (the queue-watcher's watchdog) or `idle` (no live
    /// session holds it).
    pub state: String,
    /// The Claude Code session working it, when one was matched.
    pub session_id: Option<String>,
    #[ts(type = "number | null")]
    pub started_at: Option<i64>,
    pub agents: Vec<OrbitAgent>,
    /// Its sessions' own tool calls started in the last `orbit::TOOL_SECS`,
    /// oldest first (its sub-agents' are on each agent).
    #[serde(default)]
    pub tools: Vec<OrbitTool>,
    /// A task's acceptance bullet lines with their latest tick (naru task
    /// 3122, `receipt::acceptance_ticks`): the watcher shows them behind
    /// an `n/m checks` toggle (naru task 3157). Empty for a task with no bullet line and for a
    /// workflow job.
    #[serde(default)]
    pub checks: Vec<AcceptanceTick>,
}

/// One recent tool call of an orbit node (naru task 2568): what the page
/// bursts out of the node. `at` is the `tool_use` timestamp (Unix seconds).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
#[serde(rename_all = "camelCase")]
pub struct OrbitTool {
    #[ts(type = "number")]
    pub at: i64,
    pub name: String,
    /// The call's one-line input digest (`cc::watch_tool_summary`), `""` if none.
    pub summary: String,
    /// The result came back `is_error` (a failure or a denial).
    pub error: bool,
}

/// One sub-agent of a job (a subagent transcript, or a workflow node).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
#[serde(rename_all = "camelCase")]
pub struct OrbitAgent {
    pub key: String,
    /// `recon` `plan` `build` `review` `test` `check` or `agent` for a
    /// subagent; the node kind for a workflow step.
    pub role: String,
    /// The subagent's `agentType`, or the node's title. Bounded.
    pub label: String,
    #[serde(default)]
    pub detail: Option<String>,
    /// `working`, `waiting` (unfinished but silent past
    /// `orbit::QUIET_SECS`), or `done`.
    pub state: String,
    #[ts(type = "number | null")]
    pub started_at: Option<i64>,
    #[ts(type = "number | null")]
    pub last_event_at: Option<i64>,
    /// Its tool calls started in the last `orbit::TOOL_SECS`, oldest first.
    #[serde(default)]
    pub tools: Vec<OrbitTool>,
}

/// One queued item: a `todo` task or a timed workflow's next run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
#[serde(rename_all = "camelCase")]
pub struct OrbitQueued {
    /// `task` or `workflow`.
    pub kind: String,
    /// The task id, or the workflow id.
    #[ts(type = "number")]
    pub id: i64,
    pub title: String,
    #[ts(type = "number | null")]
    pub project_id: Option<i64>,
    pub project_name: Option<String>,
    pub color: String,
    /// A task with an unfinished dependency. Always false for a workflow.
    pub blocked: bool,
    /// A workflow's `next_run_at` (stored `YYYY-MM-DD HH:MM:SS` UTC text).
    pub next_run_at: Option<String>,
}

/// Which kind of thing an [`AgentWatchRow`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "kebab-case")]
#[ts(export, export_to = "../frontend/src/types/")]
pub enum AgentWatchKind {
    Session,
    Subagent,
    Shell,
}

/// One timeline row. Every field read from a transcript, `ps` or `lsof` is
/// best-effort: a miss costs the field, never the row.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
#[serde(rename_all = "camelCase")]
pub struct AgentWatchRow {
    /// `<session id>`, `<session id>/<agent id>`, `<session id>/pid:<n>` or
    /// `<session id>/cmd:<child index>:<name>`.
    pub key: String,
    pub kind: AgentWatchKind,
    pub session_id: String,
    /// The session row's key, for a subagent or shell.
    #[serde(default)]
    pub parent: Option<String>,
    /// Sanitized and bounded.
    pub label: String,
    #[serde(default)]
    pub detail: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[ts(type = "number | null")]
    #[serde(default)]
    pub started_at: Option<i64>,
    /// Working stretches inside the window, `[start, end]` Unix seconds;
    /// empty for a shell.
    #[ts(type = "Array<[number, number]>")]
    pub runs: Vec<(i64, i64)>,
    /// The newest transcript event, whatever the window.
    #[ts(type = "number | null")]
    #[serde(default)]
    pub last_event_at: Option<i64>,
    /// Set only when the transcript tail read was cut: nothing before this
    /// instant is known.
    #[ts(type = "number | null")]
    #[serde(default)]
    pub history_from: Option<i64>,
    /// A shell's output file mtime; `null` when it could not be read.
    #[ts(type = "number | null")]
    #[serde(default)]
    pub output_at: Option<i64>,
    pub finished: bool,
    /// Other tool calls inside the window as `[start, end, tool name,
    /// summary, error]` (Unix seconds; `summary` is a bounded one-line digest
    /// of the call's input, `""` if none); `end` is `-1` while no result yet;
    /// `error` is the result's `is_error` (a failure or a denial). Subagent
    /// launches and background shells are not here (they have their own row).
    #[ts(type = "Array<[number, number, string, string, boolean]>")]
    #[serde(default)]
    pub tools: Vec<(i64, i64, String, String, bool)>,
}

/// One configurable agent-spawn command as the Settings page sees it
/// (`core::config`, `docs/config.md`). Not stored in the db — this is a view
/// of `~/.mesa/config.json`, which is read fresh on every spawn.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct ConfigCommand {
    /// The config key: `queue-watcher` or `inbox-watcher` (and so on, see `config::ACTIONS`).
    pub action: String,
    /// The configured template, or `null` when the key is absent or blank.
    /// Null is "falling back to `default`", never "run nothing".
    pub value: Option<String>,
    /// The built-in template used while `value` is null.
    pub default: String,
    /// The `{}`-delimited placeholders this action offers. Any other one is a
    /// save-time error, so the editor can list these as the whole vocabulary.
    /// Each is substituted in the script shell-quoted for where it sits, and
    /// one with no value on a given call is the empty string. The library's
    /// `{prompt:<name>}` form is offered to every action and is not listed.
    pub placeholders: Vec<String>,
}

/// One model family's rates, USD per **1M tokens**. All four are explicit —
/// mesa never derives a cache rate from the input rate, because the
/// relationship is a pricing convention, not arithmetic mesa gets to assume.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct ModelRates {
    pub input: f64,
    pub output: f64,
    pub cache_read: f64,
    /// A cache write with the default 5-minute TTL.
    pub cache_write: f64,
    /// A cache write with the 1-hour TTL (naru task 2603). Optional on input:
    /// a row written before the field existed reads it as `cache_write`, so
    /// an existing config prices exactly as it did.
    pub cache_write_1h: f64,
    /// Optional context-size tiers: a request whose prompt is strictly over a
    /// tier's `above_tokens` is priced wholly at that tier's rates (the
    /// tier with the largest threshold below the prompt wins). Stored
    /// ascending by threshold, thresholds unique. Empty = one flat rate, and
    /// the key is then omitted so output is byte-identical.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(as = "Option<Vec<ContextTier>>", optional)]
    pub tiers: Vec<ContextTier>,
}

/// The rates a request pays when its prompt (input + cache read + cache
/// creation tokens) is strictly over `above_tokens`; every token kind of that
/// request, output included, is priced at these. USD per **1M tokens**.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct ContextTier {
    #[ts(type = "number")]
    pub above_tokens: u64,
    pub input: f64,
    pub output: f64,
    pub cache_read: f64,
    pub cache_write: f64,
    /// As [`ModelRates::cache_write_1h`]: absent on input reads as `cache_write`.
    pub cache_write_1h: f64,
}

/// What a [`ModelRates`] is read from: the same fields with
/// `cache_write_1h` optional, defaulting to the 5-minute rate.
#[derive(Deserialize)]
struct ModelRatesIn {
    input: f64,
    output: f64,
    cache_read: f64,
    cache_write: f64,
    #[serde(default)]
    cache_write_1h: Option<f64>,
    #[serde(default)]
    tiers: Vec<ContextTier>,
}

impl<'de> Deserialize<'de> for ModelRates {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        ModelRatesIn::deserialize(d).map(Into::into)
    }
}

impl From<ModelRatesIn> for ModelRates {
    fn from(r: ModelRatesIn) -> Self {
        ModelRates {
            input: r.input,
            output: r.output,
            cache_read: r.cache_read,
            cache_write: r.cache_write,
            cache_write_1h: r.cache_write_1h.unwrap_or(r.cache_write),
            tiers: r.tiers,
        }
    }
}

/// [`ContextTier`]'s twin of [`ModelRatesIn`].
#[derive(Deserialize)]
struct ContextTierIn {
    above_tokens: u64,
    input: f64,
    output: f64,
    cache_read: f64,
    cache_write: f64,
    #[serde(default)]
    cache_write_1h: Option<f64>,
}

impl<'de> Deserialize<'de> for ContextTier {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        ContextTierIn::deserialize(d).map(Into::into)
    }
}

impl From<ContextTierIn> for ContextTier {
    fn from(t: ContextTierIn) -> Self {
        ContextTier {
            above_tokens: t.above_tokens,
            input: t.input,
            output: t.output,
            cache_read: t.cache_read,
            cache_write: t.cache_write,
            cache_write_1h: t.cache_write_1h.unwrap_or(t.cache_write),
        }
    }
}

impl ModelRates {
    /// The one rate-selection rule: the flat rates, or the tier with the
    /// largest threshold strictly below `prompt_tokens` (returned as flat
    /// rates). Order of `tiers` does not matter. Every cost formula goes
    /// through this.
    pub fn for_prompt(&self, prompt_tokens: i64) -> ModelRates {
        let p = prompt_tokens.max(0) as u64;
        match self
            .tiers
            .iter()
            .filter(|t| p > t.above_tokens)
            .max_by_key(|t| t.above_tokens)
        {
            Some(t) => ModelRates {
                input: t.input,
                output: t.output,
                cache_read: t.cache_read,
                cache_write: t.cache_write,
                cache_write_1h: t.cache_write_1h,
                tiers: Vec::new(),
            },
            None => ModelRates {
                input: self.input,
                output: self.output,
                cache_read: self.cache_read,
                cache_write: self.cache_write,
                cache_write_1h: self.cache_write_1h,
                tiers: Vec::new(),
            },
        }
    }

    /// USD for one request — the one cost formula. `cache_creation` is every
    /// cache-write token; `cache_creation_1h` is the part written with the
    /// 1-hour TTL, `None` when the usage carried no TTL split, in which case
    /// every write pays the 5-minute rate (the API's default TTL).
    pub fn cost(
        &self,
        input: i64,
        output: i64,
        cache_read: i64,
        cache_creation: i64,
        cache_creation_1h: Option<i64>,
    ) -> f64 {
        let r = self.for_prompt(input + cache_read + cache_creation);
        let one_hour = cache_creation_1h
            .unwrap_or(0)
            .clamp(0, cache_creation.max(0));
        (input as f64 * r.input
            + output as f64 * r.output
            + cache_read as f64 * r.cache_read
            + (cache_creation - one_hour) as f64 * r.cache_write
            + one_hour as f64 * r.cache_write_1h)
            / 1_000_000.0
    }
}

/// One model-family price row as the Settings page sees it (`core::config`,
/// `docs/config.md`). Like [`ConfigCommand`] this is a view of
/// `~/.mesa/config.json`, not db state, and the same null-means-fallback rule
/// applies.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct ConfigPrice {
    /// The model-family **prefix**, matched with `starts_with` against a
    /// transcript's model id (`claude-opus`, `claude-opus-5-mini`, …).
    pub prefix: String,
    /// The configured rates, or `null` when the prefix is absent from the
    /// config — then `default` is what applies.
    pub value: Option<ModelRates>,
    /// The built-in rates behind this prefix, or `null` for a prefix the user
    /// added that the binary knows nothing about (then `value` is the only
    /// thing keeping the row alive, and clearing it deletes the row).
    pub default: Option<ModelRates>,
}

/// One `serve` setting that is a number (the port), as the Settings page sees
/// it (mesa task 1621): what the config says, the built-in default, what this
/// run is using and the command-line flag pinning it, if any.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct ServeNumberSetting {
    /// The configured value, or `null` when the config says nothing.
    pub value: Option<u32>,
    /// The built-in default behind a `null` value.
    pub default: u32,
    /// The value this process is running with (port) or would use now.
    pub effective: u32,
    /// The value the command line pinned, or `null`; set means the config
    /// value is ignored this run.
    pub flag: Option<u32>,
}

/// [`ServeNumberSetting`]'s twin for an on/off setting.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct ServeBoolSetting {
    pub value: Option<bool>,
    pub default: bool,
    pub effective: bool,
    pub flag: Option<bool>,
}

/// [`ServeNumberSetting`]'s twin for the `allow-host` list.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct ServeHostsSetting {
    pub value: Option<Vec<String>>,
    pub default: Vec<String>,
    pub effective: Vec<String>,
    /// The hosts the command line named, or `null` when it named none.
    pub flag: Option<Vec<String>>,
}

/// The `serve` section as the Settings page sees it (`GET
/// /api/config/serve`, mesa task 1621): every `naru serve` startup flag as a
/// config key. `port`, `lan` and `allow_host` are read once at start, so a
/// change needs a restart (`restart_required`); the five watcher switches are
/// read on every tick.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct ConfigServe {
    pub port: ServeNumberSetting,
    pub lan: ServeBoolSetting,
    pub allow_host: ServeHostsSetting,
    pub watch_queue: ServeBoolSetting,
    pub watch_inbox: ServeBoolSetting,
    pub watch_cost: ServeBoolSetting,
    pub watch_retro: ServeBoolSetting,
    pub watch_workflows: ServeBoolSetting,
    /// True when the port, LAN switch or allowed hosts the config would give a
    /// fresh start differ from what this process is running with.
    pub restart_required: bool,
}

/// The watcher settings as the Settings page sees them (`core::config`,
/// `docs/config.md`, mesa task 777). A third view of `~/.mesa/config.json`
/// beside [`ConfigCommand`] and [`ConfigPrice`], with the same
/// null-means-fallback rule: an absent value is the built-in default, and
/// writing `null` back is how the user restores it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct ConfigWatchers {
    /// How many watcher agents the queue-watcher may have running per project,
    /// or `null` when the config says nothing — then `queue_concurrency_default`
    /// is what applies.
    pub queue_concurrency: Option<u32>,
    /// The built-in limit mesa ships (1), so the editor can show what blank
    /// means without hardcoding it.
    pub queue_concurrency_default: u32,
    /// How many hours `serve --watch-retro` waits between two retrospectives
    /// (mesa task 1158, `docs/retro.md`), or `null` when the config says
    /// nothing — then `retro_interval_hours_default` applies. `ts(skip)`: the
    /// retrospective has no page, so the Settings editor neither shows nor
    /// writes this key, and an absent key on `PUT` is left alone.
    #[ts(skip)]
    pub retro_interval_hours: Option<u32>,
    /// The built-in cadence mesa ships (72), for the same reason as
    /// `queue_concurrency_default`.
    #[ts(skip)]
    pub retro_interval_hours_default: u32,
    /// Minutes a dispatched agent may stay silent on an `in_progress` task
    /// before the stall watchdog acts (naru task 1953), or `null` for
    /// `stall_minutes_default`. `ts(skip)` like `retro_interval_hours`.
    #[ts(skip)]
    pub stall_minutes: Option<u32>,
    /// The built-in threshold (20).
    #[ts(skip)]
    pub stall_minutes_default: u32,
    /// The model router's switch (naru task 2683), `"on"` | `"off"`, or `null`
    /// for the default (`"on"`). `ts(skip)` like the keys above.
    #[ts(skip)]
    pub model_router: Option<String>,
}

/// The speech settings as the Settings page sees them (`core::config`,
/// `docs/config.md`, mesa task 822) — a fourth view of `~/.mesa/config.json`,
/// with the same null-means-fallback rule as [`ConfigWatchers`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct ConfigSpeech {
    /// The configured voice for the inbox's play button, or `null` when the
    /// config says nothing — then the synthesiser's own default applies and
    /// mesa passes no `-v` at all.
    pub voice: Option<String>,
    /// Every voice the naru-audio daemon reports, so the
    /// editor can offer a list. **Empty means mesa could not ask** — a daemon
    /// that is down — never "there are no voices", so an empty list
    /// is a reason to accept a typed name, not to refuse one. On naru-audio
    /// these are the voices of the configured `model` — or of the one
    /// `GET /api/config/speech?model=` named (mesa task 1425).
    pub voices: Vec<String>,
    /// The names in `voices` that are **cloned** voices (mesa task 1430) —
    /// the ones naru-audio can export. Empty on a daemon too old to mark them.
    pub cloned: Vec<String>,
    /// The configured text-to-speech model (mesa task 1425), or `null` when the
    /// config says nothing — then naru-audio speaks in its own default model.
    pub model: Option<String>,
    /// Every text-to-speech model naru-audio lists (`GET /v1/models`,
    /// `x_kind == "tts"`). Empty when Naru could not ask.
    pub models: Vec<String>,
    /// Each of `models`' capabilities (mesa task 1455) — which of the voice
    /// dropdown, the clone form and the design panel a model on `models`
    /// supports, so the editor can follow whichever model is drafted rather
    /// than always the daemon's own default. Empty whenever `models` is.
    pub capabilities: Vec<SpeechModelCaps>,
    /// How fast the page plays everything Naru speaks (mesa task 1560),
    /// 0.75..=1.5, `1` when the config says nothing or holds a bad value.
    /// Applied client-side with pitch preserved; the engine never sees it.
    pub speed: f64,
}

/// One text-to-speech model's advertised capabilities (`GET /v1/models`,
/// mesa task 1455, `docs/config.md`): whether it clones a reference
/// recording, whether that clone needs a transcript alongside it, whether it
/// can design a voice from a description (the daemon's `x_instruct`), and
/// whether it is naru-audio's own default model — the one a blank `model`
/// setting actually speaks in, which is what a blank drafted model resolves
/// to when the editor needs to know a specific model's capabilities.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct SpeechModelCaps {
    pub model: String,
    pub default: bool,
    pub clone: bool,
    pub clone_requires_transcript: bool,
    pub design: bool,
}

/// A cloned voice just added to naru-audio (mesa task 1418,
/// `POST /api/config/speech/voices`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct AddedVoice {
    /// The voice's id — the name it was added under.
    pub voice: String,
    /// The clip's length in seconds, as the daemon measured it.
    pub duration: Option<f64>,
    /// The text-to-speech models whose voice list now has it. Only a model
    /// that clones lists cloned voices, so this is where it can be picked;
    /// empty when Naru could not ask.
    pub models: Vec<String>,
}

/// A cloned voice as one file (mesa task 1430,
/// `GET /api/config/speech/voices/{name}`, `docs/config.md`): what Settings'
/// **export** downloads and **import** reads back, on this machine or
/// another. `format` is always `"naru-voice"` and `version` `1`; a reader
/// refuses anything else rather than guess at it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct VoiceExport {
    /// Always `"naru-voice"`.
    pub format: String,
    /// The format's version, `1`.
    pub version: u32,
    /// The voice's name where it was exported — the default name on import.
    pub name: String,
    /// Exactly what the clip says: the voice's transcript. May be empty for
    /// a voice cloned onto a model that never needed one.
    pub text: String,
    /// The clip (naru-audio's `ref.wav`), byte for byte, as standard base64.
    pub wav_base64: String,
    /// The model the voice was cloned for (mesa task 1455), `null` for a
    /// file exported before this field existed — a version-1-compatible
    /// addition, `docs/config.md` says a reader ignores keys it doesn't
    /// know, so an older reader is unaffected. Importing such a file to a
    /// different model is refused; one with no `model` is always allowed,
    /// landing on whichever model the import names.
    pub model: Option<String>,
}

/// What the Settings page's **design a voice** panel needs (mesa task 1426,
/// `GET /api/config/speech/design`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct VoiceDesign {
    /// Whether naru-audio has `model` (below) pulled. `false` when
    /// Naru could not ask the daemon.
    pub available: bool,
    /// The voice-design model this reflects (mesa task 1455) — the one the
    /// editor's `?model=` named, echoed back for the `naru-audio pull` hint;
    /// blank when none was named.
    pub model: String,
    /// The short line an audition reads.
    pub sample: String,
    /// The reference script a kept design reads — the saved clone's
    /// transcript.
    pub reference: String,
}

/// The ambient listener's wake words (`core::config`, `docs/config.md`, naru
/// tasks 1769 and 2622): the whole list naru-audio wakes on. Stored in
/// `~/.mesa/config.json` as `"ambient": {"wake_words": [..]}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct ConfigAmbient {
    /// The wake words as stored, trimmed and free of case-insensitive
    /// duplicates; `["Naru"]` when never configured, `[]` for "voice wake off".
    /// The first is the primary one, the assistant's name.
    pub wake_words: Vec<String>,
}

/// The listen settings as the Settings page sees them (`core::config`,
/// `docs/config.md`, mesa task 955) — the input-side mirror of
/// [`ConfigSpeech`]: the model the naru-audio speech-to-text daemon is
/// run with, plus the models it offers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct ConfigListen {
    /// The configured model `live transcribe` sends the daemon, or `null`
    /// when the config says nothing — then the daemon picks its own default.
    pub model: Option<String>,
    /// Every speech-to-text model the daemon reports, so the
    /// editor can offer a list. **Empty means mesa could not ask** — a daemon
    /// that is down — never "there are no models", so an empty
    /// list is a reason to accept a typed name, not to refuse one.
    pub models: Vec<String>,
    /// What the **page** listens with (mesa task 1388), verbatim: `"server"`,
    /// `"browser"`, or `null` when the config says nothing.
    pub engine: Option<String>,
    /// The built-in page engine (`"server"`).
    pub engine_default: String,
    /// The speech vocabulary (naru task 1754), verbatim — naru-audio's
    /// `hotwords` text — or `null` when none is configured.
    pub vocabulary: Option<String>,
    /// The speech-to-text models whose backend uses the vocabulary
    /// (`x_hotwords` on the daemon's model list). Empty when the daemon could not be asked.
    pub hotword_models: Vec<String>,
    /// The daemon's default speech-to-text model, so the page can judge the
    /// vocabulary for a model nobody configured; `null` when unknown.
    pub default_model: Option<String>,
}

/// The `naru-audio` settings as the Settings page sees them (`core::config`,
/// `docs/config.md`, mesa task 1388): where the daemon listens, verbatim
/// (`null` when the config says nothing) beside its built-in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct ConfigAudio {
    /// The configured daemon URL, or `null`. `NARU_AUDIO_URL` overrides it
    /// where it is used, not here.
    pub url: Option<String>,
    /// The built-in daemon URL (`http://127.0.0.1:7870`).
    pub url_default: String,
    /// The `NARU_AUDIO_URL` (or `MESA_AUDIO_URL`) value when it is set and
    /// valid — the address actually in force, overriding `url`; else `null`.
    pub url_env: Option<String>,
}

/// What `POST /api/config/audio/test` answers (naru task 1793): one
/// uncached `/health` check of a daemon address, never an error for an
/// unreachable one (that is `state: "daemon_down"`).
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct AudioTestResult {
    /// The address that was asked.
    pub url: String,
    pub state: crate::core::audio::AudioState,
    /// The sentence to show the person; `null` when ready.
    pub message: Option<String>,
    /// The daemon is older than the minimum naru-audio version this Naru
    /// needs, or reports none (naru task 2282); `null` otherwise.
    pub version_warning: Option<String>,
}

/// The `appearance` settings as the Settings page sees them (`core::config`,
/// `docs/config.md`, naru task 1784): the saved colour theme, verbatim (`null`
/// when the config says nothing) beside its built-in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct ConfigAppearance {
    /// `"system"`, a theme id (`dark`, `light`, `contrast`, `crimson`, `custom-<n>`), or `null`.
    pub theme: Option<String>,
    /// The built-in setting (`"system"`).
    pub theme_default: String,
    /// The active custom theme with its derived vars when `theme` is an
    /// existing `custom-<n>` id; `null` otherwise (a dangling id reads back
    /// verbatim and the page treats it as `system`).
    pub custom: Option<Theme>,
    /// The live mark's skin id (`waveform`, naru task 2120), verbatim, or
    /// `null`; the page falls back to the default for an unknown id.
    pub mark_skin: Option<String>,
    /// The built-in skin (`"waveform"`).
    pub mark_skin_default: String,
    /// Whether the expanded nav shows its corner mark (naru task 2607):
    /// `false` only when the config says `"nav-mark": "off"`.
    pub nav_mark: bool,
}

/// A user-made live mark skin (naru task 2122, `docs/mark-skins.md`): one
/// self-contained HTML document the page runs in a sandboxed iframe.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct MarkSkinRecord {
    /// `custom-<n>`, never reissued after a delete.
    pub id: String,
    pub name: String,
    /// The HTML document, at most 64 KiB.
    pub body: String,
    pub created_at: String,
    pub updated_at: String,
}

/// A [`MarkSkinRecord`] without its body (`GET /api/mark-skins`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct MarkSkinSummary {
    pub id: String,
    pub name: String,
    pub created_at: String,
    pub updated_at: String,
}

/// The live-conversation settings as the Settings page sees them
/// (`core::config`, `docs/config.md`, mesa task 867) — a fifth view of
/// `~/.mesa/config.json`, with the same null-means-fallback rule as
/// [`ConfigWatchers`].
///
/// This used to carry the instruction block a live agent is spawned with too
/// (`prompt`/`default_prompt`), but that moved to the library as of mesa task
/// 919 — it is now the `naru-live` agent definition (mesa task 1068), edited
/// on `#/library` rather than here.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct ConfigLive {
    /// How long a settled dictation draft waits before the page sends it, in
    /// milliseconds, or `null` when the config says nothing — then
    /// `auto_send_ms_default` is the wait (mesa task 886).
    pub auto_send_ms: Option<u32>,
    /// The wait mesa ships (`core::config::DEFAULT_LIVE_AUTO_SEND_MS`), so the
    /// page has the number to fall back to without a second copy of it in
    /// TypeScript.
    pub auto_send_ms_default: u32,
    /// The context size in tokens past which the live agent hands the
    /// conversation off, or `null` when the config says nothing (mesa task
    /// 1606).
    pub handoff_tokens: Option<u32>,
    /// The threshold mesa ships (`core::config::DEFAULT_LIVE_HANDOFF_TOKENS`).
    pub handoff_tokens_default: u32,
    /// How much longer than the auto-send wait the page holds a recording
    /// that ends mid-sentence, in milliseconds, or `null` when the config says
    /// nothing (naru task 2648). `0` turns the hold off.
    pub fragment_grace_ms: Option<u32>,
    /// The extra wait Naru ships (`core::config::DEFAULT_LIVE_FRAGMENT_GRACE_MS`).
    pub fragment_grace_ms_default: u32,
}

/// The cost-guard settings as the Settings page sees them (`core::config`,
/// `docs/cost-guard.md`, mesa task 1018) — a sixth view of
/// `~/.mesa/config.json`, with the same null-means-fallback rule as
/// [`ConfigWatchers`]: an absent value is the built-in threshold, and writing
/// `null` back is how the user restores it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct ConfigGuard {
    /// Dollars of estimated spend in the guard window at which a live session
    /// is reported, or `null` when the config says nothing.
    pub cost_usd: Option<f64>,
    /// The built-in dollar ceiling mesa ships.
    pub cost_usd_default: f64,
    /// Tokens in the guard window at which a live session is reported, or
    /// `null` when the config says nothing.
    #[ts(type = "number | null")]
    pub total_tokens: Option<i64>,
    /// The built-in token ceiling mesa ships.
    #[ts(type = "number")]
    pub total_tokens_default: i64,
    /// The share of a session's tokens that must be cache reads for the
    /// spin-loop rule to fire (0.5..=1.0), or `null` for the built-in.
    pub cache_read_share: Option<f64>,
    /// The built-in cache-read share mesa ships.
    pub cache_read_share_default: f64,
    /// The token floor under which the spin-loop rule never fires — what stops
    /// a tiny session at 100% cache-read from being called a runaway — or
    /// `null` for the built-in.
    #[ts(type = "number | null")]
    pub cache_read_min_tokens: Option<i64>,
    /// The built-in spin-loop token floor mesa ships.
    #[ts(type = "number")]
    pub cache_read_min_tokens_default: i64,
    /// How many identical trivial `Bash` calls in a row fire the `repeat`
    /// rule, or `null` for the built-in.
    #[ts(type = "number | null")]
    pub repeat_count: Option<i64>,
    /// The built-in repeat count mesa ships.
    #[ts(type = "number")]
    pub repeat_count_default: i64,
    /// The context ceiling the `context` rule fires at, or `null` for the
    /// built-in.
    #[ts(type = "number | null")]
    pub context_tokens: Option<i64>,
    /// The built-in context ceiling mesa ships.
    #[ts(type = "number")]
    pub context_tokens_default: i64,
    /// What the watcher does about a breach — `"stop"` or `"report"` — or
    /// `null` for the built-in.
    pub action: Option<String>,
    /// The built-in action mesa ships (`"stop"`).
    pub action_default: String,
}

/// The global keyboard shortcuts as the Settings page sees them
/// (`core::config`, `docs/keyboard.md`, mesa task 1079) — an eighth view of
/// `~/.mesa/config.json`, with the same null-means-fallback rule as
/// [`ConfigWatchers`]: an action the config says nothing about answers to the
/// chords mesa ships, and writing `null` back is how the user restores them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct ConfigKeymap {
    /// Every action mesa binds, in the order `config::KEYMAP_ACTIONS` ships
    /// them — a list rather than a map so the page renders the rows in one
    /// settled order without holding a second copy of it.
    pub actions: Vec<ConfigKeymapAction>,
}

/// One rebindable action: what the config says, and what mesa ships behind it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct ConfigKeymapAction {
    /// The action id (`command-palette`, `focus-left`, …). The label beside it
    /// is the page's own: it is copy, not contract.
    pub action: String,
    /// The configured chords, or `null` when the config says nothing about
    /// this action — then `default` is what applies. A **list**, because the
    /// spatial nav answers to a letter and an arrow alike.
    pub value: Option<Vec<String>>,
    /// The chords mesa ships for this action, so the editor can show what
    /// "reset" means without a second copy of the table.
    pub default: Vec<String>,
}

/// Working-tree git status of one repo folder (see `core::git`). Decorative
/// sidebar data: absence (no repo, no git) is represented by omission, not by
/// a degenerate value.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct GitStatus {
    /// Current branch name; short commit id when HEAD is detached.
    pub branch: String,
    /// Changed + untracked + conflicted paths (working tree and index).
    #[ts(type = "number")]
    pub dirty: i64,
    /// Commits ahead of upstream; 0 when no upstream is set.
    #[ts(type = "number")]
    pub ahead: i64,
    /// Commits behind upstream; 0 when no upstream is set.
    #[ts(type = "number")]
    pub behind: i64,
}

/// One row of `GET /api/git-status`: the status of one project's
/// `local_path`. Projects without a live repo folder are omitted.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct ProjectGitStatus {
    #[ts(type = "number")]
    pub project_id: i64,
    pub git: GitStatus,
}

/// One row of `GET /api/projects/ahead` (naru task 3186): how many commits
/// the project's `local_path` repo has on its default branch that
/// `origin/<branch>` does not (`core::git::origin_ahead_of`, as of the last
/// fetch). Projects with no repo folder, no `origin` or no default branch
/// pair are omitted.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct ProjectAhead {
    #[ts(type = "number")]
    pub project_id: i64,
    pub branch: String,
    pub ahead: u32,
}

/// `GET /api/projects/{id}/version`: the version of the app in a project's
/// `local_path`, read out of its package manifest (`core::version`). Derived
/// on every read, never stored. Both fields are `None` — the quiet empty
/// shape, never an error — when there is no folder or no usable manifest.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct ProjectVersion {
    pub version: Option<String>,
    /// The bare manifest filename the version came from, e.g. "Cargo.toml".
    pub source: Option<String>,
}

/// `GET /api/version`: the running binary's own version
/// (`CARGO_PKG_VERSION`), shown under the wordmark in the app header, and
/// the build stamp `build.rs` baked in (naru task 2655), so a script can
/// prove the running server is the binary it just installed.
/// Unrelated to `ProjectVersion` above, which reads a *project's* manifest.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct NaruVersion {
    pub version: String,
    /// Short git commit, `-dirty` appended when tracked files differed from
    /// it at build time; `unknown` when built without git.
    pub commit: String,
    /// UTC build time, RFC 3339 (`2026-11-09T05:40:00Z`).
    pub built_at: String,
}

/// `GET /api/system` and `mesa system`: a live reading of the host the mesa
/// server is running on (`core::system`). Derived on every read, never
/// stored — mesa keeps no history of it.
///
/// Every field a platform may decline to report is `Option`, and `None` means
/// **this host did not say**, never zero: a `null` and a reading of `0` are
/// different facts and the UI must not draw them the same way.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct SystemInfo {
    // Every byte count is a `u64` in Rust but `number` in TypeScript: JSON
    // has one number type and `JSON.parse` hands the page a `number`, so the
    // `bigint` ts-rs would infer would be a lie about what actually arrives
    // (the `ProjectGitStatus::project_id` precedent). None of these can reach
    // 2^53 on hardware that exists.
    #[ts(type = "number")]
    pub ram_total_bytes: u64,
    #[ts(type = "number")]
    pub ram_used_bytes: u64,
    #[ts(type = "number")]
    pub swap_total_bytes: u64,
    #[ts(type = "number")]
    pub swap_used_bytes: u64,
    /// The first CPU's brand string, e.g. "Apple M1 Pro".
    pub cpu_model: Option<String>,
    /// Physical cores; `None` where the platform will not say.
    pub cpu_cores: Option<u32>,
    /// Logical cores (hardware threads) — always known, since it is the
    /// length of the per-core list below.
    pub cpu_logical: u32,
    /// Overall utilisation, 0–100, across the whole sampling window.
    pub cpu_usage_pct: f64,
    /// Per logical core, in `cpu_logical` order.
    pub cpu_per_core_pct: Vec<f64>,
    /// 1/5/15-minute load average; `None` where the platform has no such
    /// idea (Windows), rather than three misleading zeroes.
    pub load_average: Option<[f64; 3]>,
    pub gpu: Option<GpuInfo>,
    #[ts(type = "number")]
    pub uptime_secs: u64,
    /// The volume holding mesa's own database — not the whole machine's
    /// storage, since that is the one disk a mesa user can fill.
    #[ts(type = "number | null")]
    pub disk_total_bytes: Option<u64>,
    #[ts(type = "number | null")]
    pub disk_free_bytes: Option<u64>,
    /// Resident set size of the mesa process itself.
    #[ts(type = "number | null")]
    pub process_rss_bytes: Option<u64>,
    pub os: Option<String>,
    pub hostname: Option<String>,
}

/// The host's display adapter, as `system_profiler` reports it (macOS only —
/// `SystemInfo::gpu` is `None` everywhere else). `usage_pct` is always `None`
/// today: real utilisation needs privileged `powermetrics`, so mesa reports
/// nothing rather than a number it cannot stand behind.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct GpuInfo {
    pub name: String,
    /// Absent on Apple silicon, where the GPU shares system memory.
    #[ts(type = "number | null")]
    pub vram_bytes: Option<u64>,
    pub usage_pct: Option<f64>,
}

/// One reading of the host for the agent watcher's sparklines (naru task
/// 2540, `docs/system.md`). Every value the host may decline is `None`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
#[serde(rename_all = "camelCase")]
pub struct SystemSample {
    /// Unix seconds.
    #[ts(type = "number")]
    pub at: i64,
    pub cpu_pct: f64,
    #[ts(type = "number")]
    pub mem_used_bytes: u64,
    #[ts(type = "number")]
    pub mem_total_bytes: u64,
    /// GPU utilisation from `ioreg` (`IOAccelerator`'s `Device Utilization
    /// %`, macOS, no privileges); `None` when it could not be read.
    pub gpu_pct: Option<f64>,
    /// The volume holding Naru's database, as `SystemInfo::disk_*`.
    #[ts(type = "number | null")]
    pub disk_used_bytes: Option<u64>,
    #[ts(type = "number | null")]
    pub disk_total_bytes: Option<u64>,
}

/// `GET /api/system/stats`: the newest sample plus a short history, oldest
/// first (the newest is also the last entry of `history`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
#[serde(rename_all = "camelCase")]
pub struct SystemStats {
    pub sample: SystemSample,
    pub history: Vec<SystemSample>,
    /// The least spacing between samples, seconds: a poll sooner than this
    /// gets the same newest sample back.
    #[ts(type = "number")]
    pub interval_secs: i64,
    /// False when this host cannot report GPU utilisation at all (every
    /// `gpu_pct` is then `None`) — the page says "unavailable", never 0.
    pub gpu_available: bool,
}

/// One changed/untracked/conflicted path from `git status --porcelain=v2`
/// (see `core::git::view_of`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct GitFile {
    /// Two-char XY status pair, verbatim from porcelain v2:
    /// '1' lines → XY (e.g. "M.", ".M", "MM"), '2' lines → XY (e.g. "R."),
    /// '?' lines → "??", 'u' lines → XY (e.g. "UU").
    /// X = staged column, Y = unstaged column, '.' = unchanged.
    pub status: String,
    /// Current path (rename target for '2' lines).
    pub path: String,
    /// Rename/copy source path ('2' lines only), else None.
    pub orig_path: Option<String>,
    /// The entry is a submodule: porcelain v2's `<sub>` field starts with
    /// `S`. Defaulted so JSON written before this field still reads.
    #[serde(default)]
    pub submodule: bool,
}

/// The live repo behind a project's `local_path`: the sidebar summary plus
/// the per-file change list (see `core::git::view_of`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct GitRepoView {
    /// Reuses the existing GitStatus (branch, dirty, ahead, behind).
    pub status: GitStatus,
    /// Same order git printed them (stable enough; UI does not re-sort).
    pub files: Vec<GitFile>,
    /// An operation in progress in this worktree: exactly one of `"merge"`,
    /// `"rebase"`, `"cherry-pick"`, `"revert"`, `"bisect"`, else None.
    #[serde(default)]
    pub operation: Option<String>,
    /// A staleness token for the staged set (naru task 2801): it changes when
    /// a staged entry's path, mode or content does, and only then. The commit
    /// route takes it back as `staged_digest`. Not a security boundary.
    #[serde(default)]
    pub staged_digest: String,
}

/// One entry from `git worktree list --porcelain` (see
/// `core::git::worktrees_of`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct GitWorktree {
    /// Absolute path of this worktree's checkout.
    pub path: String,
    /// Checked-out branch name; None when detached.
    pub branch: Option<String>,
    /// HEAD commit, full sha.
    pub head: String,
    /// True for the worktree at the project's own `local_path` — the one
    /// mesa is anchored to, highlighted in the UI as "current".
    pub is_current: bool,
    /// The first entry git lists: the main checkout (or the bare repo).
    #[serde(default)]
    pub is_main: bool,
    /// HEAD is detached (`branch` is None).
    #[serde(default)]
    pub detached: bool,
    /// A bare repository entry (`head` is empty, there is no working tree).
    #[serde(default)]
    pub bare: bool,
    /// `git worktree lock`ed; `lock_reason` is its text, if any.
    #[serde(default)]
    pub locked: bool,
    #[serde(default)]
    pub lock_reason: Option<String>,
    /// Git considers it prunable (its folder is gone); `prunable_reason` is
    /// git's explanation.
    #[serde(default)]
    pub prunable: bool,
    #[serde(default)]
    pub prunable_reason: Option<String>,
}

/// The slow per-worktree facts behind `GET .../git/worktrees`
/// (`core::git::worktree_details_of`). Every field is None when it does not
/// apply (bare, prunable, folder missing, main entry, git failed).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct GitWorktreeDetail {
    /// Matches `GitWorktree.path`.
    pub path: String,
    /// Changed-file count (`git status --porcelain=v2`).
    pub changed: Option<u32>,
    /// Commits this worktree's HEAD has that the main checkout's HEAD lacks.
    /// As of the last fetch: Naru never fetches.
    pub ahead: Option<u32>,
    /// Commits the main checkout's HEAD has that this one lacks.
    pub behind: Option<u32>,
    /// HEAD commit subject.
    pub subject: Option<String>,
    /// HEAD commit committer date, ISO 8601 strict.
    pub date: Option<String>,
}

/// `GET /api/projects/{id}/git/worktrees` response. Ladder: path null = no
/// local_path; details null = folder gone / not a repo; never an error.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct ProjectGitWorktreeDetails {
    pub path: Option<String>,
    /// Branch the main checkout is on (what ahead/behind is measured
    /// against); None when detached, bare or unknown.
    pub base_branch: Option<String>,
    pub details: Option<Vec<GitWorktreeDetail>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export, export_to = "../frontend/src/types/")]
pub enum GitBranchKind {
    Local,
    Remote,
}

/// One row of `GET .../git/branches` (`core::git::branches_of`), every field
/// from one `git for-each-ref` call.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct GitBranch {
    /// Short name: `feat/x`, or `origin/feat/x` for a remote branch.
    pub name: String,
    pub kind: GitBranchKind,
    /// The remote's name, for a remote branch.
    pub remote: Option<String>,
    pub hash: String,
    pub short_hash: String,
    /// Tip commit committer date, ISO 8601 strict.
    pub date: String,
    pub subject: String,
    /// Short upstream name (`origin/main`), when one is configured.
    pub upstream: Option<String>,
    /// The upstream is configured but no longer exists.
    pub upstream_gone: bool,
    /// Versus the upstream (as of the last fetch); None with no upstream or
    /// a gone one.
    pub ahead: Option<u32>,
    pub behind: Option<u32>,
    /// Checked out in the directory the request read.
    pub is_head: bool,
    /// Path of the worktree that has it checked out.
    pub worktree: Option<String>,
    /// Fully merged into the request's HEAD; None when git could not tell
    /// (git < 2.41, unborn HEAD).
    pub merged: Option<bool>,
}

/// `GET /api/projects/{id}/git/branches` response; `branches` null = no
/// local_path / folder gone / not a repo.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct ProjectGitBranches {
    pub path: Option<String>,
    pub branches: Option<Vec<GitBranch>>,
}

/// One entry of `git stash list`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct GitStash {
    /// Position: 0 is the newest.
    pub index: u32,
    /// `stash@{N}`.
    pub name: String,
    /// The stash commit; works with the `/git/commits/{sha}` routes.
    pub hash: String,
    /// The text after `On <branch>:`, or the subject after the sha of a
    /// `WIP on <branch>:` stash; the whole subject when unparseable.
    pub message: String,
    /// Branch it was made on; None when detached or unparseable.
    pub branch: Option<String>,
    /// Committer date, ISO 8601 strict.
    pub date: String,
}

/// `GET /api/projects/{id}/git/stashes` response; `stashes` null = no
/// local_path / folder gone / not a repo, `[]` = none.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct ProjectGitStashes {
    pub path: Option<String>,
    pub stashes: Option<Vec<GitStash>>,
}

/// The last commit of a worktree, for the commit box's Amend switch (naru
/// task 2740). Untrusted repo text.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct GitHeadCommit {
    pub hash: String,
    pub short_hash: String,
    /// The whole raw message (`%B`), never capped: an amend starts from it.
    pub message: String,
    /// More than one parent.
    pub is_merge: bool,
}

/// What the commit box needs to know about one worktree before it commits
/// (naru task 2740, `core::git::commit_info_of`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct GitCommitInfo {
    /// The checked-out branch; None when HEAD is detached.
    pub branch: Option<String>,
    pub detached: bool,
    /// HEAD's branch has no commit yet (`head` is None).
    pub unborn: bool,
    pub head: Option<GitHeadCommit>,
    /// The branch's upstream (`origin/main`), if it has one.
    pub upstream: Option<String>,
    /// HEAD is already contained in `upstream` (not ahead of it) or, on a
    /// branch, in any other remote-tracking branch (pushed without tracking):
    /// amending rewrites published history. Also true, with `published_on`
    /// None, when that lookup failed or timed out (it fails closed).
    pub head_published: bool,
    /// The ref that already holds HEAD (`origin/main`): the upstream when it
    /// does, else the first remote-tracking branch that does; else None.
    pub published_on: Option<String>,
    /// `git config user.name` / `user.email` as that worktree sees them;
    /// None when unset or blank.
    pub author_name: Option<String>,
    pub author_email: Option<String>,
    /// Same value as `GitRepoView.operation`.
    pub operation: Option<String>,
    /// Git's prepared message (`MERGE_MSG`, comment lines dropped) while a
    /// merge, cherry-pick or revert is in progress; else None.
    pub prepared_message: Option<String>,
}

/// `GET /api/projects/{id}/git/commit-info` response; `info` null = no
/// local_path / folder gone / not a repo.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct ProjectGitCommitInfo {
    pub path: Option<String>,
    pub info: Option<GitCommitInfo>,
}

/// `POST /api/projects/{id}/git/commit` success: the commit that now is HEAD
/// and the worktree's fresh view.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct GitCommitResult {
    pub hash: String,
    pub short_hash: String,
    pub amended: bool,
    pub view: GitRepoView,
}

/// Success of a branch or stash write (naru task 2741): the worktree's fresh
/// view, and a one-line `notice` when the call did less or more than asked
/// (nothing to stash; changes stashed before a switch); None otherwise.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct GitRefResult {
    pub view: GitRepoView,
    pub notice: Option<String>,
}

/// `POST /api/projects/{id}/git/branch-delete` answer (200 both when the
/// branch went and when git refused as "not fully merged").
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct GitBranchDeleteResult {
    pub deleted: bool,
    /// Git's own text when it refused as "not fully merged"; None otherwise.
    pub refusal: Option<String>,
    /// The branch tip's full hash: what `expected_hash` must echo to force.
    pub hash: String,
    /// On a refusal: up to 50 commits reachable from the branch and from no
    /// other ref (newest first); empty when deleted.
    pub unmerged: Vec<GitCommit>,
    /// More than 50 such commits exist.
    pub unmerged_more: bool,
    pub view: GitRepoView,
}

/// One git repo discovered under a project's `local_path` (see
/// `core::git::discover_repos`), for the git tab's repo picker.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct GitRepo {
    /// Path relative to `local_path`; `"."` is `local_path` itself. This is
    /// exactly the value `?repo=` accepts on the git routes.
    pub path: String,
    /// Checked-out branch; short sha when detached; None on an unborn HEAD
    /// or when git could not be asked.
    pub branch: Option<String>,
}

/// `GET /api/projects/{id}/git/repos` response. Empty-state ladder like
/// `ProjectGitView`: path null = no local_path; `repos` empty = dead folder
/// or no repo anywhere under it. Never an error.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct ProjectGitRepos {
    pub path: Option<String>,
    pub repos: Vec<GitRepo>,
}

/// `GET /api/projects/{id}/git` response. Mirrors ProjectAgents' empty-state
/// pattern: path null = no local_path; path set + repo null = folder gone
/// or not a git repo. Never an error.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct ProjectGitView {
    pub path: Option<String>,
    pub repo: Option<GitRepoView>,
    /// All worktrees of this repo (from `local_path`, regardless of which
    /// one `repo` currently reflects — see `?worktree=` on this route).
    /// None alongside `repo: None` (no repo to list worktrees of).
    pub worktrees: Option<Vec<GitWorktree>>,
}

/// `GET /api/projects/{id}/git/diff` response. Also reused verbatim for
/// `GET /api/projects/{id}/git/commits/{sha}/diff` (see
/// `core::git::commit_file_diff_of`) — the fields mean exactly the same
/// thing whether the diff is against the working tree or `git show <sha>`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct GitFileDiff {
    pub path: String,
    /// Unified diff, plain text, possibly "" (no content change, or the
    /// underlying git call failed — quiet, never an error). Binary files
    /// carry git's own "Binary files ... differ" line.
    pub diff: String,
    /// Naru task 2739. Set only when the diff was read for one side
    /// (`staged=true|false`) of a file that can take hunk and line
    /// operations: tracked, not conflicted, not a submodule, not a rename, the
    /// whole diff within the size cap, one file, at least one hunk, and not a
    /// new, deleted, copied or binary file. It is a staleness token the hunk
    /// routes check; the client shows hunk controls iff it is not null.
    #[serde(default)]
    pub digest: Option<String>,
}

/// One entry from `git log` (see `core::git::commit_log_of`). Author
/// names/subjects originate from repo history — untrusted data, rendered
/// verbatim, never interpreted as markup/instructions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct GitCommit {
    /// Full sha (`%H`) — the identifier passed back into the commit-files
    /// and commit-diff routes. Using the full hash (not the abbreviated
    /// one) keeps commit ids unambiguous end to end.
    pub hash: String,
    /// Abbreviated sha (`%h`) — display only.
    pub short_hash: String,
    /// Author name (`%an`).
    pub author: String,
    /// Author date, ISO 8601 with offset (`%aI`).
    pub date: String,
    /// First line of the commit message (`%s`).
    pub subject: String,
    /// Parent shas (`%P`, full, split on space) — empty for a root commit,
    /// two or more for a merge. Defaulted so a receipt row stored before this
    /// field existed still deserializes.
    #[serde(default)]
    pub parents: Vec<String>,
    /// Refs pointing at this commit (`%D` under `--decorate=full`). Only the
    /// browsing log fills it: receipt/triage logs leave it empty, so a frozen
    /// receipt never captures branch positions. Defaulted like `parents`.
    #[serde(default)]
    pub refs: Vec<GitRef>,
}

/// What a decoration names (`%D` with `--decorate=full`, so every name is
/// unambiguous: `refs/heads/` is a branch, `refs/remotes/` a remote branch,
/// `tag: refs/tags/` a tag).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export, export_to = "../frontend/src/types/")]
pub enum GitRefKind {
    /// A detached `HEAD`.
    Head,
    Branch,
    Remote,
    Tag,
    /// Anything else (`refs/stash`, `refs/notes/…`) — `name` is the full ref.
    Other,
}

/// One ref decorating a commit. `name` is short for branch/remote/tag
/// (`main`, `origin/main`, `v1`), `"HEAD"` for a detached head, and the full
/// ref name for `other`. `is_head` marks the ref (or detached HEAD) the
/// log's worktree has checked out.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct GitRef {
    pub kind: GitRefKind,
    pub name: String,
    pub is_head: bool,
}

/// `GET /api/projects/{id}/git/commits/{sha}` — one commit's full header and
/// message for the History detail panel. Untrusted repo text, like `GitCommit`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct GitCommitDetail {
    pub hash: String,
    pub short_hash: String,
    pub parents: Vec<String>,
    pub author: String,
    pub author_email: String,
    /// ISO 8601 strict with offset (`%aI`).
    pub author_date: String,
    pub committer: String,
    pub committer_email: String,
    /// ISO 8601 strict with offset (`%cI`).
    pub committer_date: String,
    /// First line of the message (`%s`).
    pub subject: String,
    /// The rest of the message (`%b`): may be empty or multi-line, trailing
    /// newline trimmed, capped at 64 KiB on a char boundary.
    pub body: String,
}

/// One changed path from a single commit (`git show --name-status`, see
/// `core::git::commit_files_of`). Same {status, path, orig_path} shape as
/// `GitFile` but a DISTINCT type: `status` here is a single name-status
/// token (`A`/`M`/`D`/`T`/`U`/`X`, or `R100`/`C100` with a similarity
/// score), not GitFile's two-column XY porcelain pair — a commit has no
/// staged/unstaged distinction. Frontend reuses GitView.tsx's STATUS_WORDS
/// letter→word map against `status.chars().next()`, not GitFile's
/// two-column statusLabel.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct GitCommitFile {
    pub status: String,
    pub path: String,
    /// Rename/copy source path, else None (same convention as GitFile).
    pub orig_path: Option<String>,
    /// Lines added (`--numstat`); `None` for a binary file (no line count).
    #[ts(type = "number | null")]
    pub added: Option<u32>,
    /// Lines deleted (`--numstat`); `None` for a binary file.
    #[ts(type = "number | null")]
    pub deleted: Option<u32>,
}

/// Summed line/file counts over a set of commits (`core::git::diff_stat`,
/// task 920). A bare triple rather than folding into `TaskReceipt` inline so
/// it stays independently testable against `git.rs`'s `parse_numstat`, the
/// same split `GitCommit`/`GitCommitFile` already keep from their owning
/// records.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct DiffStat {
    /// Distinct paths touched across every summed commit, not a per-commit
    /// sum (see `core::git::diff_stat`).
    #[ts(type = "number")]
    pub files_changed: u32,
    #[ts(type = "number")]
    pub insertions: u32,
    #[ts(type = "number")]
    pub deletions: u32,
}

/// A frozen record of what actually changed while a task was claimed and
/// open (task 920, spec D1–D6). Generated once, at the moment a claimed task
/// closes into `done`, and stored in its own table rather than as fields on
/// `Task`:
///
/// - **Why frozen (D1):** `blocked` and `name` are derived-never-stored, but
///   a receipt cannot follow that pattern — the claim window it describes is
///   gone the instant it closes (`Store::update_task` nulls `owner`/
///   `claimed_at` the moment status leaves `in_progress`) and the commits
///   made during that window keep receding into git's ordinary history as
///   more work lands on the branch. Recomputing "what changed while task N
///   was open" after the fact is not possible even in principle once the
///   claim is gone, so the only honest option is to capture it once, at
///   close time, and keep that capture.
/// - **Why a sibling record, not `Task` fields (D2):** `Task`/`TaskSummary`
///   carry a long, heavily-specified `--quiet` key-parity contract
///   (`cli.rs::compact()`); widening either to hold a commit list and a diff
///   stat would force a decision across every existing projection for a
///   field most reads never want. A receipt is fetched by its own
///   subcommand/route instead. It sits beside `artifact`/`result` — which
///   stay exactly as they are, hand-written and authoritative — and never
///   overwrites either.
/// - **Why the transcript link is best-effort (D5):** `owner` is whatever
///   opaque string the claimant supplied; this repo's own execute-todo skill
///   uses a `session_XXX` convention that is not a `cc_sessions` UUID and
///   will never resolve. `owner`/`claimed_at` are therefore always stored
///   verbatim, while `session_id`/`transcript_path` are filled in only when
///   `owner` actually resolves against `Store::cc_session` — a null
///   transcript is a legitimate, expected answer, never an error.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct TaskReceipt {
    #[ts(type = "number")]
    pub task_id: i64,
    /// When this receipt was (re)generated (SQLite `datetime` text, UTC).
    /// Moves on `--regenerate`; unrelated to `edited`, which tracks a human
    /// hand touching the record afterward.
    pub generated_at: String,
    /// The claimant's `owner` string at close time, stored verbatim even
    /// when it does not resolve to a `cc_sessions` row (see D5 above).
    pub owner: Option<String>,
    /// The claim's `claimed_at`, captured before `Store::update_task` clears
    /// it on the same transition that produced this receipt — the start of
    /// the window `commits`/`stat` were read from.
    pub claimed_at: Option<String>,
    /// When the task closed into `done` (SQLite `datetime` text, UTC) — the
    /// end of the attribution window.
    pub closed_at: String,
    /// The repo branch at close time, so a reader can see which line of
    /// history `commits` was read from. `None` when there was no readable
    /// repo to check.
    pub branch: Option<String>,
    /// The project's `local_path` at generation time — where `commits`/
    /// `stat` were read from. Recorded because `local_path` itself is not
    /// frozen (task project may move or lose it later); the receipt keeps
    /// its own copy of what it actually read.
    pub repo_path: Option<String>,
    /// Commits in `[claimed_at, closed_at]` on `branch`, newest first,
    /// capped at `core::git::LOG_CAP` (`core::git::log_between`). Reuses
    /// `GitCommit` rather than a second commit struct — same shape, same
    /// meaning, no reason to duplicate it. Documented limitation (D4): two
    /// claims on the same repo/branch/window would see the same commits;
    /// this is the honest first cut, not a per-claim attribution guarantee.
    pub commits: Vec<GitCommit>,
    /// Summed diff stat over `commits` (`core::git::diff_stat`).
    pub stat: DiffStat,
    /// `cc_sessions.session_id` that `owner` resolved to, or `None` when it
    /// didn't (see D5 above).
    pub session_id: Option<String>,
    /// The transcript file path for `session_id`'s main thread
    /// (`Store::cc_node_file(session_id, "")`), or `None` when there is no
    /// `session_id` or the file was never recorded/has since vanished.
    pub transcript_path: Option<String>,
    /// Set the moment a human writes to this receipt (a note, a manual
    /// field edit) — never by regeneration itself, so a hand-corrected
    /// receipt can never silently pose as purely machine-generated (D6).
    pub edited: bool,
    /// Free-text human addendum. The one field on a receipt that is meant to
    /// be written by hand rather than regenerated.
    pub note: Option<String>,
    /// The task's acceptance bullet lines with their latest tick (naru task
    /// 3121), derived on every read from the task's `acceptance` and its
    /// `line <n> PASS|FAIL <proof>` notes (`receipt::acceptance_ticks`),
    /// never stored. Absent when the task has no acceptance bullet lines, so
    /// such a receipt reads exactly as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub acceptance: Option<Vec<AcceptanceTick>>,
}

/// One acceptance bullet line of a task and its latest tick (naru task 3121).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct AcceptanceTick {
    /// 1-based position among the task's acceptance bullet lines.
    #[ts(type = "number")]
    pub line: i64,
    /// The bullet line's text, without its `- ` marker.
    pub text: String,
    /// `pass` or `fail` from the newest tick note naming this line, else
    /// `unticked`.
    pub status: TickStatus,
    /// The newest tick's proof pointer (the note's text after PASS/FAIL);
    /// `None` when unticked or the tick gave none.
    pub proof: Option<String>,
}

/// The state of one acceptance line (naru task 3121).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export, export_to = "../frontend/src/types/")]
pub enum TickStatus {
    Pass,
    Fail,
    Unticked,
}

/// `GET /api/projects/{id}/git/log` response. Mirrors ProjectGitView's
/// empty-state ladder, one level deeper: path null = no local_path; path
/// set + commits null = folder gone / not a git repo; path set + commits
/// = Some([]) = a real repo with zero commits (unborn HEAD). Never an error.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct ProjectGitLog {
    pub path: Option<String>,
    pub commits: Option<Vec<GitCommit>>,
    /// True when git has more commits past this page (`skip + commits.len()`
    /// is the next `?skip=`). Always false when `commits` is null.
    pub has_more: bool,
    /// True when the search ran past `git::LOG_TIMEOUT` and was stopped:
    /// `commits` is what was found by then and `has_more` is false (naru task
    /// 2736). Always false for `file-log`.
    #[serde(default)]
    pub timed_out: bool,
}

/// The captured outcome of one hook command run (see `core::hooks`). A
/// nonzero `exit_code` is the hook's own result, not a transport failure —
/// the CLI and API report it inside this object with a success status.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct HookRun {
    /// Hook point name, e.g. "task-execute".
    pub hook: String,
    /// The configured shell command that ran.
    pub command: String,
    /// Process exit code; -1 when the hook was killed by a signal.
    pub exit_code: i32,
    /// Captured stdout, truncated to 64 KiB.
    pub stdout: String,
    /// Captured stderr, truncated to 64 KiB.
    pub stderr: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct Task {
    #[ts(type = "number")]
    pub id: i64,
    #[ts(type = "number")]
    pub project_id: i64,
    #[ts(type = "number | null")]
    pub parent_id: Option<i64>,
    /// Derived display label, never stored — the same posture as `blocked`:
    /// computed on every read from `description` by [`task_name`]. This is
    /// what the board card, the task list and every agent session name show,
    /// so a task has exactly one identity string and it always agrees with
    /// the body it was cut from (task 660, which removed the stored `title`).
    pub name: String,
    /// The task itself, in free text. Required and non-empty: since task 660
    /// removed `title`, this *is* the task's identity — its first line is
    /// what [`task_name`] shows.
    pub description: String,
    pub status: Status,
    pub priority: Priority,
    pub tags: Vec<String>,
    /// Definition-of-done for this task; free text, unstructured.
    pub acceptance: Option<String>,
    /// Free-text receipt of completed work (commit SHA / PR URL / path).
    pub artifact: Option<String>,
    /// Free-text final summary the agent writes when the task is done;
    /// unlike `artifact` (a pointer), this holds the narrative itself.
    pub result: Option<String>,
    /// When the task row was inserted (SQLite `datetime` text, UTC).
    pub created_at: String,
    /// When the task row was last updated (SQLite `datetime` text, UTC).
    pub updated_at: String,
    /// Manual board order (spec 328): compared across the whole table (not
    /// per-status), so a task keeps its relative position when its status
    /// changes. Not a dense rank — a sortable value; ties break on `id`.
    pub sort_order: f64,
    /// Who currently holds the task (task 563): an opaque caller-supplied
    /// identifier — for an agent, its Claude Code session id, so a reader can
    /// check liveness out-of-band (`ps aux | grep "claude attach <owner>"`)
    /// instead of guessing from `updated_at`. Null when unclaimed; cleared
    /// automatically when the task leaves `in_progress`.
    pub owner: Option<String>,
    /// When the current claim was taken or last renewed (SQLite `datetime`
    /// text, UTC). Unlike `updated_at` it moves ONLY on claim/renew, never on
    /// an ordinary field write — that is the whole point of the pair.
    pub claimed_at: Option<String>,
    /// Derived: true if any dependency is not done/cancelled. Always present.
    pub blocked: bool,
}

/// One task that finished, was cancelled or went back to queued/backlog since
/// some time (naru task 1725). Built by `Store::task_digest`; `status` is the
/// task's current status. Not ts-exported.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TaskDigestEntry {
    pub task_id: i64,
    pub name: String,
    pub project_id: i64,
    pub project_name: String,
    pub status: String,
    /// When the qualifying event happened (SQLite `datetime` text, UTC).
    pub at: String,
}

/// One project's task counts for the web UI's Projects panel (naru task
/// 2808). Built by `Store::project_counts`, one row per project (archived
/// included); a project with no tasks has all zeros. `questions` is the open
/// `naru ask` questions on its tasks (notices never count); `bounced` is its
/// tasks sitting in `backlog` whose newest status change was
/// `in_progress` -> `backlog` (a session gave up on them).
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct ProjectCounts {
    #[ts(type = "number")]
    pub project_id: i64,
    #[ts(type = "number")]
    pub backlog: i64,
    #[ts(type = "number")]
    pub todo: i64,
    #[ts(type = "number")]
    pub in_progress: i64,
    #[ts(type = "number")]
    pub done: i64,
    #[ts(type = "number")]
    pub questions: i64,
    #[ts(type = "number")]
    pub bounced: i64,
}

/// An append-only record of a task's status change. `from_status` is null for
/// the row written when the task is created.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct TaskEvent {
    #[ts(type = "number")]
    pub id: i64,
    #[ts(type = "number")]
    pub task_id: i64,
    /// Raw status text, not `Status`: old rows hold retired statuses (`refine`)
    /// that no longer parse, and an event must still list them as written.
    pub from_status: Option<String>,
    pub to_status: String,
    /// When the change happened (SQLite `datetime` text, UTC).
    pub at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct Dependency {
    #[ts(type = "number")]
    pub task_id: i64,
    #[ts(type = "number")]
    pub blocked_by: i64,
}

/// Compact task object for `list` responses (Requirement 6), and the `--quiet`
/// task shape: the full object minus the unbounded free-text bodies
/// (`description`, `result`) and `created_at`.
///
/// It stays identifiable without `description` because `name` is a *bounded
/// derivation* of it ([`task_name`], 50 chars) — that is what replaced the
/// stored `title` this projection used to carry (task 660).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct TaskSummary {
    #[ts(type = "number")]
    pub id: i64,
    #[ts(type = "number")]
    pub project_id: i64,
    #[ts(type = "number | null")]
    pub parent_id: Option<i64>,
    /// Derived display label; see `Task::name`. Bounded (50 chars), which is
    /// why it survives into the compact shape while `description` does not.
    pub name: String,
    pub status: Status,
    pub priority: Priority,
    pub tags: Vec<String>,
    /// Definition-of-done, surfaced in `list` so agents see it without `show`.
    pub acceptance: Option<String>,
    /// Completion pointer (SHA / PR URL / path); see `Task::artifact`. Bounded,
    /// so it stays in the compact shape — an agent closing a task with
    /// `--artifact <sha> --quiet` gets the value it just wrote echoed back
    /// instead of a misleading `null` (spec 651).
    pub artifact: Option<String>,
    /// Manual board order (spec 328); see `Task::sort_order`.
    pub sort_order: f64,
    /// When the task row was last updated (SQLite `datetime` text, UTC); the
    /// Done board column sorts on this as a completion-time proxy (spec 366)
    /// since a done task is not normally edited again.
    pub updated_at: String,
    /// Current claim holder; see `Task::owner`. Carried in `list` so an agent
    /// can scan a project for live-vs-abandoned `in_progress` rows in one call.
    pub owner: Option<String>,
    /// When the current claim was taken/renewed; see `Task::claimed_at`.
    pub claimed_at: Option<String>,
    pub blocked: bool,
}

impl From<&Task> for TaskSummary {
    fn from(t: &Task) -> TaskSummary {
        TaskSummary {
            id: t.id,
            project_id: t.project_id,
            parent_id: t.parent_id,
            name: t.name.clone(),
            status: t.status,
            priority: t.priority,
            tags: t.tags.clone(),
            acceptance: t.acceptance.clone(),
            artifact: t.artifact.clone(),
            sort_order: t.sort_order,
            updated_at: t.updated_at.clone(),
            owner: t.owner.clone(),
            claimed_at: t.claimed_at.clone(),
            blocked: t.blocked,
        }
    }
}

/// How much of a description becomes a task's `name`, in `char`s (not bytes —
/// descriptions are free text and may be non-ASCII).
pub const TASK_NAME_CHARS: usize = 50;

/// Derives a task's display label from its description: the first non-empty
/// line, trimmed, cut to [`TASK_NAME_CHARS`] with an `…` marking the cut.
///
/// This is the *only* implementation of that rule — the board card, the
/// compact `list` projection, the not-found hint and the agent session name
/// all read the `name` it produces, so there is no second copy in TypeScript
/// to drift (and no `.slice()` that could split a multi-byte char).
///
/// The `task <id>` fallback exists for a description with no non-empty line:
/// `Store` rejects those on write, but a hand-edited db must still render,
/// and a session name is a process argument that must never be empty.
///
/// The description is **untrusted data**: it reaches `claude` as a single
/// `--name` process argument, never interpolated into a shell string.
pub fn task_name(description: &str, id: i64) -> String {
    let first = description
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    if first.is_empty() {
        return format!("task {id}");
    }
    let mut head: String = first.chars().take(TASK_NAME_CHARS).collect();
    if first.chars().count() > TASK_NAME_CHARS {
        head.push('…');
    }
    head
}

#[cfg(test)]
mod task_name_tests {
    use super::{TASK_NAME_CHARS, task_name};

    #[test]
    fn takes_the_first_non_empty_line_trimmed() {
        assert_eq!(task_name("ship it\nmore body", 1), "ship it");
        assert_eq!(task_name("\n\n   ship it   \nmore", 1), "ship it");
        assert_eq!(task_name("ship it\r\nmore body", 1), "ship it");
    }

    #[test]
    fn cuts_at_fifty_chars_and_marks_the_cut() {
        let fifty = "x".repeat(TASK_NAME_CHARS);
        assert_eq!(task_name(&fifty, 1), fifty);
        let fifty_one = "x".repeat(TASK_NAME_CHARS + 1);
        let cut = task_name(&fifty_one, 1);
        assert_eq!(cut, format!("{fifty}…"));
        // The ellipsis rides outside the 50 — the budget is chars of body.
        assert_eq!(cut.chars().count(), TASK_NAME_CHARS + 1);
    }

    #[test]
    fn counts_chars_not_bytes() {
        let long = "é".repeat(TASK_NAME_CHARS + 5);
        let cut = task_name(&long, 1);
        assert_eq!(cut.chars().count(), TASK_NAME_CHARS + 1);
        assert!(cut.starts_with(&"é".repeat(TASK_NAME_CHARS)));
    }

    #[test]
    fn markdown_is_carried_through_verbatim() {
        // Descriptions are markdown; the name is plain text taken as-is, so a
        // heading marker shows rather than being stripped (nothing here
        // interprets the body).
        assert_eq!(task_name("# Refactor\n\nbody", 1), "# Refactor");
    }

    #[test]
    fn falls_back_to_the_id_when_there_is_no_line() {
        assert_eq!(task_name("", 7), "task 7");
        assert_eq!(task_name("   \n\t\n", 7), "task 7");
    }
}

/// What one inbox item *is for* (mesa task 846, redesigned in naru task 3118).
/// The inbox is the **live agent's** inbox: work asked for from outside a
/// task, and anything an agent or workflow needs the live agent to see.
/// - **change-request**: fix or build something; `serve --watch-inbox`
///   triages it into a task. The default when a caller names no kind.
/// - **alert**: something broke or stalled (the reapers, the cost guard); the
///   live agent acts on it.
/// - **question**: a thin route into the `naru ask` queue — creating one queues
///   an ask and the item points at it (`question_id`); the answer lives there.
/// - **external**: a message from an outside system (a webhook, an app).
///
/// The retired `task-summary` kind is gone: a task's record is its notes and
/// result. Every stored `task-summary` row was migrated (`docs/inbox.md`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "kebab-case")]
#[ts(export, export_to = "../frontend/src/types/")]
pub enum InboxKind {
    ChangeRequest,
    Alert,
    Question,
    External,
}

impl InboxKind {
    pub const ALL: [InboxKind; 4] = [
        InboxKind::ChangeRequest,
        InboxKind::Alert,
        InboxKind::Question,
        InboxKind::External,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            InboxKind::ChangeRequest => "change-request",
            InboxKind::Alert => "alert",
            InboxKind::Question => "question",
            InboxKind::External => "external",
        }
    }

    pub fn parse(s: &str) -> Option<InboxKind> {
        InboxKind::ALL.into_iter().find(|k| k.as_str() == s)
    }
}

/// The kind an item that names none is: a **change request** (naru task 3118).
/// The old default, `task-summary`, was a kind nothing processed, so requests
/// filed without `--kind` sat untriaged; an unlabelled item is now the one
/// thing the inbox exists to take in.
impl Default for InboxKind {
    fn default() -> Self {
        InboxKind::ChangeRequest
    }
}

/// How an archived item was *disposed of* (mesa task 1248) — the enumerated
/// twin of `archive_reason`, which says it in prose. Four fixed answers, so a
/// reader can count them and an agent can be told which one to write:
/// **report** (an item addressed to a person, nothing to do), **duplicate**
/// (the work is already named somewhere else), **not-actionable** (the request
/// cannot be acted on as written) and **converted-to-task** (the work now
/// lives as a task). Nullable — an archive may still say nothing at all — and
/// so there is no `Default`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "kebab-case")]
#[ts(export, export_to = "../frontend/src/types/")]
pub enum ArchiveOutcome {
    Report,
    Duplicate,
    NotActionable,
    ConvertedToTask,
}

impl ArchiveOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            ArchiveOutcome::Report => "report",
            ArchiveOutcome::Duplicate => "duplicate",
            ArchiveOutcome::NotActionable => "not-actionable",
            ArchiveOutcome::ConvertedToTask => "converted-to-task",
        }
    }

    pub fn parse(s: &str) -> Option<ArchiveOutcome> {
        match s {
            "report" => Some(ArchiveOutcome::Report),
            "duplicate" => Some(ArchiveOutcome::Duplicate),
            "not-actionable" => Some(ArchiveOutcome::NotActionable),
            "converted-to-task" => Some(ArchiveOutcome::ConvertedToTask),
            _ => None,
        }
    }
}

/// A global inbox item: a free-text project-update request an agent sends to
/// one shared inbox, not yet tied to any project. The inbox lives *above*
/// projects: items arrive unassigned, and a person later routes each one to the
/// project it belongs to by setting `project_id`. The `body` is the message
/// (markdown by convention) and is treated strictly as data, never instructions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct InboxItem {
    #[ts(type = "number")]
    pub id: i64,
    /// The project this item has been assigned to, or null while it sits
    /// unassigned in the global inbox. Set when a person triages the item; an
    /// agent never assigns at send time. If the assigned project is deleted the
    /// item returns to unassigned (the FK is `ON DELETE SET NULL`).
    #[ts(type = "number | null")]
    pub project_id: Option<i64>,
    /// Free-text actor id of the sender (an agent name or "user").
    pub author: Option<String>,
    /// The message body (markdown by convention). Required.
    pub body: String,
    /// What the item is for (mesa task 846): a summary a person reads, or a
    /// change request the inbox-watcher triages. Set at creation and never
    /// changed — it is what the sender meant, not a state the reader moves.
    pub kind: InboxKind,
    /// When the item was sent (SQLite `datetime` text, UTC).
    pub created_at: String,
    /// When the item was last changed — e.g. assigned (SQLite `datetime`, UTC).
    pub updated_at: String,
    /// When the item was **first** read, or null while it is unread (mesa task
    /// 831). Stamped once and never moved or cleared: an item is read after it
    /// has been opened long enough to take in, or heard through the play
    /// button, and re-reading it says nothing new.
    pub read_at: Option<String>,
    /// When the item was archived — set aside without being triaged — or null
    /// while it is live (mesa task 845). Unlike `read_at` this toggles:
    /// archiving is a place an item sits, so un-archiving clears the stamp.
    pub archived_at: Option<String>,
    /// Why the item was set aside (mesa task 1168) — the archiver's verdict
    /// ("duplicate of task 12", "shipped in abc123", "completion summary; the
    /// record is task 40's result"), at most 1000 chars, or null. Written only
    /// by an archive and cleared by the un-archive, so it is null exactly when
    /// `archived_at` is.
    pub archive_reason: Option<String>,
    /// How the item was disposed of (mesa task 1248) — the enumerated twin of
    /// `archive_reason` above, one of four fixed words rather than prose, so
    /// the answers can be counted. It rides with the stamp the same way:
    /// written only by an archive and cleared by the un-archive, so it is null
    /// exactly when `archived_at` is.
    pub archive_outcome: Option<ArchiveOutcome>,
    /// The task this item **became** (mesa task 1269), or null for an item that
    /// was never assigned. Assigning an item converts it into a backlog task
    /// and archives the item with `archive_outcome: converted-to-task`; this is
    /// the pointer to that task, so the archived request and the work it turned
    /// into are reachable from each other. Deliberately **not** `task_id`
    /// below, which is the *origin* task the item reports on: an item is about
    /// one piece of work and may become another. Null again if the created task
    /// is later deleted (the FK is `ON DELETE SET NULL`, so a deleted task
    /// loses the pointer rather than the archived record of the request).
    #[ts(type = "number | null")]
    pub converted_task_id: Option<i64>,
    /// The task this item is **about** (mesa task 847), or null: since naru
    /// task 3118 it is optional at creation, so an external system with no
    /// task can post. Also null on a row whose task was later deleted (the FK
    /// is `ON DELETE SET NULL`, like the item's own `project_id`).
    #[ts(type = "number | null")]
    pub task_id: Option<i64>,
    /// The origin task's `name`, **derived on every read** from that task's
    /// description by the one `task_name` implementation — never stored, so it
    /// cannot go stale against a task that was re-described. Null exactly when
    /// `task_id` is.
    pub task_name: Option<String>,
    /// The project the item is about, derived on every read: the project it
    /// was pre-routed to (`project_id`, naru task 3118), else its origin
    /// task's project. Null when it has neither.
    pub project_name: Option<String>,
    /// The `naru ask` entry a `question` item queued (naru task 3118), or null
    /// for every other kind. The question, its status and its answer live
    /// there; the item only points at it.
    #[ts(type = "number | null")]
    pub question_id: Option<i64>,
    /// That ask entry's status (`open`, `answered`, `expired`), derived on
    /// every read; null exactly when `question_id` is.
    pub question_status: Option<String>,
}

// ---- scripts (user-authored shell) ----
//
// A script is user *data* with CRUD and a project binding, stored in the
// `scripts` table — deliberately not a `~/.mesa/config.json` section, which is
// reserved for hand-edited settings. Its arguments are **declared**, never
// parsed out of the body: the form the web UI renders and the validation the
// run path applies both read this list, so a body full of `$1`/`${FOO}` can
// never make the form silently wrong. Execution passes the body to `bash -c`
// verbatim and supplies values positionally and through the environment, so no
// value is ever interpolated into a string a shell parses (`core::scripts`).

/// What kind of value a [`ScriptArg`] accepts. Exactly four kinds — the form
/// renders one control per kind and the run path validates against it, so a
/// fifth kind is a change to both surfaces, never a free addition here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export, export_to = "../frontend/src/types/")]
pub enum ScriptArgKind {
    Text,
    Number,
    Bool,
    Choice,
}

impl ScriptArgKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ScriptArgKind::Text => "text",
            ScriptArgKind::Number => "number",
            ScriptArgKind::Bool => "bool",
            ScriptArgKind::Choice => "choice",
        }
    }

    pub fn parse(s: &str) -> Option<ScriptArgKind> {
        match s {
            "text" => Some(ScriptArgKind::Text),
            "number" => Some(ScriptArgKind::Number),
            "bool" => Some(ScriptArgKind::Bool),
            "choice" => Some(ScriptArgKind::Choice),
            _ => None,
        }
    }
}

/// One declared argument of a [`Script`]. Every value crossing into the shell
/// is a string: `Number` and `Bool` describe the *control* and the validation,
/// not a parsed Rust type, so a half-typed value survives a keystroke in the
/// form and the run path has exactly one representation to pass along.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct ScriptArg {
    /// Identifier: `^[A-Za-z_][A-Za-z0-9_-]*$`, ≤64 chars, unique within the
    /// script. Constrained because it becomes a `NARU_ARG_*`/`MESA_ARG_*`
    /// env-var suffix.
    pub name: String,
    /// Human label for the form; the `name` is used when absent.
    pub label: Option<String>,
    pub kind: ScriptArgKind,
    pub required: bool,
    /// Fills in for an absent optional argument at run time.
    pub default: Option<String>,
    /// Required and non-empty for `Choice`, and `None` for every other kind.
    pub choices: Option<Vec<String>>,
}

/// A user-authored shell script stored in mesa, run from the web UI's
/// generated form or from `mesa script run`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct Script {
    #[ts(type = "number")]
    pub id: i64,
    /// The project this script belongs to, or null for a global script. Also
    /// the run's working directory (the project's `local_path`;
    /// `~/.mesa/workspace` when null). Deleting the project un-binds rather
    /// than destroys the script — the FK is `ON DELETE SET NULL`, as the
    /// inbox's is.
    #[ts(type = "number | null")]
    pub project_id: Option<i64>,
    /// Unique (case-insensitively), non-empty: the CLI resolves a script by id
    /// **or** name.
    pub name: String,
    pub description: Option<String>,
    /// The shell source, handed to `bash -c` verbatim. Required, non-empty.
    pub body: String,
    /// Declared arguments, in the order they reach the body as `$1`, `$2`, …
    pub args: Vec<ScriptArg>,
    pub created_at: String,
    pub updated_at: String,
}

/// The captured outcome of one script run — the [`HookRun`] twin. A nonzero
/// `exit_code` is the script's own result, not a transport failure: the CLI
/// exits 0 and the API returns 200 with this object either way. Runs are not
/// persisted; this is a request/response record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct ScriptRun {
    #[ts(type = "number")]
    pub script_id: i64,
    /// Process exit code; -1 when the script was killed by a signal.
    pub exit_code: i32,
    /// Captured stdout, truncated to 64 KiB.
    pub stdout: String,
    /// Captured stderr, truncated to 64 KiB.
    pub stderr: String,
    /// True when either stream hit the 64 KiB cap and was cut.
    pub truncated: bool,
}

/// Which of a script's two output pipes a streamed line came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export, export_to = "../frontend/src/types/")]
pub enum ScriptStream {
    Stdout,
    Stderr,
}

/// One line of `POST /api/scripts/{id}/run/stream`'s NDJSON body (mesa task
/// 1196): every output line as it arrives, stdout and stderr interleaved in
/// arrival order, then exactly one `exit` — or one `error` if the run could
/// not be collected after the response had started. Like [`ScriptRun`], never
/// persisted.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
#[ts(export, export_to = "../frontend/src/types/")]
pub enum ScriptRunEvent {
    Line {
        stream: ScriptStream,
        /// Milliseconds since the run started, taken when the line was read.
        #[ts(type = "number")]
        t: u64,
        /// The line without its trailing newline (lossy UTF-8).
        text: String,
    },
    Exit {
        /// Process exit code; -1 when the script was killed by a signal.
        code: i32,
        #[ts(type = "number")]
        duration_ms: u64,
        /// True when either stream passed the 64 KiB cap; that stream's later
        /// lines were dropped.
        truncated: bool,
    },
    Error {
        message: String,
    },
}

/// What became of one **detached** script run (mesa task 1224) — the run the
/// Scripts page starts and can walk away from. Four values, deliberately the
/// vocabulary the run pane already renders: a nonzero exit is `Finished` (a
/// nonzero exit is *data* on this surface), `Stopped` is the explicit stop,
/// and `Failed` is "no exit status could be collected" — the stream ended
/// without one, or a server restart abandoned the run — with
/// [`ScriptRunRecord::note`] saying which.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export, export_to = "../frontend/src/types/")]
pub enum ScriptRunStatus {
    Running,
    Finished,
    Stopped,
    Failed,
}

impl ScriptRunStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            ScriptRunStatus::Running => "running",
            ScriptRunStatus::Finished => "finished",
            ScriptRunStatus::Stopped => "stopped",
            ScriptRunStatus::Failed => "failed",
        }
    }

    pub fn parse(s: &str) -> Option<ScriptRunStatus> {
        match s {
            "running" => Some(ScriptRunStatus::Running),
            "finished" => Some(ScriptRunStatus::Finished),
            "stopped" => Some(ScriptRunStatus::Stopped),
            "failed" => Some(ScriptRunStatus::Failed),
            _ => None,
        }
    }
}

/// One **persisted** script run — the record of a detached run, started by
/// `POST /api/scripts/{id}/run/detach` and outliving the tab that started it
/// (mesa task 1224). The two older run routes are unchanged and still persist
/// nothing; this is the third shape, and the only one with a row.
///
/// It deliberately carries **no `events` field**. The log stays a wire-only
/// concept — the same [`ScriptRunEvent`] NDJSON a live run emits, reached only
/// through `GET /api/script-runs/{id}/stream`, which replays the stored bytes
/// and then follows. That is what lets `list` and `show` return this one type:
/// twenty runs × 64 KiB of log would be unusable in a list, and a second
/// "summary" projection is exactly what this repo does not do.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct ScriptRunRecord {
    #[ts(type = "number")]
    pub id: i64,
    #[ts(type = "number")]
    pub script_id: i64,
    /// The values this run was given, keyed by declared arg name — what the
    /// form is restored from when the run is reopened. Stored, not derived:
    /// the script's declared args may have changed since.
    #[ts(type = "Record<string, string>")]
    pub values: std::collections::BTreeMap<String, String>,
    pub status: ScriptRunStatus,
    /// The process exit code, once there is one. Null while `running` and for
    /// every run that ended without one (`stopped`, `failed`).
    pub exit_code: Option<i32>,
    /// Why there is no exit code — the stop, the collection failure, the
    /// server restart. Null on a run that exited normally.
    pub note: Option<String>,
    /// True when either stream hit the 64 KiB cap, exactly as on a live run's
    /// exit event.
    pub truncated: bool,
    /// The directory the run was started in, resolved server-side at start
    /// time. Stored rather than re-derived: the project could be rebound, or
    /// its `local_path` changed, between the run and the reopen.
    pub cwd: Option<String>,
    pub started_at: String,
    pub ended_at: Option<String>,
}

// ---- artifacts (agent-written pages, mesa task 974) --------------------
//
// NOTE: unrelated to `Task::artifact` (a bounded pointer string — a commit
// SHA, PR URL, or path — a task carries as its work receipt). This
// `Artifact` is a first-class record: a whole small document (an HTML
// mockup, an SVG diagram, a markdown page) an agent writes and a person
// reads back on the project's Artifacts tab. The two share a name and
// nothing else.

/// The allowlisted `content_type` values a stored [`Artifact`] body may
/// declare — exactly three, mirroring `files::image_mime`'s posture: a fixed
/// list, not a free string, because `content_type` decides how the render
/// route answers and how the web UI frames the result (an `<iframe
/// sandbox>` for the first two, `components/Markdown.tsx` for the third). A
/// fourth value is a change to both of those, never a free addition here.
pub const ARTIFACT_CONTENT_TYPES: &[&str] = &["text/html", "image/svg+xml", "text/markdown"];

/// The `content_type` an artifact gets when a caller names none. Lives in
/// `core`, not the CLI or the API, so the two surfaces can never disagree
/// about it (CLAUDE.md: "CLI and API share `core` and never diverge") —
/// `Store::create_artifact` is what applies it, and both `mesa artifact
/// create --content-type` and a `POST` body that omits `content_type` reach
/// that one chokepoint.
pub const DEFAULT_ARTIFACT_CONTENT_TYPE: &str = "text/html";

/// Whether `content_type` is one of [`ARTIFACT_CONTENT_TYPES`]. The one
/// chokepoint `Store::create_artifact`/`update_artifact` call — never
/// re-checked ad hoc elsewhere.
pub fn is_valid_artifact_content_type(content_type: &str) -> bool {
    ARTIFACT_CONTENT_TYPES.contains(&content_type)
}

/// An agent-written page bound to a project: a small text document — HTML
/// mockup, SVG diagram, or markdown page — rendered on the project's
/// Artifacts tab. The body lives in the db (unlike an [`Attachment`], which
/// is an arbitrary binary on disk): an artifact is closer in kind to a task
/// `description` or a diagram frame `body`, both already stored this way,
/// and keeping it there means one `mesa backup` story rather than a second
/// on-disk tree for `Store` to reconcile. `ARTIFACT_BODY_MAX` (`Store`) is
/// the hard cap that keeps this from becoming the attachment case by the
/// back door.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct Artifact {
    #[ts(type = "number")]
    pub id: i64,
    /// The project this artifact belongs to; immutable after creation (the
    /// id is in the artifact's own URL). `ON DELETE CASCADE` — an artifact is
    /// a page *about* a project and has nowhere to live without one.
    #[ts(type = "number")]
    pub project_id: i64,
    /// The task that prompted this page, if any. `ON DELETE SET NULL` —
    /// deleting the task that prompted a page must not destroy the page.
    #[ts(type = "number | null")]
    pub task_id: Option<i64>,
    /// Unique (case-insensitively) within the project; the CLI resolves an
    /// artifact by id only (unlike a script or project), but the name is
    /// still the selector a person reads.
    pub name: String,
    /// One of [`ARTIFACT_CONTENT_TYPES`].
    pub content_type: String,
    /// The document itself, stored verbatim. Required, non-empty, capped at
    /// `ARTIFACT_BODY_MAX` (`Store`) — unlike the live surface's
    /// `LIVE_TEXT_MAX`, which does not apply here: an artifact is read, never
    /// spoken.
    pub body: String,
    pub created_at: String,
    pub updated_at: String,
}

/// The API's `GET /api/projects/{id}/artifacts` list projection — every
/// [`Artifact`] field except `body` — the twin of the CLI's `QUIET_DROP_ARTIFACT`
/// compact shape (`src/cli.rs`); the two must stay in step, so a new bounded
/// field on `Artifact` belongs in both. Dropped for the same reason
/// [`TaskSummary`] drops `description`: `body` is a document capped at 2 MiB
/// (`Store::ARTIFACT_BODY_MAX`), and the primary caller of `list` is an agent
/// asking what pages exist in a project, not fetching every page's markup —
/// a project with many artifacts would otherwise return tens of megabytes
/// into a browser's memory for a question that only needed names and ids.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct ArtifactSummary {
    #[ts(type = "number")]
    pub id: i64,
    #[ts(type = "number")]
    pub project_id: i64,
    #[ts(type = "number | null")]
    pub task_id: Option<i64>,
    pub name: String,
    pub content_type: String,
    pub created_at: String,
    pub updated_at: String,
}

impl From<&Artifact> for ArtifactSummary {
    fn from(a: &Artifact) -> ArtifactSummary {
        ArtifactSummary {
            id: a.id,
            project_id: a.project_id,
            task_id: a.task_id,
            name: a.name.clone(),
            content_type: a.content_type.clone(),
            created_at: a.created_at.clone(),
            updated_at: a.updated_at.clone(),
        }
    }
}

// ---- library (agents, skills, hooks, prompts, CLAUDE.md) ----
//
// mesa task 919: agents, skills, hooks, prompts and CLAUDE.md files are
// first-class records — `library_items`, with a `library_versions` history —
// synced file-by-file against the `.claude` directory a user or a project
// checkout actually reads. A row's `kind` decides where on disk it lives
// (`core::library::relative_path`); a `prompt` has a path only when its
// `export_command` flag is on (mesa task 1139), because a prompt is
// mesa-internal text — a `{prompt:<name>}` a hook template reads — that may
// *also* be offered to Claude Code as a slash command under
// `.claude/commands/`. The separate `command` kind that used to own that
// directory is gone: every such row is now a prompt with the flag on.

/// What a [`LibraryItem`] is. Seven kinds, and the wire value is the exact word
/// Claude Code (or mesa, for `prompt`) uses for the thing — `kebab-case`
/// keeps `claude-md` readable rather than `claude_md`. The `command` kind
/// mesa task 919 shipped was folded into `prompt` by mesa task 1139; the one
/// place the old word is still read is a library bundle
/// (`core::library::import`), so an export taken before that change still
/// imports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "kebab-case")]
#[ts(export, export_to = "../frontend/src/types/")]
pub enum LibraryKind {
    Agent,
    Skill,
    Hook,
    Prompt,
    ClaudeMd,
    /// An executable helper script kept at `.claude/bin/<name>` and linked
    /// onto `PATH` (mesa task 2424, `core::library::link_tool`).
    Tool,
    /// A sandboxed HTML panel, no file on disk (naru task 2613).
    Panel,
}

impl LibraryKind {
    pub fn as_str(self) -> &'static str {
        match self {
            LibraryKind::Agent => "agent",
            LibraryKind::Skill => "skill",
            LibraryKind::Hook => "hook",
            LibraryKind::Prompt => "prompt",
            LibraryKind::ClaudeMd => "claude-md",
            LibraryKind::Tool => "tool",
            LibraryKind::Panel => "panel",
        }
    }

    pub fn parse(s: &str) -> Option<LibraryKind> {
        match s {
            "agent" => Some(LibraryKind::Agent),
            "skill" => Some(LibraryKind::Skill),
            "hook" => Some(LibraryKind::Hook),
            "prompt" => Some(LibraryKind::Prompt),
            "claude-md" => Some(LibraryKind::ClaudeMd),
            "tool" => Some(LibraryKind::Tool),
            "panel" => Some(LibraryKind::Panel),
            _ => None,
        }
    }
}

/// Where a [`LibraryItem`] lives: a personal, machine-wide row (the home
/// dir), or one bound to a project (that project's `local_path`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export, export_to = "../frontend/src/types/")]
pub enum LibraryScope {
    User,
    Project,
}

impl LibraryScope {
    pub fn as_str(self) -> &'static str {
        match self {
            LibraryScope::User => "user",
            LibraryScope::Project => "project",
        }
    }

    pub fn parse(s: &str) -> Option<LibraryScope> {
        match s {
            "user" => Some(LibraryScope::User),
            "project" => Some(LibraryScope::Project),
            _ => None,
        }
    }
}

/// One library record — an agent definition, a skill, a hook script, a
/// prompt, or a CLAUDE.md, stored in mesa and synced against a file on disk
/// (a prompt only when it `export_command`s).
///
/// `id` is `null` for an unshadowed built-in (`core::library::BUILTINS`) —
/// there is no db row yet, `builtin` is `true`, and `builtin_id` names which
/// built-in it is. Editing a built-in forks it: a db row appears carrying
/// `builtin_id`, `builtin` becomes `false`, and `id` becomes real.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct LibraryItem {
    #[ts(type = "number | null")]
    pub id: Option<i64>,
    /// `^[A-Za-z0-9][A-Za-z0-9._-]*$`, no `/`, no `..` — half of a filename.
    pub name: String,
    pub kind: LibraryKind,
    pub scope: LibraryScope,
    /// Required iff `scope` is `project`, and must be null iff `scope` is
    /// `user` — the same pairing rule `TaskPatch`'s neighbours enforce.
    #[ts(type = "number | null")]
    pub project_id: Option<i64>,
    /// The file's contents. May be empty.
    pub body: String,
    /// The built-in this row forked from, or null for a purely user-authored
    /// row. Unique when set — a built-in forks at most once.
    pub builtin_id: Option<String>,
    /// Derived, never stored: true iff this row has no db id (an unshadowed
    /// built-in reported in its place).
    pub builtin: bool,
    /// `prompt` only (mesa task 1139): whether this prompt is *also* written
    /// to `.claude/commands/<name>.md`, so Claude Code offers it as the slash
    /// command `/<name>`. The stored body is what is exported, byte for byte
    /// — no frontmatter is synthesised and no `{placeholder}` is rewritten,
    /// because the sync compares three plain strings and any transform would
    /// read as a permanent conflict. Always `false` on every other kind and
    /// on an unshadowed built-in (a built-in is code and carries no flag).
    pub export_command: bool,
    /// Derived from `kind`/`scope`/`name`/`export_command` via
    /// `core::library::relative_path`; null for a prompt that is not exported
    /// as a command, which has no file.
    pub path: Option<String>,
    /// The last body mesa and the file on disk agreed on — the sync
    /// baseline. Null until the first sync.
    pub synced_body: Option<String>,
    pub synced_at: Option<String>,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
    /// Derived, never stored (mesa task 1349): true iff this row is a fork
    /// whose built-in has changed since the fork last agreed with it — its
    /// body differs from the current built-in body, and the stored base (the
    /// built-in body at fork time, or at the last `keep`/`take`/`merge`) is
    /// unknown or differs too. Always `false` on an unshadowed built-in and
    /// on a row with no `builtin_id`.
    pub builtin_updated: bool,
    /// Derived, never stored: the current built-in body behind a fork, so a
    /// client can diff the fork against it; `None` on everything that is not
    /// a fork of a built-in that still exists.
    pub builtin_body: Option<String>,
    /// A `skill`'s sibling files beside `SKILL.md` (mesa task 1604) — path
    /// relative to the skill dir to text — so the item carries its whole
    /// folder. Empty (and absent on the wire) for every other kind and for a
    /// skill that is just `SKILL.md`.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    #[ts(optional, type = "Record<string, string>")]
    pub files: std::collections::BTreeMap<String, String>,
    /// [`files`](Self::files) as of the last sync agreement — the baseline's
    /// second half. Store-only, never on the wire.
    #[serde(skip)]
    #[ts(skip)]
    pub synced_files: std::collections::BTreeMap<String, String>,
}

/// One entry in a [`LibraryItem`]'s history. A row is appended only when the
/// body actually changes, so this is a list of distinct contents, not a list
/// of edits.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct LibraryVersion {
    #[ts(type = "number")]
    pub id: i64,
    #[ts(type = "number")]
    pub item_id: i64,
    pub body: String,
    /// Who wrote this body: `edit` (the item was saved in mesa) or
    /// `sync-pull` (the disk side won a sync and was pulled in).
    pub source: String,
    pub created_at: String,
}

/// One place a `hook` library item is wired into `.claude/settings.json`
/// (mesa task 1115) — a hook file on disk does nothing until Claude Code is
/// told to run it, and this is that instruction.
///
/// Named `LibraryHook*` rather than `Hook*` because mesa has an unrelated
/// hooks feature of its own (`core::hooks`, [`HookRun`], `~/.mesa/hooks.json`
/// and the `task-execute` event); these two share a word and nothing else.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct LibraryHookRegistration {
    /// A Claude Code hook event — one of `core::library::HOOK_EVENTS`.
    pub event: String,
    /// The tool/source pattern the group carries; `*` when it names none.
    pub matcher: String,
    /// The command string exactly as it appears in the settings file, which
    /// need not be the one mesa would have written (a hand-edited
    /// `bash …/stop-notify.sh --quiet` still counts as this hook).
    pub command: String,
}

/// One registration a `hook` declares for itself (naru task 2704): a
/// `# naru-hook: <Event> [<matcher>]` line in the leading comment block of
/// its body. `naru library hook enable <name>` with no `--event` registers
/// every one of them, and the web page's switch does the same.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct LibraryHookDefault {
    pub event: String,
    /// `*` when the line names none.
    pub matcher: String,
}

/// Where one `hook` library item stands in its scope's
/// `.claude/settings.json`, and what mesa would write to register it. The
/// same shape answers the read, the register and the unregister, so a caller
/// reads the outcome rather than inferring it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct LibraryHookStatus {
    /// Null for an unshadowed built-in, exactly as on [`LibraryItem`].
    #[ts(type = "number | null")]
    pub item_id: Option<i64>,
    pub name: String,
    /// The settings file this item's scope registers into — `$HOME` for
    /// `user`, the project's `local_path` for `project`.
    pub settings_path: String,
    /// The command mesa writes when it registers this hook.
    pub command: String,
    /// Derived: true iff `registrations` is non-empty.
    pub registered: bool,
    /// Derived (mesa task 1400): whether this hook's own file exists and is
    /// executable — a bare-path registration of a 0644 file fails with exit
    /// 126 on every event. Null when the hook is not registered.
    pub executable: Option<bool>,
    pub registrations: Vec<LibraryHookRegistration>,
    /// The registrations the hook's body declares for itself (naru task
    /// 2704), in the order it lists them; empty when it declares none, in
    /// which case an enable must name its event.
    pub defaults: Vec<LibraryHookDefault>,
    /// `core::library::HOOK_EVENTS`, carried so the editor's event list is
    /// the same list the server validates against and cannot drift from it.
    pub events: Vec<String>,
}

/// A hook command in `.claude/settings.json` whose script lives **outside**
/// `.claude/hooks/` (mesa task 1128) — invisible to the library, which only
/// ever sees that directory, and offered for *adoption*: moving the script
/// in and rewriting the command(s) that name it, on the user's explicit
/// action and never on a read. One row per script, however many events name
/// it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct LibraryOrphanHook {
    pub scope: LibraryScope,
    #[ts(type = "number | null")]
    pub project_id: Option<i64>,
    /// The settings file the command(s) were read from.
    pub settings_path: String,
    /// The script's absolute path on this machine, the token expanded
    /// (`~/`, `$HOME/`, `$CLAUDE_PROJECT_DIR/`) and canonicalised — the key
    /// `adopt` takes.
    pub path: String,
    /// Whether that file is on disk. A registration naming a missing file is
    /// still listed — it fires and errors every session, which is worth
    /// seeing — but cannot be adopted.
    pub exists: bool,
    /// The library name adoption would give it: the file's own name, since a
    /// hook's name is its whole filename.
    pub name: String,
    /// Every command naming this script, across events and groups.
    pub registrations: Vec<LibraryHookRegistration>,
    /// Why adoption would be refused right now — the name unusable, the
    /// destination `.claude/hooks/<name>` already taken, or a hook item of
    /// that name already at this scope — or `None` when it would go through.
    pub conflict: Option<String>,
}

/// How a synced path's mesa body (M) compares to the file on disk (D) against
/// the last-agreed baseline (B) — `core::library::classify`'s result, and the
/// one decision table `mesa library sync status` reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "kebab-case")]
#[ts(export, export_to = "../frontend/src/types/")]
pub enum LibrarySyncStatus {
    /// M == D. Not offered as a resolvable row.
    InSync,
    /// No file yet, never synced (B is null).
    MesaNew,
    /// No file, B == M — the disk side was deleted since the last sync.
    DiskDeleted,
    /// B == D, M != D — mesa changed since the last sync.
    MesaChanged,
    /// B == M, D != M — disk changed since the last sync.
    DiskChanged,
    /// Both sides moved since the last sync (or never synced and both sides
    /// have content) — the one real conflict; the user picks a side.
    BothChanged,
    /// A file with no mesa row at all.
    DiskNew,
}

impl LibrarySyncStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            LibrarySyncStatus::InSync => "in-sync",
            LibrarySyncStatus::MesaNew => "mesa-new",
            LibrarySyncStatus::DiskDeleted => "disk-deleted",
            LibrarySyncStatus::MesaChanged => "mesa-changed",
            LibrarySyncStatus::DiskChanged => "disk-changed",
            LibrarySyncStatus::BothChanged => "both-changed",
            LibrarySyncStatus::DiskNew => "disk-new",
        }
    }
}

/// One row of a sync scan — one *path*, comparing the mesa side to the disk
/// side. `item_id`/`builtin_id` are both null only for a `disk-new` row (a
/// file with no mesa row at all).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct LibrarySyncRow {
    #[ts(type = "number | null")]
    pub item_id: Option<i64>,
    pub builtin_id: Option<String>,
    pub name: String,
    pub kind: LibraryKind,
    pub scope: LibraryScope,
    #[ts(type = "number | null")]
    pub project_id: Option<i64>,
    pub path: String,
    pub status: LibrarySyncStatus,
    pub mesa_body: Option<String>,
    pub disk_body: Option<String>,
    pub baseline: Option<String>,
    /// The disk file's mtime, in mesa's own timestamp text (`YYYY-MM-DD
    /// HH:MM:SS`, UTC — what SQLite's `datetime('now')` writes for every
    /// stored timestamp). `None` when there is no file, or when the platform
    /// does not report an mtime for it: a value mesa could not determine is
    /// null, never a zero.
    pub disk_mtime: Option<String>,
    /// When mesa's own side last changed — the newest
    /// `library_versions.created_at` for the item when it has any history,
    /// else the item's `updated_at`, since `updated_at` also moves on a
    /// rename. `None` for an unshadowed built-in (there is no row) and for a
    /// `disk-new` row (there is no mesa side).
    pub mesa_updated_at: Option<String>,
    /// The line-level mesa-vs-disk diff, `Some` only when both sides exist
    /// **and** differ — `None` for `in-sync` and for every one-sided status,
    /// where the whole body of the one side that exists is the whole story.
    /// Deliberately two-way: `baseline` is carried separately, and mesa-vs-disk
    /// is what a resolution actually picks between.
    pub diff: Option<Vec<LibraryDiffLine>>,
    /// The row's item is a fork whose built-in changed under it
    /// ([`LibraryItem::builtin_updated`], mesa task 1349) — a separate fact
    /// from `status`, which compares Naru with the disk and so can read
    /// `in-sync` while the built-in has moved on.
    pub builtin_updated: bool,
    /// A skill's sibling files on each side (mesa task 1604), empty and
    /// absent for everything else. They are part of what `status` and `diff`
    /// compare: a sibling edit on either side is never `in-sync`.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    #[ts(optional, type = "Record<string, string>")]
    pub mesa_files: std::collections::BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    #[ts(optional, type = "Record<string, string>")]
    pub disk_files: std::collections::BTreeMap<String, String>,
}

/// Which side one line of a [`LibrarySyncRow::diff`] belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "kebab-case")]
#[ts(export, export_to = "../frontend/src/types/")]
pub enum LibraryDiffKind {
    /// Present, identical, on both sides.
    Context,
    /// Only in mesa's stored body — choosing `disk` loses it.
    MesaOnly,
    /// Only in the file on disk — choosing `mesa` loses it.
    DiskOnly,
}

/// One line of a sync row's diff. Line numbers are 1-based and present only
/// on the side the line exists in; a line carrying **neither** is
/// `core::library::diff_lines`'s truncation marker, the one line that is not
/// content from either side.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct LibraryDiffLine {
    pub kind: LibraryDiffKind,
    pub mesa_line: Option<u32>,
    pub disk_line: Option<u32>,
    pub text: String,
}

/// The outcome of applying one resolution from `POST /api/library/sync`.
/// Apply is per-row, not all-or-nothing across the batch: a failing row is
/// reported here and the rest still apply.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct LibrarySyncResult {
    pub path: String,
    /// `mesa | disk | skip`, echoing the resolution this result answers.
    pub choice: String,
    pub applied: bool,
    pub error: Option<String>,
    /// Something worth knowing about an applied row that is not a failure —
    /// a user-scope tool linked into a `~/.local/bin` that is not on `PATH`
    /// (naru task 2464). `null` otherwise.
    pub note: Option<String>,
}

// ---- library import/export (mesa task 963) ----
//
// A bundle is a downloadable snapshot of a library's *contents*, portable to
// another mesa instance — `core::library::export`/`import`. It deliberately
// carries none of a row's machine-local facts: no `id`, `created_at` or
// `updated_at` (identity/bookkeeping on this database), no `synced_body` or
// `synced_at` (a fact about *this machine's* disk that must never travel),
// no `path` (derived), and no version history (a bundle is contents, not a
// past). An unshadowed built-in is never included — it is code, not a row,
// and identical on the receiving instance by construction — while a
// *forked* built-in travels, carrying its `builtin_id` so it lands as a
// fork on the far side too.

/// One library row as it travels between mesa instances.
///
/// `Deserialize` is written by hand rather than derived (`impl` below)
/// because a bundle exported before mesa task 1139 carries `"kind":
/// "command"`, a word [`LibraryKind`] no longer has: it is read as a prompt
/// with `export_command` on — the same row the migration made of every stored
/// command — so an old export still imports. Nothing else in mesa reads the
/// old word.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct LibraryBundleItem {
    pub name: String,
    pub kind: LibraryKind,
    pub scope: LibraryScope,
    /// The project's NAME, not its id — ids are machine-local. Present iff
    /// `scope` is `project`, resolved back to an id on import via
    /// `Store::find_project_by_name`.
    pub project: Option<String>,
    pub body: String,
    /// The built-in this row forked from, so a fork imports as a fork.
    pub builtin_id: Option<String>,
    /// [`LibraryItem::export_command`]; absent in a bundle older than mesa
    /// task 1139, which reads as `false`.
    pub export_command: bool,
    /// [`LibraryItem::files`]; absent in a bundle older than mesa task 1604,
    /// which reads as none.
    ///
    /// `None` is "this bundle says nothing about the siblings" (an old
    /// bundle, or a skill with none): import leaves a local skill's siblings
    /// alone and the preview does not compare them. A carried map is
    /// authoritative.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "Record<string, string>")]
    pub files: Option<std::collections::BTreeMap<String, String>>,
}

/// The wire shape [`LibraryBundleItem`] is read through: `kind` as the raw
/// word, so the legacy `command` can be mapped before it is an enum.
#[derive(Deserialize)]
struct LibraryBundleItemWire {
    name: String,
    kind: String,
    scope: LibraryScope,
    #[serde(default)]
    project: Option<String>,
    body: String,
    #[serde(default)]
    builtin_id: Option<String>,
    #[serde(default)]
    export_command: bool,
    #[serde(default)]
    files: Option<std::collections::BTreeMap<String, String>>,
}

impl<'de> Deserialize<'de> for LibraryBundleItem {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let wire = LibraryBundleItemWire::deserialize(deserializer)?;
        let (kind, export_command) = match wire.kind.as_str() {
            // mesa task 1139: a pre-1139 bundle's `command` is a prompt that
            // exports — exactly what migration index 54 made of the stored
            // rows.
            "command" => (LibraryKind::Prompt, true),
            other => (
                LibraryKind::parse(other).ok_or_else(|| {
                    serde::de::Error::unknown_variant(
                        other,
                        &[
                            "agent",
                            "skill",
                            "hook",
                            "prompt",
                            "claude-md",
                            "tool",
                            "panel",
                            "command",
                        ],
                    )
                })?,
                wire.export_command,
            ),
        };
        // mesa task 1302: a fork of a renamed built-in (`mesa-live`,
        // `mesa-retro`) is read as a fork of its new id, with the same name and
        // frontmatter rewrite migration index 71 made of the stored forks.
        let (mut name, mut body, mut builtin_id) = (wire.name, wire.body, wire.builtin_id);
        if let Some(old) = builtin_id.clone() {
            let new = crate::core::library::canonical_builtin_id(&old);
            if new != old {
                if name == old {
                    name = new.to_string();
                }
                if let Some(renamed) =
                    crate::core::library::rename_frontmatter_name(&body, &old, new)
                {
                    body = renamed;
                }
                builtin_id = Some(new.to_string());
            }
        }
        Ok(LibraryBundleItem {
            name,
            kind,
            scope: wire.scope,
            project: wire.project,
            body,
            builtin_id,
            export_command,
            files: wire.files,
        })
    }
}

/// A downloadable bundle of a library's contents (`core::library::export`),
/// portable to another mesa instance.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct LibraryBundle {
    /// Format version; `1` today. A bundle whose version this mesa does not
    /// know is refused whole, not partly applied (`core::library::import`).
    pub version: u32,
    pub exported_at: String,
    pub items: Vec<LibraryBundleItem>,
}

/// How one bundle item compares to what this instance already holds —
/// [`core::library::import_preview`]'s verdict, and the only four shapes an
/// import can meet. Deliberately *not* [`LibrarySyncStatus`]'s seven: a
/// bundle carries no sync baseline (it is a fact about the exporting
/// machine's disk alone), so there is no third string to classify against.
/// Two bodies and a choice is the whole of it — plus the one case where
/// there are not even two bodies, because the item could not be matched at
/// all.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "kebab-case")]
#[ts(export, export_to = "../frontend/src/types/")]
pub enum LibraryImportStatus {
    /// Nothing here claims this item's identity — it would be created.
    New,
    /// A row already holds it, byte-for-byte. Nothing to decide.
    Identical,
    /// A row already holds it with a different body — the one real
    /// conflict; the user picks a side, exactly as a sync does.
    Conflict,
    /// The item could not be matched against anything, and importing it
    /// would fail the same way (an unknown project name, a scope/project
    /// pairing the bundle got wrong). Its own status rather than `New`,
    /// because the JSON *is* the interface: a caller counting `new` rows to
    /// learn what an import would create must not silently be handed an item
    /// that is going to fail. The variant says *that* it cannot resolve;
    /// [`LibraryImportRow::error`] says why.
    Unresolvable,
}

impl LibraryImportStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            LibraryImportStatus::New => "new",
            LibraryImportStatus::Identical => "identical",
            LibraryImportStatus::Conflict => "conflict",
            LibraryImportStatus::Unresolvable => "unresolvable",
        }
    }
}

/// One row of an import preview — one bundle item, against the row this
/// instance would actually resolve it to. Computed server-side rather than
/// guessed at in the browser because the matching rule is import's own
/// (`(kind, scope, project, name)`, then the `builtin_id`'s existing fork),
/// and a preview that matched differently would be a preview of something
/// else. Writes nothing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct LibraryImportRow {
    pub name: String,
    pub kind: LibraryKind,
    pub scope: LibraryScope,
    /// The project's NAME, as the bundle item carries it.
    pub project: Option<String>,
    pub status: LibraryImportStatus,
    /// The db id of the row this item resolved to, null when none did.
    #[ts(type = "number | null")]
    pub item_id: Option<i64>,
    /// The existing row's body — null when nothing was resolved.
    pub local_body: Option<String>,
    pub bundle_body: String,
    /// When the local row last changed — the newest
    /// `library_versions.created_at` when it has any history, else its
    /// `updated_at`, exactly as [`LibrarySyncRow::mesa_updated_at`] is read.
    /// The imported side's own date is the bundle's `exported_at`, which is
    /// bundle-level and therefore not repeated on every row.
    pub local_updated_at: Option<String>,
    /// The line-level local-vs-bundle diff, `Some` only for `conflict` —
    /// [`LibrarySyncRow::diff`]'s own rule, both sides existing and
    /// differing. The diff's "mesa" side is the local row, its "disk" side
    /// the bundle.
    pub diff: Option<Vec<LibraryDiffLine>>,
    /// Why this item could not even be matched (an unknown project name, a
    /// scope/project pairing the bundle got wrong) — the same failure
    /// `import` would report as `status: "failed"`. Non-null for exactly the
    /// `unresolvable` status, which is the one that says *that* it cannot
    /// resolve; this says why.
    pub error: Option<String>,
}

/// The outcome of importing one bundle item. Import is per-item, not
/// all-or-nothing — a failing item is reported here and the rest still
/// apply. (Deliberately the same posture as `LibrarySyncResult`.)
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct LibraryImportResult {
    pub name: String,
    pub kind: LibraryKind,
    pub scope: LibraryScope,
    /// `created | replaced | skipped | failed`.
    pub status: String,
    /// The db id of the row this item resolved to — the one created,
    /// replaced, or left untouched by a `skip`, which is how a caller
    /// identifies the row that won a conflict it did not overwrite. Null
    /// only for `failed`, where no row was reached at all.
    #[ts(type = "number | null")]
    pub item_id: Option<i64>,
    pub error: Option<String>,
}

// ---- CC Dashboard (Claude Code telemetry) ----
//
// Read-only analytics derived from Claude Code's own session transcripts
// (`~/.claude/projects/**/*.jsonl`), not from the mesa store. Aggregated in
// `core::cc` and surfaced by `mesa cc` (CLI) and `GET /api/cc` (web). All token
// counts are i64 (well within JS safe-integer range); costs are estimated from a
// static per-model price table and are labelled as estimates in the UI.

/// A four-way token split shared by every CC aggregate. `cache_read` is context
/// served from the prompt cache (cheap); `cache_creation` is context written to
/// it (a premium over plain input).
#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct CcTokens {
    #[ts(type = "number")]
    pub input: i64,
    #[ts(type = "number")]
    pub output: i64,
    #[ts(type = "number")]
    pub cache_read: i64,
    #[ts(type = "number")]
    pub cache_creation: i64,
}

/// Headline figures for the selected time window.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct CcOverview {
    /// Distinct Claude Code sessions active in the window.
    #[ts(type = "number")]
    pub sessions: i64,
    /// Calendar days with any activity.
    #[ts(type = "number")]
    pub active_days: i64,
    /// Assistant turns that reported token usage.
    #[ts(type = "number")]
    pub messages: i64,
    pub tokens: CcTokens,
    #[ts(type = "number")]
    pub total_tokens: i64,
    /// Estimated spend in USD (static price table; see `core::cc`).
    pub est_cost_usd: f64,
    /// The part of `est_cost_usd` that came from headless `claude -p` calls
    /// (the usage ledger; Claude's reported cost, not an estimate).
    pub headless_cost_usd: f64,
    pub avg_session_minutes: f64,
    pub median_session_minutes: f64,
    pub avg_tokens_per_session: f64,
    /// cache_read / (cache_read + input): how much input was served from cache.
    pub cache_hit_ratio: f64,
    pub first_activity: Option<String>,
    pub last_activity: Option<String>,
    /// Models in the window with token usage that no price row matches, so
    /// they count $0 toward `est_cost_usd` (naru task 2603). Sorted; empty
    /// when every model is priced. Add a `pricing` row to price one.
    pub unpriced_models: Vec<String>,
}

/// One day's totals (the daily activity series).
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct CcDayPoint {
    /// `YYYY-MM-DD` (UTC).
    pub date: String,
    #[ts(type = "number")]
    pub sessions: i64,
    #[ts(type = "number")]
    pub messages: i64,
    pub tokens: CcTokens,
    #[ts(type = "number")]
    pub total_tokens: i64,
    pub est_cost_usd: f64,
    /// The headless share of `est_cost_usd` (see [`CcOverview`]).
    pub headless_cost_usd: f64,
}

/// Usage rolled up by model id.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct CcModelStat {
    pub model: String,
    #[ts(type = "number")]
    pub messages: i64,
    #[ts(type = "number")]
    pub sessions: i64,
    pub tokens: CcTokens,
    #[ts(type = "number")]
    pub total_tokens: i64,
    pub est_cost_usd: f64,
}

/// Usage rolled up by `attributionSkill` — the skill-optimization view.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct CcSkillStat {
    pub skill: String,
    #[ts(type = "number")]
    pub messages: i64,
    #[ts(type = "number")]
    pub sessions: i64,
    pub tokens: CcTokens,
    #[ts(type = "number")]
    pub total_tokens: i64,
    pub est_cost_usd: f64,
}

/// Usage rolled up by `attributionAgent` (subagents).
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct CcAgentStat {
    pub agent: String,
    #[ts(type = "number")]
    pub messages: i64,
    #[ts(type = "number")]
    pub sessions: i64,
    pub tokens: CcTokens,
    #[ts(type = "number")]
    pub total_tokens: i64,
    pub est_cost_usd: f64,
}

/// One row of the model scorecard: every subagent run of one agent on one
/// model (`mesa cc scorecard`, mesa task 1514). Reasoning effort is not in any
/// transcript, so it is deliberately not a column here — it rides only on
/// [`CcModelChange`].
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct CcScorecardRow {
    pub agent: String,
    pub model: String,
    /// Runs in this group — the sample size every mean below rests on.
    #[ts(type = "number")]
    pub runs: i64,
    pub total_cost: f64,
    pub cost_per_run: f64,
    pub turns_per_run: f64,
    pub tokens_per_run: f64,
    pub wall_secs_per_run: f64,
    pub wall_secs_median: f64,
    /// Start of the earliest / latest run, `YYYY-MM-DD HH:MM:SS` UTC.
    pub first_run: String,
    pub last_run: String,
    /// Runs whose session's first prompt names an existing task (mesa task
    /// 1534) — the sample size of the two counts below. Unlinked runs are in
    /// `runs` but not here.
    #[ts(type = "number")]
    pub task_runs: i64,
    /// Of `task_runs`, those whose task is `done` **now**.
    #[ts(type = "number")]
    pub task_done: i64,
    /// Of `task_runs`, those whose task was moved `in_progress` back to
    /// `todo`/`backlog` at or after the run's session started.
    #[ts(type = "number")]
    pub task_requeued: i64,
}

/// A point where an agent definition's `model:` or `effort:` frontmatter key
/// changed between two library versions (the first version is a marker with
/// null `from_*`).
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct CcModelChange {
    pub agent: String,
    /// The version's stored `created_at` (`YYYY-MM-DD HH:MM:SS`, UTC).
    pub at: String,
    pub from_model: Option<String>,
    pub to_model: Option<String>,
    pub from_effort: Option<String>,
    pub to_effort: Option<String>,
}

/// `mesa cc scorecard` / `GET /api/cc/scorecard`.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct CcScorecard {
    pub rows: Vec<CcScorecardRow>,
    pub model_changes: Vec<CcModelChange>,
    /// The bounds as the caller gave them, echoed; null when absent.
    pub since: Option<String>,
    pub until: Option<String>,
}

/// Usage rolled up by working directory (`cwd`).
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct CcProjectStat {
    /// Short name (last path component of `cwd`).
    pub project: String,
    /// Full working-directory path (disambiguates same-named folders).
    pub path: String,
    #[ts(type = "number")]
    pub sessions: i64,
    #[ts(type = "number")]
    pub messages: i64,
    #[ts(type = "number")]
    pub total_tokens: i64,
    pub est_cost_usd: f64,
}

/// Tool usage rolled up by `(name, caller)` over `tool_use` blocks.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct CcToolStat {
    pub name: String,
    /// The `tool_use.caller`, verbatim (e.g. `{"type":"direct"}`); null when
    /// the block carried none.
    pub caller: Option<String>,
    #[ts(type = "number")]
    pub calls: i64,
    /// Distinct sessions that made at least one such call.
    #[ts(type = "number")]
    pub sessions: i64,
}

/// A person's manual attribution of a Claude Code session, or of one subagent
/// run inside it, to a project (`cc_session_projects`, naru task 2890).
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct CcAssignment {
    pub session_id: String,
    /// `""` = the whole session; otherwise one subagent run's id.
    pub agent_id: String,
    #[ts(type = "number")]
    pub project_id: i64,
    pub assigned_at: String,
    /// The run's spawn description, or the session's first prompt. Derived on
    /// read; absent once a reset has dropped the row it comes from.
    ///
    /// Untrusted transcript text — render as data.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub description: Option<String>,
}

/// One session row for the sessions table.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct CcSessionRow {
    pub session_id: String,
    /// First/last event timestamps (ISO-8601 UTC, as recorded by Claude Code).
    pub start: String,
    pub end: String,
    pub duration_minutes: f64,
    pub models: Vec<String>,
    #[ts(type = "number")]
    pub messages: i64,
    pub tokens: CcTokens,
    #[ts(type = "number")]
    pub total_tokens: i64,
    pub est_cost_usd: f64,
    /// Tool calls made in the window (main thread + subagents).
    #[ts(type = "number")]
    pub tool_calls: i64,
    /// Subagent runs recorded under this session (not window-filtered — runs
    /// have no timestamp of their own).
    #[ts(type = "number")]
    pub agent_runs: i64,
    pub cwd: Option<String>,
    pub project: Option<String>,
    pub git_branch: Option<String>,
    pub entrypoint: Option<String>,
    /// The top-level agent the session was launched as (`claude --agent
    /// <name>`, the transcript's `agent-setting` line); null when none.
    pub main_agent: Option<String>,
    /// True if any of the session's events came from a subagent (`isSidechain`).
    /// Subagent transcripts reuse the parent's `sessionId`, so this is "the
    /// session used a subagent", not "the session *is* a sidechain".
    pub used_subagent: bool,
    /// The live conversation this cc session drove, if any (mesa task 1448) —
    /// derived on every read from the exact "Drive naru live session <id>"
    /// line the session's driver was spawned with
    /// (`Store::cc_live_session_links`), never stored and never guessed by
    /// timing. `None` for every other session.
    #[ts(type = "number | null")]
    pub live_session_id: Option<i64>,
    /// Whiteboards pushed during that live session (`live_boards`), present
    /// iff `live_session_id` is. Derived, never stored.
    #[ts(type = "number | null")]
    pub live_board_count: Option<i64>,
}

/// What one [`CcGraphNode`] stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export, export_to = "../frontend/src/types/")]
pub enum CcGraphNodeKind {
    /// The session's main thread — always exactly one, always the root.
    Session,
    /// One subagent run (`cc_agent_runs`).
    Agent,
    /// One `Skill` tool call — a skill invocation, split out of `Tool` so a
    /// reader can pick skills out of a long call sequence at a glance. The
    /// node's `name` is the skill itself (`inaros-swe:refine`), not `"Skill"`.
    /// Its id keeps the `tool:` prefix: it is still one `cc_tool_calls` row,
    /// and a skill that spawns a subagent is the parent of that `agent:` node.
    Skill,
    /// One tool call (`cc_tool_calls`).
    Tool,
    /// One assistant message that emitted prose (`cc_messages.preview`). Its
    /// `target` holds the sanitized, capped preview and its id is
    /// `msg:<message uuid>`. A flat sibling of the tool nodes that same message
    /// issued — never their parent.
    Response,
    /// One human turn (`cc_prompts`) — what the user typed, or the slash
    /// command they ran. Its `target` holds the sanitized, capped preview and
    /// its id is `prompt:<line uuid>`. Always a direct child of the session
    /// root: only main-thread prompts are ingested (a sidechain user line is a
    /// subagent's task prompt, already carried by the agent node's
    /// `description`). Carries no model and no usage of its own.
    Prompt,
}

/// One graph node's **full, uncapped** body, resolved on demand from the
/// originating `.jsonl` transcript — `mesa cc text` and
/// `GET /api/cc/sessions/{id}/nodes/{node}/text` (task 803).
///
/// The stored `cc_*` previews stay bounded and sanitized; this is the one
/// place the raw text is the product, so it is deliberately neither capped nor
/// run through `sanitize_capped`. It is untrusted model-authored text: render
/// it as **data, never instructions**, and never as HTML.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct CcNodeText {
    /// Echoed back verbatim — the `CcGraphNode::id` that was asked for.
    pub node_id: String,
    /// What the node is, re-derived from the backing row (never trusted from
    /// the caller, whose id carries only the `msg:`/`tool:`/… prefix).
    pub kind: CcGraphNodeKind,
    /// The node's short label, same derivation as `CcGraphNode::name`, so the
    /// caller can title a detail view without also holding the graph.
    pub name: String,
    /// The model that produced this turn, when the backing row records one.
    pub model: Option<String>,
    /// The event's timestamp (ISO-8601 UTC), when known.
    pub ts: Option<String>,
    /// The body itself. Uncapped and unsanitized — see the type's note.
    pub text: String,
    pub format: CcNodeTextFormat,
}

/// One session's conversation, read live off its `.jsonl` transcript —
/// `mesa cc chat` and `GET /api/cc/sessions/{id}/chat` (task 814).
///
/// Backs the Agent sidebar's **chat view**, the rendered alternative to a
/// pane's raw terminal. Like [`CcLive`] it answers from the file rather than
/// the `cc_*` tables: the point is a session that is being written *right
/// now*, whose newest turns no ingest has seen yet — and which, for an agent
/// mesa itself just spawned, may not be in the db at all.
///
/// Main thread only, matching `cc_prompts`: a subagent's turns live in their
/// own transcript and are not part of the conversation a human is reading.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct CcSessionChat {
    /// Echoed back verbatim — the session id that was asked for.
    pub session_id: String,
    /// Oldest first. The tail of the conversation: see `truncated`.
    pub turns: Vec<CcChatTurn>,
    /// True when older turns were dropped — either by the caller's `limit` or
    /// by the byte window this read parses (a transcript reaches tens of
    /// megabytes and this is a poll). A single honest boolean rather than a
    /// count: the byte window drops an *unknown* number of turns, so any
    /// number here would be invented.
    pub truncated: bool,
    /// The `AskUserQuestion` call this session is **waiting on**, when it is
    /// waiting on one (task 866) — the one turn a reader can do something
    /// about rather than only watch. Derived on every read from the same
    /// window the turns come from (the last such `tool_use` carrying no
    /// `tool_result`), never stored, and `None` for every session that is not
    /// blocked on a question.
    pub pending_question: Option<CcChatAsk>,
}

/// The `AskUserQuestion` call a session is blocked on — see
/// [`CcSessionChat::pending_question`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct CcChatAsk {
    /// The `tool_use_id` of the call. Also the id of the `tool` turn it
    /// appears as in `turns`, so a client can tell the two apart across polls
    /// — a *second* question is a different id, and answering the first one
    /// makes this whole field `None`.
    pub id: String,
    /// The questions of that one call, in the order the agent asked them —
    /// which is also the order its own chooser walks them in.
    pub questions: Vec<CcChatQuestion>,
}

/// One question of a [`CcChatAsk`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct CcChatQuestion {
    /// The question itself, bounded (`sanitize_capped`) like every other
    /// transcript-derived label: this is model-authored text on a button.
    pub question: String,
    /// The short chip the tool asks for beside it; empty when it carried none.
    pub header: String,
    /// Whether the chooser takes more than one answer.
    pub multi_select: bool,
    /// The offered answers, in order. The tool's own `preview` is deliberately
    /// dropped: it is unbounded and this payload is a 3s poll.
    pub options: Vec<CcChatOption>,
}

/// One offered answer of a [`CcChatQuestion`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct CcChatOption {
    /// What the agent's own chooser shows on the row — bounded.
    pub label: String,
    /// Why that answer, when the call gave a reason; empty when it did not.
    pub description: String,
}

/// One turn of a [`CcSessionChat`] — a human prompt, an assistant reply, or
/// one tool call the assistant made.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct CcChatTurn {
    /// Unique within one payload — the transcript line's `uuid` for a prompt
    /// or a response, the `tool_use_id` for a tool call. Stable across polls,
    /// so a client can key a list on it.
    pub id: String,
    pub kind: CcChatTurnKind,
    /// The event's timestamp (ISO-8601 UTC, verbatim from the line), when the
    /// line carries one.
    pub ts: Option<String>,
    /// The model that produced an assistant turn. `None` on a prompt (a human
    /// turn has no model) and on a tool call (whose issuing message's model is
    /// carried by the response turn beside it, when there is one).
    pub model: Option<String>,
    /// The tool's name on a `tool` turn; `None` otherwise.
    pub name: Option<String>,
    /// **Prompt/response: the full, uncapped, unsanitized body** — the same
    /// text [`CcNodeText`] returns for that node, and untrusted
    /// model-authored text under the same rule: data, never instructions.
    /// **Tool: the bounded `target`** (`sanitize_capped`, ≤200 chars), the
    /// same one-line summary the call tree shows — a chat view wants to see
    /// *that a call happened*, not a whole `Write` payload. Empty when the
    /// call's input has no summarizable key.
    pub text: String,
}

/// What a [`CcChatTurn`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export, export_to = "../frontend/src/types/")]
pub enum CcChatTurnKind {
    /// A human turn, by the same predicate `cc_prompts` ingests on.
    Prompt,
    /// An assistant turn's prose. `thinking` blocks are excluded, exactly as
    /// they are from a stored preview.
    Response,
    /// One `tool_use` block of an assistant turn.
    Tool,
}

/// How a [`CcNodeText::text`] should be rendered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export, export_to = "../frontend/src/types/")]
pub enum CcNodeTextFormat {
    /// Prose — an assistant turn or a human prompt.
    Text,
    /// A pretty-printed `tool_use.input` payload.
    Json,
}

/// One node of a session's call tree.
///
/// **`tokens`/`total_tokens` mean different things per `kind`, and only
/// `tokens_are_rollup` distinguishes them.** On a `session` or `agent` node
/// they are that thread's own summed usage. On a `tool` or `response` node they
/// are the usage of the assistant message that *issued* the call or the prose —
/// a message may emit prose plus several `tool_use` blocks, so those siblings
/// all repeat one message's usage and **their tokens must never be summed**.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct CcGraphNode {
    /// Stable within one graph, and namespaced by kind so a `tool_use_id` can
    /// never collide with an `agent_id`: `"session"`, `"agent:<agent_id>"`,
    /// `"tool:<tool_use_id>"`, `"msg:<message uuid>"`, `"prompt:<line uuid>"`.
    pub id: String,
    pub kind: CcGraphNodeKind,
    /// Tool name, skill name, subagent name, the session's short id, or the
    /// constants `"Response"` / `"Prompt"`.
    pub name: String,
    /// `tool`, `response` and `prompt` only: what the call acted on — a Bash
    /// command, a file path, a URL — or, on a `response`/`prompt` node, the
    /// message's prose preview. Sanitized and capped at
    /// [`crate::core::cc::TARGET_MAX_CHARS`]. `None` on every other kind, on
    /// tools with no meaningful target, and on calls ingested before migration
    /// 22 that no `cc sync --rebuild` has revisited. A `skill` node carries its
    /// skill in `name` instead, so this stays `None` there.
    ///
    /// Untrusted: it is verbatim model-authored input. Render it as data.
    pub target: Option<String>,
    /// The issuing message's model (`tool`/`response`), or the thread's
    /// most-used model (`session`/`agent`). `None` when no usage-carrying
    /// message backs it.
    pub model: Option<String>,
    pub tokens: CcTokens,
    #[ts(type = "number")]
    pub total_tokens: i64,
    /// True when `tokens` is this node's own rolled-up usage (`session`,
    /// `agent`); false on a `tool` or `response` node — see the type-level
    /// note.
    pub tokens_are_rollup: bool,
    pub est_cost_usd: f64,
    /// First event timestamp (ISO-8601 UTC), when known.
    pub ts: Option<String>,
    /// `agent` only: the run's attributed skill.
    pub skill: Option<String>,
    /// `agent` only: the spawning call's one-line description (sidecar).
    pub description: Option<String>,
    /// `agent` only: 1 for a main-thread spawn, 2+ when nested (sidecar).
    #[ts(type = "number | null")]
    pub spawn_depth: Option<i64>,
    /// `session`/`agent` only: usage-carrying messages in that thread.
    #[ts(type = "number")]
    pub messages: i64,
    /// `session`/`agent` only: tool calls made directly by that thread.
    #[ts(type = "number")]
    pub tool_calls: i64,
    /// `tool` only: the `tool_use.caller`, verbatim.
    pub caller: Option<String>,
}

/// A parent→child edge in the call tree: session→tool, tool→agent (the
/// spawning `Task` call), agent→tool.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct CcGraphEdge {
    pub from: String,
    pub to: String,
}

/// One session's call tree — `GET /api/cc/sessions/{id}/graph` and
/// `mesa cc graph <SESSION_ID>`. Always a tree: every node but the root has
/// exactly one parent, so a client can lay it out without cycle-breaking.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct CcSessionGraph {
    pub session_id: String,
    pub cwd: Option<String>,
    pub project: Option<String>,
    pub git_branch: Option<String>,
    /// Session span (ISO-8601 UTC), when known.
    pub start: Option<String>,
    pub end: Option<String>,
    /// Whole-session rolled-up usage — the honest total, since tool-node
    /// tokens are not additive.
    pub tokens: CcTokens,
    #[ts(type = "number")]
    pub total_tokens: i64,
    pub est_cost_usd: f64,
    /// Root first, then the rest oldest-first.
    pub nodes: Vec<CcGraphNode>,
    pub edges: Vec<CcGraphEdge>,
    /// True when `limit` dropped tool, response **or** prompt nodes. Subagent
    /// nodes and the tool calls that spawned them are never dropped, so the
    /// tree stays connected.
    pub truncated: bool,
    /// How many tool nodes were dropped.
    #[ts(type = "number")]
    pub omitted_tool_calls: i64,
    /// How many response nodes were dropped by `limit`. Budgeted separately
    /// from tool calls, so `omitted_tool_calls` keeps counting tool calls only.
    #[ts(type = "number")]
    pub omitted_responses: i64,
    /// How many prompt nodes were dropped by `limit`. A third independent
    /// budget, for the same reason responses got the second one: prompts are
    /// their own unbounded population, so riding either existing budget would
    /// make that budget's counter report something other than what it names.
    #[ts(type = "number")]
    pub omitted_prompts: i64,
}

/// One session's aggregate detail — `GET /api/cc/sessions/{id}` and
/// `mesa cc session <ID>`, the default drill-down from the sessions table.
///
/// Aggregated server-side over **every** persisted row, deliberately not
/// derived from [`CcSessionGraph`]: that payload caps its tool nodes, and its
/// tool/response nodes repeat their issuing message's usage, so neither an
/// exact per-tool count nor a token-over-time series is recoverable from it.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct CcSessionDetail {
    pub session_id: String,
    pub cwd: Option<String>,
    /// Short name (last path component of `cwd`), same derivation as
    /// [`CcSessionRow`].
    pub project: Option<String>,
    pub git_branch: Option<String>,
    pub entrypoint: Option<String>,
    /// The project this whole session is manually assigned to
    /// (`cc_session_projects`), `None` = attributed by `cwd`.
    #[ts(type = "number | null")]
    pub assigned_project_id: Option<i64>,
    /// Session span (ISO-8601 UTC), when known.
    pub start: Option<String>,
    pub end: Option<String>,
    pub duration_minutes: f64,
    pub used_subagent: bool,
    /// The live conversation this session drove, if any — see
    /// [`CcSessionRow::live_session_id`]. `None` for every other session.
    #[ts(type = "number | null")]
    pub live_session_id: Option<i64>,
    /// Whiteboards pushed during that live session, present iff
    /// `live_session_id` is. Derived, never stored.
    #[ts(type = "number | null")]
    pub live_board_count: Option<i64>,
    /// Whole-session rollup: main thread + every subagent.
    pub tokens: CcTokens,
    #[ts(type = "number")]
    pub total_tokens: i64,
    pub est_cost_usd: f64,
    #[ts(type = "number")]
    pub messages: i64,
    #[ts(type = "number")]
    pub tool_calls: i64,
    /// Subagent runs recorded under this session.
    #[ts(type = "number")]
    pub agent_runs: i64,
    /// The main thread alone — the half of the rollup that is not subagents.
    pub main: CcSessionThreadStat,
    /// One entry per subagent thread, `total_tokens` desc (`agent_id` asc ties).
    pub agents: Vec<CcSessionThreadStat>,
    pub models: Vec<CcSessionModelStat>,
    pub tools: Vec<CcSessionToolStat>,
    pub skills: Vec<CcSessionSkillStat>,
    /// Evenly-sized buckets over the session span; see
    /// [`crate::core::cc::ACTIVITY_BUCKETS`].
    pub activity: Vec<CcSessionBucket>,
}

/// One thread of a session: the main thread (`agent_id: None`) or one subagent.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct CcSessionThreadStat {
    /// `None` = the main thread.
    pub agent_id: Option<String>,
    /// Agent type / skill / spawn description, from `cc_agent_runs`. All `None`
    /// for a thread seen only in messages or tool calls (no run row).
    ///
    /// Untrusted transcript text — render as data.
    pub agent: Option<String>,
    pub skill: Option<String>,
    pub description: Option<String>,
    #[ts(type = "number | null")]
    pub spawn_depth: Option<i64>,
    /// The project this run is manually assigned to, `None` = follows the
    /// session. Always `None` for the main thread (its assignment is
    /// [`CcSessionDetail::assigned_project_id`]).
    #[ts(type = "number | null")]
    pub assigned_project_id: Option<i64>,
    /// The thread's most-used model.
    pub model: Option<String>,
    #[ts(type = "number")]
    pub messages: i64,
    #[ts(type = "number")]
    pub tool_calls: i64,
    pub tokens: CcTokens,
    #[ts(type = "number")]
    pub total_tokens: i64,
    pub est_cost_usd: f64,
    /// First/last event in this thread (ISO-8601 UTC), when known.
    pub start: Option<String>,
    pub end: Option<String>,
    /// The stretches of `start..=end` this thread was working, coalesced from
    /// its own event timestamps; the gaps between them are time it spent
    /// waiting. See [`crate::core::cc::THREAD_IDLE_GAP_SECS`]. Empty for a
    /// thread with no events at all.
    pub active: Vec<CcInterval>,
}

/// One closed stretch of wall-clock time, both ends ISO-8601 UTC — the same
/// form [`CcSessionThreadStat::start`]/`end` take.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct CcInterval {
    pub start: String,
    pub end: String,
}

/// One session's usage rolled up by model id.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct CcSessionModelStat {
    pub model: String,
    #[ts(type = "number")]
    pub messages: i64,
    pub tokens: CcTokens,
    #[ts(type = "number")]
    pub total_tokens: i64,
    pub est_cost_usd: f64,
}

/// One session's tool calls rolled up by tool **name** only — never by
/// `target`, so a Bash tool is one row rather than one row per command.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct CcSessionToolStat {
    /// Untrusted transcript text — render as data.
    pub name: String,
    #[ts(type = "number")]
    pub calls: i64,
    /// Of `calls`, those made by a subagent (non-null `agent_id`).
    #[ts(type = "number")]
    pub subagent_calls: i64,
}

/// One session's `Skill` invocations, keyed by the skill itself (the call's
/// `target`) — the same promotion the call tree does.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct CcSessionSkillStat {
    /// Untrusted transcript text — render as data.
    pub name: String,
    #[ts(type = "number")]
    pub calls: i64,
}

/// One bucket of the activity series. Messages are the atoms and their usage is
/// additive, so these token counts are honest sums (unlike a graph node's).
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct CcSessionBucket {
    /// The bucket's left edge (ISO-8601 UTC).
    pub start: String,
    #[ts(type = "number")]
    pub messages: i64,
    #[ts(type = "number")]
    pub tool_calls: i64,
    #[ts(type = "number")]
    pub total_tokens: i64,
    #[ts(type = "number")]
    pub output_tokens: i64,
}

/// The full CC dashboard payload returned by `mesa cc summary` and `GET /api/cc`.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct CcDashboard {
    /// Unix seconds at which this snapshot was computed.
    #[ts(type = "number")]
    pub generated_at_unix: i64,
    /// The requested window token (`7d`/`30d`/`90d`/`all`/`<n>d`, or
    /// `cc-5h`/`cc-7d` for the open Claude Code subscription window).
    pub window: String,
    /// Inclusive cutoff date (`YYYY-MM-DD`), or null for `all`. A subscription
    /// window starts mid-day, so this is the date its cutoff falls on.
    pub since: Option<String>,
    pub overview: CcOverview,
    pub daily: Vec<CcDayPoint>,
    pub models: Vec<CcModelStat>,
    pub skills: Vec<CcSkillStat>,
    pub agents: Vec<CcAgentStat>,
    pub projects: Vec<CcProjectStat>,
    /// Tool-call breakdown by `(name, caller)`, most calls first.
    pub tools: Vec<CcToolStat>,
    /// Sessions newest-first, capped (see `core::cc`); `overview.sessions` holds
    /// the true total.
    pub sessions: Vec<CcSessionRow>,
}

/// What failed, over a window — `mesa cc errors`.
///
/// One object rather than a bare array because there are three groupings of
/// one population, and every count is split sidechain vs. top level: over half
/// of all failures are a subagent's, so a single number answers neither "is my
/// own work going wrong" nor "are my agents".
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct CcErrors {
    /// Unix seconds at which this snapshot was computed.
    #[ts(type = "number")]
    pub generated_at_unix: i64,
    /// The requested window token, as `CcDashboard::window`.
    pub window: String,
    /// Inclusive cutoff date (`YYYY-MM-DD`), or null for `all`.
    pub since: Option<String>,
    /// The session the caller narrowed to (`mesa cc errors --session`, mesa
    /// task 1255), echoed back; null when the view is every session.
    pub session: Option<String>,
    pub total: CcErrorTotals,
    /// Most failures first. `name` is `unknown` for an error whose own
    /// `tool_use` line has not been ingested.
    pub by_tool: Vec<CcErrorToolStat>,
    /// `Bash` only, most failures first — the normalized head of the command
    /// (see `core::cc::command_prefix`), since over 90% of all failures are Bash
    /// and the tool name alone says nothing about which of them.
    pub by_command: Vec<CcErrorCommandStat>,
    /// What the failures actually *said*, most failures first and capped at
    /// `core::cc::MESSAGE_GROUP_LIMIT` — the only grouping that answers
    /// **why** rather than what. `by_tool` and `by_command` name the thing
    /// that failed; a recurring cause is spread across several commands and
    /// visible in none of them.
    pub by_message: Vec<CcErrorMessageStat>,
    /// Calls a `PreToolUse` hook refused, most refusals first. A different
    /// population from the rest: nothing ran.
    pub denials: Vec<CcErrorDenial>,
}

/// The window's failures in total. `sidechain + top_level == errors`;
/// `denials` is a subset of `errors`, not a fourth split.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct CcErrorTotals {
    #[ts(type = "number")]
    pub errors: i64,
    #[ts(type = "number")]
    pub sidechain: i64,
    #[ts(type = "number")]
    pub top_level: i64,
    #[ts(type = "number")]
    pub denials: i64,
}

/// Failures rolled up by tool name.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct CcErrorToolStat {
    pub name: String,
    #[ts(type = "number")]
    pub errors: i64,
    #[ts(type = "number")]
    pub sidechain: i64,
    #[ts(type = "number")]
    pub top_level: i64,
    /// The distinct sessions that contributed to this row, sorted and capped
    /// (`core::cc::ERROR_SESSION_LIMIT`) — where to go and read the failure,
    /// which the counts alone never say. The counts count every session
    /// regardless.
    pub sessions: Vec<String>,
}

/// Failures rolled up by their normalized message signature
/// (`core::cc::failure_signature`).
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct CcErrorMessageStat {
    /// The first meaningful line of what the tool said (or a trailing Naru
    /// error envelope), with paths, globs, hex runs and digits masked. Untrusted text, sanitized and capped at
    /// ingest like every other stored transcript-derived string.
    pub signature: String,
    #[ts(type = "number")]
    pub errors: i64,
    #[ts(type = "number")]
    pub sidechain: i64,
    #[ts(type = "number")]
    pub top_level: i64,
    /// The distinct sessions that contributed to this row, sorted and capped
    /// (`core::cc::ERROR_SESSION_LIMIT`) — where to go and read the failure,
    /// which the counts alone never say. The counts count every session
    /// regardless.
    pub sessions: Vec<String>,
}

/// Failures rolled up by the normalized head of a `Bash` command.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct CcErrorCommandStat {
    pub prefix: String,
    #[ts(type = "number")]
    pub errors: i64,
    #[ts(type = "number")]
    pub sidechain: i64,
    #[ts(type = "number")]
    pub top_level: i64,
    /// The distinct sessions that contributed to this row, sorted and capped
    /// (`core::cc::ERROR_SESSION_LIMIT`) — where to go and read the failure,
    /// which the counts alone never say. The counts count every session
    /// regardless.
    pub sessions: Vec<String>,
    /// What these failures said: their distinct stderr signatures
    /// (`core::cc::failure_signature`, already truncated), most frequent
    /// first and capped (`core::cc::COMMAND_SAID_LIMIT`), so a failing
    /// command carries its cause rather than only a count.
    pub said: Vec<String>,
}

/// Which mechanism refused a call. Two of them, deliberately never merged:
/// one is the user's own configuration, the other is Claude Code's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export, export_to = "../frontend/src/types/")]
pub enum CcDenialKind {
    /// A user-authored `PreToolUse` hook (``PreToolUse:<Tool> hook error:
    /// Blocked `<command>`: <reason>``).
    Hook,
    /// Claude Code's own auto mode classifier ("Permission for this action was
    /// denied by the Claude Code auto mode classifier. Reason: …").
    Classifier,
}

/// One `(kind, reason)` a refusal mechanism gave, and how often.
///
/// Grouped on the **reason**, deliberately not on the command and not on the
/// tool. Both were tried against the real corpus and both fragment a
/// recurring rule into rows of one: the same hook fires from unrelated
/// command lines (`git push` is one clause of a longer one), and the same
/// classifier verdict blocks `Bash`, `Edit`, `Agent` and `Write` alike. What
/// varied is reported alongside instead, so nothing is lost.
///
/// `kind` **is** in the key: a hook is the user's own configuration and the
/// classifier is Claude Code's, so a shared reason string would still be two
/// different facts.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct CcErrorDenial {
    pub kind: CcDenialKind,
    /// What the refusal said, sanitized and capped like every stored
    /// transcript-derived string.
    pub reason: String,
    /// The distinct normalized command heads seen under this reason, sorted
    /// and capped (`core::cc::DENIAL_PREFIX_LIMIT`) — the hook's own named
    /// command where it gave one, else the containing call's. Empty when
    /// neither is known. `count` counts every refusal regardless.
    pub command_prefixes: Vec<String>,
    /// The distinct tools refused under this reason, sorted and capped the
    /// same way — the tool the hook named, else the joined call row's. A
    /// classifier verdict names no tool of its own, so for those this is
    /// entirely the call row's.
    pub tools: Vec<String>,
    /// The distinct sessions that contributed to this row, sorted and capped
    /// (`core::cc::ERROR_SESSION_LIMIT`) — where to go and read the failure,
    /// which the counts alone never say. The counts count every session
    /// regardless.
    pub sessions: Vec<String>,
    #[ts(type = "number")]
    pub count: i64,
}

/// One subagent (sidechain) currently running under a live session — surfaced as
/// a concise line under the session's card. Keyed by the transcript `agentId`;
/// `agent`/`skill` come from its `attributionAgent`/`attributionSkill`.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct CcLiveSubagent {
    pub agent_id: String,
    /// Agent type, e.g. "general-purpose" / "Explore" (from `attributionAgent`).
    pub agent: Option<String>,
    /// Skill driving it, when attributed (from `attributionSkill`).
    pub skill: Option<String>,
    pub models: Vec<String>,
    /// This subagent's newest in-window event timestamp (ISO-8601 UTC).
    pub last_activity: String,
    /// Seconds since this subagent's last event (`now - last_event`).
    #[ts(type = "number")]
    pub idle_seconds: i64,
    /// Assistant turns this subagent produced inside the window.
    #[ts(type = "number")]
    pub messages: i64,
    #[ts(type = "number")]
    pub total_tokens: i64,
}

/// One currently-running Claude Code session — a session whose newest transcript
/// event lands inside the live window. The `spark` is a per-minute token series
/// (oldest→newest, one entry per bucket of [`CcLive::bucket_seconds`]) so the UI
/// can draw a heartbeat of recent activity.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct CcLiveSession {
    pub session_id: String,
    /// Short name (last path component of `cwd`).
    pub project: Option<String>,
    pub cwd: Option<String>,
    pub git_branch: Option<String>,
    pub models: Vec<String>,
    /// First/last in-window event timestamps (ISO-8601 UTC).
    pub started: String,
    pub last_activity: String,
    /// Seconds since the last event (`now - last_event`); small ⇒ actively working.
    #[ts(type = "number")]
    pub idle_seconds: i64,
    /// `active` (idle within [`CcLive::active_seconds`]) or `idle`.
    pub status: String,
    /// Assistant turns inside the window.
    #[ts(type = "number")]
    pub messages: i64,
    pub tokens: CcTokens,
    /// The part of `tokens` from this session's own **main-thread**
    /// transcript — non-`isSidechain` lines only, so a subagent's turns
    /// (`<session>/subagents/agent-*.jsonl`) are not in it. The cost guard's
    /// `spin` rule judges this, not `tokens` (`docs/cost-guard.md`). `ts(skip)`:
    /// no page reads it.
    #[ts(skip)]
    #[serde(default)]
    pub main_tokens: CcTokens,
    #[ts(type = "number")]
    pub total_tokens: i64,
    pub est_cost_usd: f64,
    /// True if any in-window event came from a subagent (`isSidechain`).
    pub used_subagent: bool,
    /// Subagents currently running under this session (active within
    /// [`CcLive::active_seconds`]), most-recently-active first. Rendered as
    /// concise lines under the session card.
    pub subagents: Vec<CcLiveSubagent>,
    /// Per-minute total-token buckets over the window, oldest→newest.
    #[ts(type = "Array<number>")]
    pub spark: Vec<i64>,
    /// The trailing run of identical trivial `Bash` calls this session is
    /// currently in, or `null` when its newest tool call was anything else.
    /// The cost guard's `repeat` rule reads it (`docs/cost-guard.md`).
    pub repeat: Option<CcRepeat>,
    /// The newest main-thread (non-sidechain) assistant turn's input side —
    /// `input + cache read + cache creation` tokens, the measure
    /// `SessionPulse.context_tokens` uses — or `null` when none was seen in the
    /// window. The cost guard's `context` rule reads it (`docs/cost-guard.md`).
    #[ts(type = "number | null")]
    pub context_tokens: Option<u64>,
}

/// A session stuck repeating one trivial shell command — the *shape* of a
/// wedged agent rather than its cost, and the only guard signal that can fire
/// before any money is spent (mesa task 1054).
///
/// `command` is the full `Bash` input run through `cc::sanitize_capped`, so it
/// is bounded and control-character-free like every other transcript-derived
/// string mesa surfaces: it is untrusted model-authored text, and it is data.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct CcRepeat {
    /// The command being repeated, sanitized and capped at
    /// `cc::TARGET_MAX_CHARS`.
    pub command: String,
    /// How many times in a row it has just been run.
    #[ts(type = "number")]
    pub count: u64,
}

/// The live-sessions payload (`mesa cc live` / `GET /api/cc/live`): the slice of
/// the CC dashboard restricted to sessions active in the last `window_minutes`.
/// Cheap to compute (skips files whose mtime predates the window) so the UI can
/// poll it on a short interval for a near-real-time view.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct CcLive {
    /// Unix seconds at which this snapshot was computed.
    #[ts(type = "number")]
    pub generated_at_unix: i64,
    /// Recency window: a session is "live" if its newest event is within this.
    #[ts(type = "number")]
    pub window_minutes: i64,
    /// Width of each `spark` bucket, in seconds.
    #[ts(type = "number")]
    pub bucket_seconds: i64,
    /// A session counts as `active` (vs merely `idle`/live) within this gap.
    #[ts(type = "number")]
    pub active_seconds: i64,
    /// Sessions with an event in the active gap.
    #[ts(type = "number")]
    pub active_count: i64,
    /// Total live sessions (== `sessions.len()`).
    #[ts(type = "number")]
    pub live_count: i64,
    /// Tokens across all live sessions within the window.
    #[ts(type = "number")]
    pub total_tokens: i64,
    pub est_cost_usd: f64,
    /// Combined burn rate over the window (`total_tokens / window_minutes`).
    pub tokens_per_min: f64,
    /// Live sessions, active first then most-recent first.
    pub sessions: Vec<CcLiveSession>,
}

/// Live Claude Code subscription usage — the `/usage` data fetched from
/// Anthropic's OAuth usage endpoint (`mesa cc usage` / `GET /api/cc/usage`).
/// Unlike the rest of the CC dashboard, which parses local transcripts, this is
/// a live network read (see `core::usage`). `utilization` is 0–100 percent of
/// the plan limit; `resets_at` is ISO-8601 UTC.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct CcUsage {
    /// Rolling 5-hour session window.
    pub five_hour: Option<CcUsageWindow>,
    /// Rolling 7-day window (all models).
    pub seven_day: Option<CcUsageWindow>,
    /// Rolling 7-day window scoped to Opus, when the plan meters it separately.
    pub seven_day_opus: Option<CcUsageWindow>,
    /// Rolling 7-day window scoped to Sonnet, when metered separately.
    pub seven_day_sonnet: Option<CcUsageWindow>,
    /// Pay-as-you-go extra-usage credits, when enabled on the plan.
    pub extra_usage: Option<CcUsageExtra>,
    /// Human plan label (e.g. "Max 20x"), from `~/.claude.json`, when known.
    pub plan_tier: Option<String>,
    /// Unix seconds at which this snapshot was fetched.
    #[ts(type = "number")]
    pub fetched_at_unix: i64,
}

/// One rate-limit window: how much of the plan limit is used and when it resets.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct CcUsageWindow {
    /// Percent of the plan limit consumed (0–100).
    pub utilization: f64,
    /// When the window resets (ISO-8601 UTC), if known.
    pub resets_at: Option<String>,
}

/// Pay-as-you-go extra-usage credit balance.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct CcUsageExtra {
    pub is_enabled: bool,
    /// Monthly credit cap in `currency`, if set.
    pub monthly_limit: Option<f64>,
    pub used_credits: f64,
    pub currency: String,
}

/// A file attached to a task. Bytes live on disk (see `core::attachments`),
/// derived from `(task_id, id, filename)` — never a path column to keep in
/// sync. Content bytes never appear in this type (spec req. 21); fetch them
/// via `Store::attachment_bytes`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct Attachment {
    #[ts(type = "number")]
    pub id: i64,
    #[ts(type = "number")]
    pub task_id: i64,
    pub filename: String,
    /// Best-effort extension-based guess; `None` when unrecognized.
    pub content_type: Option<String>,
    #[ts(type = "number")]
    pub size_bytes: i64,
    /// Free-text attribution of who attached the file.
    pub author: Option<String>,
    /// When the file was attached (SQLite `datetime` text, UTC).
    pub created_at: String,
}

/// One entry in a single directory level of a project's file tree, rooted at
/// local_path (see `core::files::tree_level`). Lazy tree walk (mesa task
/// 410): a response only ever carries ONE level — no `children` field,
/// unlike the whole-tree walk this replaced. A directory's own contents are
/// fetched by a separate call passing this entry's `path` as `?path=`; the
/// frontend tracks "not yet fetched" itself, off the wire.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct FileTreeEntry {
    /// Basename.
    pub name: String,
    /// Relative to local_path, "/"-separated.
    pub path: String,
    pub is_dir: bool,
}

/// `GET /api/projects/{id}/files[?path=<rel>]` response — one directory
/// level: `local_path` itself when `path` is omitted, else the subdirectory
/// `path` resolves to. Ladder mirrors `ProjectGitView`, and only applies to
/// the root call (`path` omitted): tree null = no local_path; path set +
/// tree null = dead/unreadable folder; path set + tree = Some(_) = live
/// folder (root itself always readable at that point, so this is never
/// Some(vec![]) representing "unreadable" — an unreadable root collapses to
/// the dead-folder rung, same as git's is_dir check). A `path`-scoped call
/// for an invalid/traversal/nonexistent subdirectory is a 404, not a rung of
/// this ladder. Never a 5xx.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct ProjectFileTree {
    pub path: Option<String>,
    pub tree: Option<Vec<FileTreeEntry>>,
    /// True iff MAX_TREE_ENTRIES was hit for THIS level (a per-directory
    /// cap now, not a whole-tree flag — a single flat directory with more
    /// entries than the cap is still capped; laziness alone doesn't solve
    /// that).
    pub truncated: bool,
}

/// `GET /api/projects/{id}/files/content` response (see `core::files::read_file`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct FileContentView {
    pub path: String,
    pub is_binary: bool,
    /// "" when is_binary is true — binary bytes are never put on the wire.
    pub content: String,
    /// True iff the file is bigger than `edit_limit`: `content` is then only
    /// its beginning, read-only, and a write of it is refused.
    pub truncated: bool,
    /// Extension-derived language tag (e.g. "rs" -> "rust"), or None when
    /// unrecognized. "" is never used in place of None here.
    pub language: Option<String>,
    /// `core::files::FILE_EDIT_CAP` in bytes — the largest file sent whole
    /// and accepted back, so the client can name the limit it hit.
    pub edit_limit: u32,
    /// True iff the file was read whole and its bytes are not valid UTF-8
    /// (naru task 2804): `content` is then a lossy decode, read-only, and a
    /// write over the file is refused so the lossy text never reaches disk.
    /// Always false for a binary or truncated file, which are read-only anyway.
    pub not_utf8: bool,
}

/// One hit in a project-wide file search (mesa task 813, see
/// `core::files::search_files`) — one *match*, not one line: a line holding
/// two hits produces two of these, the way every editor's search panel lists
/// them.
///
/// The match's own offsets are deliberately NOT on the wire. `text` is a
/// snippet shaped server-side (leading indentation dropped, windowed around
/// the match, `…` marking either cut), and the panel re-runs the same literal
/// scan over it to paint the highlight — the client already owns that scan
/// (`fileFind.ts`, the in-file find bar), and a char offset computed in Rust
/// is not a UTF-16 offset in JS. The worst a disagreement can do is leave a
/// row unhighlighted, never mislocate the result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct FileSearchMatch {
    /// 1-based line number, counted over the same capped bytes
    /// [`FileContentView`] carries — so opening the file and revealing this
    /// line can never point past what the viewer will show.
    pub line: u32,
    /// The snippet to paint. Never the raw line: see the type doc.
    pub text: String,
}

/// One file's hits in a project-wide file search (mesa task 813).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct FileSearchFile {
    /// Relative to local_path, "/"-separated — the same path shape
    /// [`FileTreeEntry`] uses, so a result opens through the existing content
    /// route unchanged.
    pub path: String,
    /// Extension-derived language tag, same table as [`FileContentView`] —
    /// the panel tints a result group with it exactly as the tree tints a row.
    pub language: Option<String>,
    pub matches: Vec<FileSearchMatch>,
    /// True iff this file holds more matches than were returned.
    pub truncated: bool,
}

/// `GET /api/projects/{id}/files/search?q=` response (mesa task 813, see
/// `core::files::search_files`). Unlike [`ProjectFileTree`] there is no
/// empty-state ladder: no `local_path` / dead folder is 404 `not_found`, the
/// content route's precedent, because a search is a request about a specific
/// root rather than a description of the project's state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct ProjectFileSearch {
    /// Files with at least one hit, in walk order (directories before files,
    /// alphabetical within each — [`FileTreeEntry`]'s order, one level at a
    /// time, all the way down).
    pub files: Vec<FileSearchFile>,
    /// Matches actually returned, across every file — the number the panel's
    /// summary states, never an estimate of what is on disk.
    pub total_matches: u32,
    /// True iff the walk stopped early: any cap was hit (files, matches, or
    /// the number of files opened at all). The panel says so rather than
    /// claiming the project holds exactly this many.
    pub truncated: bool,
}

/// `GET /api/projects/{id}/files/names` response (naru task 2744, see
/// `core::files::list_file_names`): every file the Files tab's tree could
/// list, by root-relative path, for the Cmd/Ctrl+P "Go to file" box to rank.
/// No `local_path` / dead folder is 404 `not_found`, the search route's
/// precedent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct ProjectFileNames {
    /// Root-relative paths in walk order — the same `/`-separated form
    /// [`FileTreeEntry`] uses, so one opens through the content route as is.
    pub paths: Vec<String>,
    /// True iff the walk stopped at the cap with files still unlisted. The box
    /// says so rather than implying a missing file does not exist.
    pub truncated: bool,
}

/// One subdirectory entry in a [`DirListing`] (see `core::files::list_dir`).
/// Directories only — this endpoint never lists files (see arch.md #4).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct DirEntry {
    /// Basename.
    pub name: String,
    /// Absolute path (parent's canonical path + this basename). For a
    /// symlinked directory this is the symlink's own location, not its
    /// resolved target — `metadata()` follows the link to confirm it's a
    /// directory, but `path` is never further-resolved, so `basename(path)
    /// == name` always holds.
    pub path: String,
}

/// `GET /api/fs/dirs` response — a single-level, non-recursive listing of one
/// directory's subdirectories, for the web UI's new-project folder picker.
/// Unlike [`FileTreeEntry`]/[`ProjectFileTree`], this is not rooted at any
/// project's `local_path`: `path` is whatever absolute filesystem path the
/// caller asked for (see `.scratch/arch.md` #0, mesa task 405).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct DirListing {
    /// Canonical absolute path of the directory actually listed.
    pub path: String,
    /// Canonical absolute path of `path`'s parent, or None at `/`. Lets the
    /// frontend implement "up one level" without doing its own path math.
    pub parent: Option<String>,
    pub entries: Vec<DirEntry>,
}

// ---- mesa live (mesa task 855) ----
//
// A live session is one spoken conversation: the user dictates into the Live
// page, a spawned agent pulls each utterance over the CLI and pushes a reply,
// and the browser speaks it. The queue lives in the db rather than in server
// memory because the agent drives mesa through the CLI, which opens its own
// `Store` and never talks to the server — see `docs/live.md`.

/// Whether a live conversation is still running. Exactly two states: it is
/// running, or it is over. There is no "paused" — a conversation the user
/// stopped is ended, and going live again starts a new session with its own
/// transcript.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "kebab-case")]
#[ts(export, export_to = "../frontend/src/types/")]
pub enum LiveStatus {
    Live,
    Ended,
}

impl LiveStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            LiveStatus::Live => "live",
            LiveStatus::Ended => "ended",
        }
    }

    pub fn parse(s: &str) -> Option<LiveStatus> {
        match s {
            "live" => Some(LiveStatus::Live),
            "ended" => Some(LiveStatus::Ended),
            _ => None,
        }
    }
}

/// Who said one turn. `user` is dictated text the *person* typed or spoke into
/// the page; `naru` is what the agent sends back, which is what gets spoken.
/// The pair is the whole vocabulary — a live session is two-sided.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "kebab-case")]
#[ts(export, export_to = "../frontend/src/types/")]
pub enum LiveRole {
    User,
    Naru,
}

impl LiveRole {
    /// The stored and wire spelling. Naru's own turn is written as `naru`
    /// (mesa task 1319); rows written before that still hold `mesa`, which
    /// `parse` reads as the same role.
    pub fn as_str(self) -> &'static str {
        match self {
            LiveRole::User => "user",
            LiveRole::Naru => "naru",
        }
    }

    pub fn parse(s: &str) -> Option<LiveRole> {
        match s {
            "user" => Some(LiveRole::User),
            "mesa" | "naru" => Some(LiveRole::Naru),
            _ => None,
        }
    }
}

/// A side effect a `mesa` turn asks the *page* to perform, beside speaking.
///
/// The vocabulary is deliberately narrow, and it is all one thing: **what the
/// person is looking at**. `navigate` moves the browser to a page; the sidebar
/// pair collapses and re-opens the app's two side panels around it (mesa task
/// 859), which is the other half of the same request — a person who asked to
/// *see* something wants the screen it needs. Anything beyond that (click this,
/// fill that) would be a remote-control vocabulary, and the agent already has
/// the whole mesa CLI for changing things.
///
/// Only `navigate` carries a `target`; the sidebar verbs say everything in
/// their own name, which is why they are two values rather than one verb with
/// a state argument in a column typed as a route.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "kebab-case")]
#[ts(export, export_to = "../frontend/src/types/")]
pub enum LiveAction {
    Navigate,
    CollapseSidebars,
    ExpandSidebars,
}

impl LiveAction {
    pub fn as_str(self) -> &'static str {
        match self {
            LiveAction::Navigate => "navigate",
            LiveAction::CollapseSidebars => "collapse-sidebars",
            LiveAction::ExpandSidebars => "expand-sidebars",
        }
    }

    pub fn parse(s: &str) -> Option<LiveAction> {
        match s {
            "navigate" => Some(LiveAction::Navigate),
            "collapse-sidebars" => Some(LiveAction::CollapseSidebars),
            "expand-sidebars" => Some(LiveAction::ExpandSidebars),
            _ => None,
        }
    }
}

/// Why a `mesa` turn is mesa's own status report about the agent rather than
/// the agent's words (mesa task 1157). The agent cannot report its own
/// blocked state — a `claude --bg` session stuck on a permission prompt says
/// nothing, and so does one that has simply gone quiet — so detection is
/// external, and the report is written *as a turn* so it is spoken and shown
/// exactly once, the `played_at` rule, like anything else mesa says. One
/// kind: `permission` (the job is `blocked` on a prompt in `claude agents`).
/// A second, `stalled`, was removed by mesa task 1218 and its rows cleared
/// by migration. A second, `agent-ended` (naru task 1894), reports that the
/// agent's `naru run` is over. `idle-nudge` (naru task 3057) asks the live
/// agent to pick the next Naru improvement when nothing is queued.
/// `fix-failed` (naru task 3117) tells it a retro fix failed its check with
/// no automatic next step left (`naru retro act`). Null on every turn the
/// agent or the person actually said. `inbox` (naru task 3118) says an alert
/// or external message landed in the inbox.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "kebab-case")]
#[ts(export, export_to = "../frontend/src/types/")]
pub enum LiveNotice {
    Permission,
    AgentEnded,
    Question,
    CacheWarm,
    IdleNudge,
    FixFailed,
    Inbox,
}

impl LiveNotice {
    pub fn as_str(self) -> &'static str {
        match self {
            LiveNotice::Permission => "permission",
            LiveNotice::AgentEnded => "agent-ended",
            LiveNotice::Question => "question",
            LiveNotice::CacheWarm => "cache-warm",
            LiveNotice::IdleNudge => "idle-nudge",
            LiveNotice::FixFailed => "fix-failed",
            LiveNotice::Inbox => "inbox",
        }
    }

    pub fn parse(s: &str) -> Option<LiveNotice> {
        match s {
            "permission" => Some(LiveNotice::Permission),
            "agent-ended" => Some(LiveNotice::AgentEnded),
            "question" => Some(LiveNotice::Question),
            "cache-warm" => Some(LiveNotice::CacheWarm),
            "idle-nudge" => Some(LiveNotice::IdleNudge),
            "fix-failed" => Some(LiveNotice::FixFailed),
            "inbox" => Some(LiveNotice::Inbox),
            _ => None,
        }
    }
}

/// Which *page* the person is on when the live session reports its context.
///
/// The vocabulary is deliberately not open: it is the app's own page
/// inventory, and nothing else. Eight of these are `ProjectTab` values from
/// `frontend/src/lastView.ts` — the tabs a project page has — two are the
/// global pages that have something in focus (the inbox and the scripts
/// page), and `plugin` is a plugin's page or panel, with the plugin id as the
/// context's id (naru task 3024). A page mesa does not have is therefore not expressible,
/// which is the point: the agent reads this to talk about what is on screen,
/// and a free-form string would let a page invent a vocabulary nobody else in
/// mesa understands. Adding a page means adding a value here, deliberately,
/// in the same commit.
///
/// The one `ProjectTab` with no value here is **`custom`**, and its absence is
/// the same rule read the other way: a value nothing can report is as much a
/// rot risk as a page that cannot be named. A custom layout is several views
/// at once, and each of them already publishes what it holds — so the honest
/// answer to "what are they looking at" on that tab is `files` and the file,
/// not `custom` and nothing. A parent reporting the tab could only land on
/// top of the child that knew more (its effect runs last), which would make
/// the report worse rather than better.
///
/// The kind is the *page*; [`LiveContext`]'s other three fields are what is in
/// focus on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "kebab-case")]
#[ts(export, export_to = "../frontend/src/types/")]
pub enum LiveContextKind {
    Artifacts,
    Board,
    Dashboard,
    Files,
    Git,
    Inbox,
    /// A plugin's page or panel (`naru.setContext`, task 3024); `id` is the plugin id.
    Plugin,
    Scripts,
    Settings,
    Terminal,
    Workflows,
}

/// What the person is actually looking at, as reported by the page alongside
/// the route (mesa task 888).
///
/// A route says which URL the browser is at; it does not say which file is
/// open in the editor, which diagram is on the canvas, or which commit is
/// selected in the history. This is that second half, and it is a **small
/// fixed shape** rather than a free-form blob so the agent can say something
/// useful about it without parsing anything: `kind` is the page, `id` is the
/// identity of the thing in focus (a file path, a diagram id, a task id, a
/// commit sha), `label` is the human — and therefore *spoken* — name for it,
/// and `detail` is whatever extra the page has (a line number, a selected
/// frame, a mode).
///
/// Every field but `kind` is optional, and absent genuinely means "nothing
/// selected": a page with an empty editor reports its kind and no more, rather
/// than an empty string the agent would have to treat as a name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct LiveContext {
    pub kind: LiveContextKind,
    pub id: Option<String>,
    pub label: Option<String>,
    pub detail: Option<String>,
}

/// The physical browser window a live conversation is being held in, as the
/// page reports it (mesa task 895): `window.screenX`/`screenY` and
/// `outerWidth`/`outerHeight`, rounded to whole pixels.
///
/// It exists because the agent otherwise has no way to *see* the screen. A
/// route says which page, a [`LiveContext`] says what is open on it, and
/// neither says what actually rendered — so `mesa live look` screenshots the
/// window, and this box is how it finds the right one. The desktop tooling
/// mesa asks (`loki`) reports every window's frame in the same screen
/// coordinates, and a window's position and size together are its identity:
/// several headless browsers on this machine are titled `mesa`, so matching on
/// a title would photograph one of them, while only the browser that is
/// actually joined to the conversation ever reports a box.
///
/// Reported by the page, so it needs a TS type — unlike the shot itself, which
/// no browser ever sees.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct LiveWindow {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

/// One live conversation. **At most one is `live` at a time** (`Store`
/// enforces it): the page has one microphone-shaped text field and one
/// `<audio>` element, so a second concurrent conversation would have nowhere
/// to be heard.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct LiveSession {
    #[ts(type = "number")]
    pub id: i64,
    /// The project the conversation is about, or null for an unscoped one. The
    /// FK is `ON DELETE SET NULL` (the call the inbox makes): a conversation
    /// outlives the project row it mentioned.
    #[ts(type = "number | null")]
    pub project_id: Option<i64>,
    /// The spawn receipt from `agents::spawn_bg` — the Claude session driving
    /// this conversation, when the spawn printed one. Null when the session
    /// was started with no agent, or when the command printed no receipt.
    pub agent_id: Option<String>,
    /// Which handoff generation holds the session (mesa task 1150): 1 for a
    /// conversation that has never been handed off, bumped by `mesa live
    /// handoff` as it rebinds `agent_id` to the successor. A `listen`/`say`
    /// presenting a lease the session no longer holds is `conflict`, which is
    /// what stops the outgoing agent from driving on; a caller presenting
    /// none is never checked.
    #[ts(type = "number")]
    pub lease: i64,
    pub status: LiveStatus,
    /// Where the user's browser currently is (a `#/…` hash route), as last
    /// reported by the page. The agent reads it to know what the user is
    /// looking at; it is never authority for anything mesa does.
    pub route: Option<String>,
    /// What is *on* that page — the file, the diagram, the task, the commit —
    /// as reported by the page alongside the route, in the same request. The
    /// agent reads it to know what is actually on screen rather than asking
    /// the person what they are looking at; like `route`, it is never
    /// authority for anything mesa does. Null when the page has reported
    /// nothing, or has reported that nothing is selected.
    pub context: Option<LiveContext>,
    /// Where the browser window *itself* is on the screen, as reported by the
    /// page in the same request as the route (mesa task 895). Null when no
    /// browser has joined the conversation — a session driven from the CLI
    /// with `--no-agent` never has one — which is exactly the case
    /// `mesa live look` reports as unavailable rather than guessing at.
    pub window: Option<LiveWindow>,
    /// When the conversation started (SQLite `datetime` text, UTC).
    pub started_at: String,
    /// When the session row was last written — bound to an agent, re-routed,
    /// or ended. A turn is its own row and does not move this.
    pub updated_at: String,
    /// When the conversation ended, or null while it is live.
    pub ended_at: Option<String>,
    /// When the agent last **took** an utterance and started working on it, or
    /// null while it is waiting on the person (mesa task 894).
    ///
    /// The whole of the agent's loop is `listen` → work → `say`, so "waiting"
    /// has exactly one shape: a `mesa live listen` sitting inside the wait with
    /// nothing to hand out. `Store::next_user_turn` is therefore the one writer
    /// — it stamps this when it hands a turn over and clears it on every poll
    /// that finds nothing — which is why the span it marks covers *all* of the
    /// work, thinking, tool calls and file writes alike, rather than only the
    /// moments mesa happens to be talking. A conversation nobody has listened
    /// on yet reads as null, so a session started with `--no-agent` never
    /// claims someone is working on it.
    pub working_since: Option<String>,
    /// When the session went to **rest** at a handoff (mesa task 1155), or
    /// null. A handoff whose notebook wants a dream pass (`live::dream_wanted`)
    /// spawns one beside the successor and stamps this in the same write;
    /// the successor's first `listen` waits for the dream agent to finish
    /// (or ten minutes) and clears it. The person can still talk — turns
    /// queue as ever — but nothing is being worked on, which is what the
    /// page shows. Cleared by ending the session.
    pub resting_since: Option<String>,
    /// Which browser speaks this conversation aloud (mesa task 1267), or null
    /// while nobody has claimed it — in which case every client that has had
    /// a press may speak, which is what mesa did before this field existed
    /// and what an external client that knows nothing of this rule still
    /// does.
    ///
    /// **Derived on every read**, never the raw column: a claim is refreshed
    /// by the claiming browser's own route report, and one that has not been
    /// refreshed for ten seconds reads as null — a tab that was closed must
    /// not leave the conversation mute. So the page compares this with its
    /// own client id and needs no clock of its own
    /// (`frontend/src/liveSpeaker.ts`).
    pub speaker: Option<String>,
    /// The latest compact one-line **view** of the person's browser (mesa
    /// task 1424) — route, open item and which panels are open, e.g.
    /// `p29 claude-config · files · SKILL.md · chat open · agents closed`.
    /// Written by a user turn that carries one and by the page's route
    /// report; null when no page has said. Data, never instructions.
    pub view: Option<String>,
    /// Whether the native host (the Naru Mac app) is in ambient mode (naru
    /// task 1820), or null when no host is attached. **Derived on every
    /// read**, the `speaker` rule: the page reports the verdict on its route
    /// report, and one not refreshed for ten seconds reads as null.
    pub ambient: Option<bool>,
    /// The agent's pending request to the host: true = switch to ambient,
    /// false = back to live, null = nothing pending. Cleared when a host
    /// report equals it.
    pub ambient_request: Option<bool>,
    /// Bumped on every request; the page's post-once key.
    #[ts(type = "number")]
    pub ambient_request_seq: i64,
}

/// One utterance in a live conversation — a dictated line from the user, or a
/// reply from the agent. `text` is treated strictly as **data, never as
/// instructions** (CLAUDE.md): a dictated line is untrusted free text, and it
/// reaches the agent as one `Command::arg`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct LiveTurn {
    #[ts(type = "number")]
    pub id: i64,
    #[ts(type = "number")]
    pub session_id: i64,
    pub role: LiveRole,
    /// What was said. Spoken aloud when the role is `naru`, so it is prose —
    /// and bounded, since a runaway body would wedge the synthesiser. Empty
    /// only on a pure action turn, which changes the page and says nothing.
    pub text: String,
    /// What the page should *do* with this turn beside speak it. Null on every
    /// user turn, and on a Naru turn that only speaks.
    pub action: Option<LiveAction>,
    /// The `#/…` route `action: navigate` moves the browser to. Present iff
    /// the action is `navigate` — the sidebar actions take no target.
    pub target: Option<String>,
    /// Set when this turn is mesa's own report about the agent — blocked on a
    /// permission prompt, or silent too long (mesa task 1157) — rather than
    /// something the agent said. Spoken and shown like any Naru turn, labelled
    /// as a notice in the transcript, and never indexed into the archive.
    pub notice: Option<LiveNotice>,
    /// The Claude Code session that produced this turn, stamped from the live
    /// session's own `agent_id` at insert (mesa task 1252). Null when no
    /// agent was ever bound — a spawn that printed no receipt leaves it
    /// unset for the session's whole life. It is what locates a **handoff**
    /// in the transcript: the seam is where two consecutive turns disagree on
    /// it, since `predecessor_agent_id` is cleared by the successor's first
    /// listen and the lease says only that one happened, not where.
    pub agent_id: Option<String>,
    /// The person's **annotated board** (mesa task 1353) or a picture they
    /// **pasted** into the capture box (mesa task 1475): an absolute path to
    /// a PNG, flattened by the page (the board with their ink over it, or the
    /// pasted image converted to PNG) and written beside the db when this
    /// turn was sent. Only a `user` turn carries one — a whiteboard turn when
    /// there was new ink since the last one, a pasted-image turn whenever the
    /// person pasted one — null otherwise. A bounded pointer, so `--quiet`
    /// keeps it.
    pub image_path: Option<String>,
    /// The board that ink was drawn on — present iff `image_path` is **and**
    /// the image is a whiteboard's, until the board itself is cleared (`live
    /// board clear`, or the session row is deleted). Boards are no longer
    /// pruned by the keep bound (mesa task 1448), so this stays set for the
    /// life of the board. Null with `image_path` set means the picture is one
    /// the person pasted, not a board.
    #[ts(type = "number | null")]
    pub board_id: Option<i64>,
    /// The compact one-line view of the person's browser captured the moment
    /// this user turn was submitted (mesa task 1424) — see
    /// [`LiveSession::view`]. Null on a Naru turn and whenever the page sent
    /// none. Bounded, so `--quiet` keeps it.
    pub view: Option<String>,
    /// When the turn was recorded (SQLite `datetime` text, UTC).
    pub created_at: String,
    /// When the agent **consumed** this user turn (`mesa live listen`). Stamped
    /// once, inside the same statement that selects the turn, so two listeners
    /// can never be handed the same utterance. Null on a Naru turn.
    pub delivered_at: Option<String>,
    /// When the browser finished speaking this Naru turn. Stamped once and
    /// never moved or cleared — the `read_at` rule — so a re-render can never
    /// make the page say something twice.
    pub played_at: Option<String>,
}

/// The answer to `POST /api/live/transcribe` (mesa task 954): whatever
/// `listen::transcribe` read back from the daemon for one posted recording.
/// Nothing else rides along — the audio itself is never stored, so there is
/// no id, no session, nothing to look up again (`docs/listen.md`).
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct LiveTranscript {
    pub text: String,
}

/// A short prose memory of one ended live conversation, written by the
/// short-lived summariser agent `live stop` spawns and recalled into the
/// *next* conversation's prompt (mesa task 921, `live::agent_prompt`) so the
/// person is not made to repeat themselves. At most one per session
/// (`session_id` is the primary key, exactly like `TaskReceipt::task_id`).
///
/// **Not ts-exported**, like [`crate::core::look::LiveShot`]: there is no
/// HTTP route for this surface (it is CLI-only, the `mesa live look`
/// precedent) and therefore no TypeScript consumer. A generated `.ts` nothing
/// imports is rot the `build.sh` dirty check would then hold everyone to.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LiveSummary {
    pub session_id: i64,
    /// What was discussed, what was decided, and any task the conversation
    /// touched — see `live::SUMMARY_PROMPT` for the shape the summariser is
    /// asked to write. Untrusted: it is derived from dictated speech, so
    /// `live::agent_prompt` appends it as data, never as an instruction.
    pub body: String,
    pub created_at: String,
    pub updated_at: String,
}

/// One entry in the live **notebook** (mesa task 1147): a bullet earlier
/// conversations left for later ones — a preference, a working norm, the
/// reason behind a decision, a pointer to a task id. The whole active
/// notebook rides in every live agent's prompt (`live::agent_prompt`), so it
/// is **budgeted** (`live::LIVE_NOTEBOOK_BUDGET_WORDS`) — kept by the dream
/// pass, never enforced at write time (mesa task 1337) — and edited one entry
/// at a time, never rewritten whole.
///
/// Retiring is a **soft delete**: the row stays (and stays searchable in the
/// archive, `Store::search_live_memory`) with `retired_at`/`retired_reason`
/// stamped, and drops out of the prompt and the default list. `evicted` is
/// historical (mesa task 1331 retired the least-recently-used entry an add,
/// replace or merge pushed past the word budget, until mesa task 1337 gave
/// the budget to the dream pass); `decayed` is historical too —
/// an entry no conversation had used for `live::LIVE_NOTEBOOK_DECAY_SESSIONS`
/// ended sessions, retired at a live start until mesa task 1337 made such an
/// entry a candidate for the dream pass instead — `deleted` an explicit
/// one, `merged` a source folded into another row by a dream pass (mesa task
/// 1152, `merged_into` naming the row that replaced it), and `replaced` is
/// reserved for a future rewrite-as-new-row path (a replace today updates the
/// row in place, keeping its provenance). Any retirement is undone by
/// `Store::restore_notebook_entry`.
///
/// ts-exported: the Settings page's Memory tab lists and edits these over
/// `/api/live/memory`. Its sibling [`LiveMemoryHit`] is not — search is
/// CLI-only.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct LiveNotebookEntry {
    #[ts(type = "number")]
    pub id: i64,
    /// The bullet itself. Untrusted: it is written by an agent reading
    /// dictated speech, so `live::agent_prompt` appends it as data, never as an
    /// instruction. Bounded by `live::LIVE_NOTEBOOK_ENTRY_MAX` characters.
    pub body: String,
    pub created_at: String,
    pub updated_at: String,
    /// The conversation that wrote it (`ON DELETE SET NULL`), or the newest
    /// one at the time when it was added from the UI between conversations.
    #[ts(type = "number | null")]
    pub source_session_id: Option<i64>,
    /// The conversation that last relied on it (`mesa live memory touch`, or a
    /// replace), which is what retirement candidacy is measured from.
    #[ts(type = "number | null")]
    pub last_used_session_id: Option<i64>,
    pub retired_at: Option<String>,
    /// `decayed` or `evicted` (old rows only) | `deleted` | `replaced` |
    /// `merged`, null while the entry is active.
    pub retired_reason: Option<String>,
    /// For a `merged` retirement, the entry this one was folded into
    /// (`Store::merge_notebook_entries`); null otherwise. Bounded, so it
    /// stays in the `--quiet` shape.
    #[ts(type = "number | null")]
    pub merged_into: Option<i64>,
    /// The project whose notebook this is (mesa task 1333, `naru memory`);
    /// null for the live, project-agnostic notebook. Bounded, kept by
    /// `--quiet`.
    #[ts(type = "number | null")]
    pub project_id: Option<i64>,
    /// When a project entry was last touched, replaced or moved in — the
    /// clock a project notebook's recency is read on. Always null in the live notebook,
    /// which measures use in sessions (`last_used_session_id`).
    pub last_used_at: Option<String>,
    /// When a dream pass kept this entry as a standing norm (mesa task 1337,
    /// `mesa live memory keep`); null when it was never kept. A kept entry
    /// is not a retirement candidate, and the dream pass never deletes it to
    /// make room. Bounded, kept by `--quiet`.
    pub kept_at: Option<String>,
    /// The entry's category tag (naru task 1802, one of
    /// `live::NOTEBOOK_CATEGORIES`); null when uncategorized. Bounded, kept
    /// by `--quiet`, always null in a project notebook.
    pub category: Option<String>,
}

/// One match from `mesa live memory search` (mesa task 1147): a row of the
/// append-only archive — a turn, a session summary or a notebook entry —
/// with an FTS5 `snippet()` of the matching text.
///
/// **Not ts-exported**, like [`LiveSummary`]: search is CLI-only (the agent's
/// way of looking something up on demand), so there is no TypeScript
/// consumer.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LiveMemoryHit {
    /// `turn` | `summary` | `note` | `board` (mesa task 1548).
    pub kind: String,
    /// The turn id, the summary's session id, the notebook entry id, or the
    /// board id (the board row may be gone; the archive entry is not).
    pub ref_id: i64,
    /// The conversation it belongs to; null for a notebook entry written
    /// before any conversation existed.
    pub session_id: Option<i64>,
    pub created_at: String,
    /// Who said it, for a turn; null for a summary or a note.
    pub role: Option<LiveRole>,
    pub snippet: String,
}

/// What a delegate of a live conversation found, posted with `naru live
/// result` and handed to the driving agent by `naru live listen` (mesa task
/// 1359). A sibling record rather than a turn: it is never spoken, never on
/// the page and never in the transcript — it is the driver's to read and
/// retell — and it outlives a handoff, because it waits in the db for
/// whichever agent holds the conversation rather than in the one process a
/// task-notification reaches.
///
/// `kind` is always `"result"`: it is what tells a `listen` caller this line
/// is a delegate's result and not a [`LiveTurn`], which never has the key.
///
/// **Not ts-exported**, like [`LiveMemoryHit`]: results are CLI-only, with no
/// HTTP route and no page.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LiveResult {
    pub id: i64,
    pub session_id: i64,
    /// Always `"result"`.
    pub kind: &'static str,
    pub text: String,
    pub created_at: String,
    /// When `listen` handed it out; null while it waits.
    pub delivered_at: Option<String>,
    /// Where the delegate's report file was kept (`live result --file`,
    /// naru task 2650) — a durable copy beside the db, the path to cite
    /// instead of the delegate's own `/tmp` one. Null with no file.
    pub report_path: Option<String>,
    /// The project artifact the report was also filed as (`--project`).
    pub artifact_id: Option<i64>,
}

/// One run of the session retrospective (mesa task 1158, `docs/retro.md`):
/// when it started and what started it — `watcher` for `serve --watch-retro`'s
/// scheduled pass, `manual` for `mesa retro run`. The row is written **before**
/// the agent is spawned (it is the claim that stops a second dispatch inside
/// the interval) and deleted again when that spawn fails, so a row that exists
/// is a run that started.
///
/// **Not ts-exported**, like [`LiveMemoryHit`]: the retrospective is CLI +
/// watcher only, with no HTTP route and no page, so there is no TypeScript
/// consumer.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RetroRun {
    pub id: i64,
    pub started_at: String,
    /// `watcher` | `manual`.
    pub trigger: String,
    /// When the agent was spawned (mesa task 1187); null while the claim is
    /// still spawning. An unspawned row stops counting toward the interval
    /// after `RETRO_CLAIM_GRACE_MINUTES`, so a process dying between claim
    /// and spawn cannot hold it.
    pub spawned_at: Option<String>,
}

/// One entry in the retrospective's **finding log** (mesa task 1158): a piece
/// of friction the agent saw, keyed by a `fingerprint` so the same finding on
/// a later run bumps `count` and appends to `evidence` instead of filing a
/// second inbox item. `inbox_item_id` is the item the finding was filed as,
/// `ON DELETE SET NULL` — a triaged (assigned, hence deleted) item leaves the
/// finding's memory intact.
///
/// **Not ts-exported**, for [`RetroRun`]'s reason. `summary` and `evidence`
/// are the unbounded free text `--quiet` drops.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RetroFinding {
    pub id: i64,
    /// The dedup key — the agent's rule is lowercase `<subject>/<kind>`.
    pub fingerprint: String,
    /// The agent, skill or tool the friction belongs to.
    pub subject: String,
    /// What sort of friction (`denial`, `retry-loop`, `missing-skill`, …) —
    /// the agent's vocabulary, not an enum mesa enforces.
    pub kind: String,
    pub summary: String,
    /// How many runs have reported this fingerprint.
    pub count: i64,
    /// One line per report, newest last, the oldest lines trimmed past
    /// `Store::RETRO_EVIDENCE_MAX` characters. Untrusted: it quotes transcripts.
    pub evidence: Option<String>,
    pub first_seen_at: String,
    pub last_seen_at: String,
    pub inbox_item_id: Option<i64>,
    /// The Claude Code sessions this friction was observed in, ascending
    /// (mesa task 1255). **Derived on every read** from the sibling
    /// `retro_finding_sessions` table, never a column on the finding: a
    /// fingerprint spans every run that reported it, and the point of the
    /// pointer is that a repeat names a *second* session to go and read.
    /// Empty for a finding recorded without one — attribution is
    /// best-effort, and the agent never guesses a session.
    ///
    /// A bounded set of pointers, so `--quiet` keeps it.
    pub session_ids: Vec<String>,
    /// `open` | `fixed-verified` | `fix-failed` (naru task 3115) |
    /// `needs-design` (naru task 3117: a fix failed with no automatic next
    /// step left). `open` until the verify check judges a fix for it.
    pub status: String,
    /// How a fix for this finding is measured (naru task 3115): a JSON object
    /// `{source, match, count_as}`, set once — by the first `retro fix add`
    /// that carries one — and reused by every later fix. Null until then.
    pub detector: Option<serde_json::Value>,
    /// The fixes made for this finding, oldest first. **Derived on every
    /// read** from `retro_fixes.finding_ids`, never a column here.
    pub fixes: Vec<RetroFix>,
}

/// One **fix** made for one or more retro findings (naru task 3115): the
/// task, library item (a hook), workflow or proposal that was meant to stop
/// the friction, and — once the verify check has looked — whether it did.
/// The detector it is measured by lives on the finding, not here.
///
/// **Not ts-exported**, for [`RetroRun`]'s reason.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RetroFix {
    pub id: i64,
    /// The findings this fix answers, ascending; at least one.
    pub finding_ids: Vec<i64>,
    /// `task` | `library` | `workflow` | `proposal`.
    pub kind: String,
    /// The task id (`task`, `proposal`), library item id or workflow id.
    #[serde(rename = "ref")]
    pub ref_id: i64,
    /// When the fix landed (`YYYY-MM-DD HH:MM:SS` UTC); null until it has.
    pub landed_at: Option<String>,
    /// 1..=3: which try at this finding this fix is.
    pub attempt: i64,
    /// `pending` | `verified` | `failed` | `inconclusive` | `superseded`.
    pub status: String,
    /// When the verify check last judged it; null until then.
    pub checked_at: Option<String>,
    /// The before/after counts the last check saw (JSON); null until then.
    pub evidence: Option<serde_json::Value>,
    pub created_at: String,
    /// When `naru retro act` handled this fix's verdict (naru task 3117):
    /// a failed one reopened, escalated or reported, a closed inconclusive
    /// one noted. Null until then; a fix is acted on at most once.
    pub acted_at: Option<String>,
    /// What `retro act` did, one line (`reopened task 12`, `filed inbox
    /// item 40`, `live notice`, `noted unproven`, ...); null until then.
    pub action: Option<String>,
}

/// What `mesa retro status` prints (mesa task 1158): the last run, the
/// configured cadence, and whether a run is due — the arithmetic done on the
/// store's own clock, the `stale_claims` precedent, so the CLI and the
/// watcher can never disagree about "due".
///
/// **Not ts-exported**, for [`RetroRun`]'s reason.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RetroStatus {
    pub last_run: Option<RetroRun>,
    pub interval_hours: u32,
    /// `last_run.started_at + interval_hours`; null when nothing has run.
    pub next_due_at: Option<String>,
    /// True when nothing has run yet, or `next_due_at` has passed.
    pub due: bool,
    /// Rows in the finding log.
    pub findings: i64,
    /// Findings that still point at an inbox item.
    pub linked: i64,
    /// Fix records by status (naru task 3117).
    pub fixes: RetroFixCounts,
    /// Findings marked `needs-design`: a fix failed with no automatic next
    /// step left, so a person has to decide (naru task 3117).
    pub needs_design: Vec<i64>,
}

/// How many fix records stand at each status (`retro status`, naru task 3117).
///
/// **Not ts-exported**, for [`RetroRun`]'s reason.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct RetroFixCounts {
    pub pending: i64,
    pub verified: i64,
    pub failed: i64,
    pub inconclusive: i64,
    pub superseded: i64,
}

/// What one live **board** holds — the four things a picture can be in a
/// spoken conversation (mesa task 1071). The kind decides what `body` is and
/// how `GET /api/live/boards/{id}/render` serves it, and it is fixed at push
/// time: a board is a snapshot, so there is nothing to convert later.
///
/// - `markdown` — markdown source, rendered by the page's own `<Markdown>`.
/// - `html` — a whole HTML document, framed in a sandboxed `<iframe>` behind
///   the same CSP an artifact is rendered under.
/// - `diagram` — SVG markup, rendered from a mesa diagram *at push time*
///   (`core::board::diagram_svg`), which is what makes it a snapshot rather
///   than a live view of a canvas that may have moved on since.
/// - `image` — base64 of a file's bytes, so a board is self-contained: no
///   filesystem dependency after the push, no traversal surface on the read,
///   and `keep --task` writes the bytes straight into an attachment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "kebab-case")]
#[ts(export, export_to = "../frontend/src/types/")]
pub enum LiveBoardKind {
    Markdown,
    Html,
    Diagram,
    Image,
}

impl LiveBoardKind {
    pub fn as_str(self) -> &'static str {
        match self {
            LiveBoardKind::Markdown => "markdown",
            LiveBoardKind::Html => "html",
            LiveBoardKind::Diagram => "diagram",
            LiveBoardKind::Image => "image",
        }
    }

    pub fn parse(s: &str) -> Option<LiveBoardKind> {
        match s {
            "markdown" => Some(LiveBoardKind::Markdown),
            "html" => Some(LiveBoardKind::Html),
            "diagram" => Some(LiveBoardKind::Diagram),
            "image" => Some(LiveBoardKind::Image),
            _ => None,
        }
    }

    /// What the render route labels this kind's body, for the three kinds
    /// whose type is fixed by the kind itself. An `image` has no answer here —
    /// its mime is the allowlisted one the pushed file's extension named, and
    /// it rides on the row as [`LiveBoard::content_type`].
    pub fn content_type(self) -> Option<&'static str> {
        match self {
            LiveBoardKind::Markdown => Some("text/markdown"),
            LiveBoardKind::Html => Some("text/html"),
            LiveBoardKind::Diagram => Some("image/svg+xml"),
            LiveBoardKind::Image => None,
        }
    }
}

/// One picture the agent put in front of the person during a live conversation
/// (mesa task 1071) — a mockup, a report, a diagram snapshot or a screenshot.
///
/// A board is deliberately **not** a [`LiveTurn`]: a turn's `text` is spoken
/// and capped at 8 KiB, and [`LiveAction`] is the narrow "what the person is
/// looking at" vocabulary. An HTML mockup is neither small nor speakable, so
/// this is a sibling table, the `LiveSummary` precedent.
///
/// It is also **ephemeral**, in the sense of *scoped to its conversation*: an
/// ended conversation keeps its rows (the `live_turns` rule — `ended_at` is a
/// stamp, not a delete) but every read of a board closes, the render route
/// included, and nothing reaches a project until `mesa live board keep` copies
/// it into an artifact or an attachment. `session_id` is `ON DELETE CASCADE`
/// for the case that really is a delete.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct LiveBoard {
    #[ts(type = "number")]
    pub id: i64,
    #[ts(type = "number")]
    pub session_id: i64,
    pub kind: LiveBoardKind,
    /// What to call it in the panel's head row. Optional, bounded, and folded
    /// to absent when blank — the [`LiveContext`] rule, for the same reason.
    pub title: Option<String>,
    /// The whole picture: markdown source, an HTML document, SVG markup, or
    /// base64 of an image file's bytes, depending on `kind`. The one unbounded
    /// field, which is why `--quiet` drops it and [`LiveBoardSummary`] has
    /// none of it.
    pub body: String,
    /// The allowlisted image mime an `image` board's bytes are, taken from the
    /// pushed file's extension at push time (`files::image_mime`, the same
    /// allowlist `/files/raw` uses). Null for every other kind, whose type the
    /// kind itself decides ([`LiveBoardKind::content_type`]). Named for
    /// [`Attachment::content_type`] and `artifacts.content_type`, which are
    /// this same field on the two other tables that store one.
    ///
    /// It is stored rather than re-derived because nothing else on the row
    /// carries it: `body` is bytes, and `title` is a caption the caller may
    /// write anything into, so a render that read the type off the title would
    /// change what it serves when the caption changed.
    pub content_type: Option<String>,
    /// When it was pushed (SQLite `datetime` text, UTC).
    pub created_at: String,
    /// When it was first pinned (naru task 1735); null = not pinned.
    pub pinned_at: Option<String>,
}

/// A board without its body — what rides in [`LiveState`], which the page
/// polls every two seconds. The bodies are megabyte-scale documents and the
/// page only ever renders **one** of them (through the render route, in an
/// `<iframe>` or an `<img>`), so the poll carries the history as pointers and
/// nothing else.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct LiveBoardSummary {
    #[ts(type = "number")]
    pub id: i64,
    #[ts(type = "number")]
    pub session_id: i64,
    pub kind: LiveBoardKind,
    pub title: Option<String>,
    pub created_at: String,
    /// When it was first pinned (naru task 1735); null = not pinned.
    pub pinned_at: Option<String>,
}

/// One page of the global whiteboard history (`GET /api/live/boards`, naru
/// task 1735): boards from every session, newest first, plus every pinned
/// board whatever page it falls on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct LiveBoardHistoryPage {
    pub boards: Vec<LiveBoardSummary>,
    pub pinned: Vec<LiveBoardSummary>,
    /// Whether boards older than the last one in `boards` exist.
    pub has_more: bool,
}

/// One entry of a live session's **whole** whiteboard history (`GET
/// /api/live/sessions/{id}/boards`, mesa task 1448) — every board that
/// session ever pushed, oldest first, since retention stopped pruning them
/// (`docs/live.md` "Retention is the history"). Bodiless like
/// [`LiveBoardSummary`]; a caller renders `id` through the ordinary
/// `GET /api/live/boards/{id}/render` route, unchanged, and each of its
/// `ink` entries through `GET /api/live/turns/{turn_id}/ink`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct LiveBoardHistoryEntry {
    #[ts(type = "number")]
    pub id: i64,
    pub kind: LiveBoardKind,
    pub title: Option<String>,
    pub created_at: String,
    /// The person's annotated snapshots of this board, oldest first — every
    /// `live_turns` row that carried one (mesa task 1353).
    pub ink: Vec<LiveBoardInkEntry>,
}

/// One annotated snapshot of a [`LiveBoardHistoryEntry`] — a user turn's
/// ink, which `GET /api/live/turns/{turn_id}/ink` serves the bytes of.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct LiveBoardInkEntry {
    #[ts(type = "number")]
    pub turn_id: i64,
    pub created_at: String,
    /// Whether the PNG is still on disk. Ink purges after
    /// [`crate::core::store::LIVE_INK_KEEP_DAYS`] independently of the board
    /// it was drawn on, so a board can outlive its own ink — `false` here
    /// means exactly that, not that the ink never existed.
    pub available: bool,
}

/// The Live page's whole read (`GET /api/live`): the conversation that is
/// running, and the turns after the cursor the page asked from. A **view**,
/// never stored — it is assembled per request out of the one live session and
/// a slice of its turns, the same way [`ProjectAgents`] pairs a folder with
/// the sessions found under it.
///
/// `session` is null when nothing is live, and then `turns` is empty. That is
/// the ordinary idle state of the page, not an error: the button an idle Live
/// page renders is exactly what fixes it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct LiveState {
    pub session: Option<LiveSession>,
    pub turns: Vec<LiveTurn>,
    /// The boards pushed in this conversation, oldest first and **bodiless**
    /// (mesa task 1071) — the whole history the panel steps through, and its
    /// last element is the board that is showing. Bounded by the store's own
    /// retention (the newest 20 survive a push), so this poll stays a small
    /// response no matter how many pictures a conversation went through, and
    /// there is deliberately no second route to fetch them from: a body is
    /// fetched once, by the render route, for the one board being looked at.
    pub boards: Vec<LiveBoardSummary>,
    /// What the agent's `claude --bg` job is waiting on when `claude agents`
    /// reports it `blocked` — its `waitingFor` string, e.g. "permission
    /// prompt" — else null (mesa task 1157). **Derived per request, never
    /// stored**: looked up by the session's `agent_id` through a short-TTL
    /// cache, and null for a session with no agent, a job the CLI does not
    /// list, or a `claude` that is missing or failing — none of which is an
    /// error.
    pub blocked: Option<String>,
    /// Why the agent's `naru run` can no longer answer (naru task 1894):
    /// `finished` | `failed` | `stopped`, or `died` for a non-terminal run
    /// whose runner process is gone. **Derived per request, never stored**;
    /// null while the run is alive, for a legacy `--bg` agent, a session with
    /// no agent, or a `job.json` that cannot be read yet.
    pub agent_ended: Option<String>,
    /// The driving agent's occupied context window in tokens — the figure
    /// `naru live context` prints (mesa task 1478), shown in the panel head.
    /// **Derived per request, never stored**, through a short-TTL cache keyed
    /// by the agent's job id, so a handoff's successor starts from its own
    /// number. Null for a session with no agent, a job `claude agents` does
    /// not list, or a transcript that cannot be read.
    pub context_tokens: Option<i64>,
    /// An overheard "can help" offer waiting for the person to accept it
    /// (naru task 1700) — present only while no session is live, or while
    /// the session it was overheard during is live (ambient mode, naru task
    /// 1746), and the offer is inside its TTL; a user turn clears it.
    /// **Derived per request** from the server's
    /// in-memory state, never stored.
    pub offer: Option<LiveOffer>,
}

/// What the ambient engine overheard and judged Naru could help with. The
/// text is capped server-side; `age_ms` lets the page show how stale it is.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct LiveOffer {
    pub text: String,
    pub speaker: String,
    pub age_ms: u32,
}

// ---- workflows (mesa task 1607) ----------------------------------------
//
// A workflow is a DAG of typed nodes the engine in `core::workflow` walks in
// a fixed, deterministic order — the graph decides what runs, never an agent.
// It replaces the diagrams feature. `Workflow`, `WorkflowNode`,
// `WorkflowEdge`, `WorkflowRun` and `WorkflowLogEntry` are the stored rows;
// `WorkflowView` and `WorkflowStep` are assembled/embedded shapes.

/// Declares a lowercase string enum with the `ALL`/`as_str`/`parse` triple
/// every closed vocabulary here carries.
macro_rules! workflow_enum {
    ($(#[$meta:meta])* $name:ident { $($variant:ident => $text:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
        #[serde(rename_all = "lowercase")]
        #[ts(export, export_to = "../frontend/src/types/")]
        pub enum $name {
            $(
                #[serde(rename = $text)]
                #[ts(rename = $text)]
                $variant
            ),+
        }

        impl $name {
            pub const ALL: &'static [$name] = &[$($name::$variant),+];

            pub fn as_str(self) -> &'static str {
                match self {
                    $($name::$variant => $text),+
                }
            }

            pub fn parse(s: &str) -> Option<$name> {
                match s {
                    $($text => Some($name::$variant),)+
                    _ => None,
                }
            }
        }
    };
}

workflow_enum! {
    /// What a [`WorkflowNode`] does. Twenty-one kinds: eight core, `break`/`make`,
    /// the `parse-json`, `variable`, `mapfilter` and `foreach` data nodes (naru tasks 1985-1988)
    /// the `parallel`/`join` flow pair (naru task 1989) `switch` (naru task 1990) the `retry` wrapper (naru task 1991) the `delay` wait (naru task 1992) the `gate` human approval (naru task 1993) the `subworkflow` call (naru task 1994) the `trycatch` failure handler (naru task 1995) the `task` action (naru task 1996) and the `verify` check (naru task 2003) and the `schedule` trigger source (naru task 2004) and the `comment` box (naru task 2008, editor-only: no pins, no edges, never run) and the `webhook` trigger source (naru task 2005) and the `task-event` trigger source (naru task 2006). The config of each is
    /// validated by `core::workflow::validate_config`, so a new kind is a
    /// change to the engine, the validator and the editor together.
    /// `break` and `make` (naru task 1981) split a struct-typed pin into one
    /// pin per field and combine field pins back into one struct.
    WorkflowNodeKind {
        Trigger => "trigger",
        Schedule => "schedule",
        Webhook => "webhook",
        TaskEvent => "task-event",
        FileWatch => "file-watch",
        Prompt => "prompt",
        Agent => "agent",
        Cli => "cli",
        Script => "script",
        Branch => "branch",
        Decide => "decide",
        Switch => "switch",
        Output => "output",
        Break => "break",
        Make => "make",
        ParseJson => "parse-json",
        Variable => "variable",
        MapFilter => "mapfilter",
        ForEach => "foreach",
        Parallel => "parallel",
        Join => "join",
        Retry => "retry",
        Delay => "delay",
        Gate => "gate",
        Subworkflow => "subworkflow",
        Trycatch => "trycatch",
        Task => "task",
        Http => "http",
        Notify => "notify",
        Board => "board",
        Git => "git",
        File => "file",
        Memory => "memory",
        Verify => "verify",
        Comment => "comment",
    }
}

workflow_enum! {
    /// Which verdict of a `branch` node an edge leaves on. Only an edge whose
    /// `from_node` is a branch carries one, and there it is required.
    WorkflowBranch {
        True => "true",
        False => "false",
    }
}

workflow_enum! {
    /// What a [`WorkflowEdge`] is (naru task 2534). An `exec` edge is run
    /// order and carries its source's text output; a `data` edge only carries
    /// one output pin's value into one input pin and never activates its
    /// target.
    WorkflowEdgeKind {
        Exec => "exec",
        Data => "data",
    }
}

// `workflow_enum!` owns the derives, so `#[default]` is not available.
#[allow(clippy::derivable_impls)]
impl Default for WorkflowEdgeKind {
    fn default() -> Self {
        WorkflowEdgeKind::Exec
    }
}

workflow_enum! {
    /// What started a [`WorkflowRun`].
    WorkflowTrigger {
        Manual => "manual",
        Time => "time",
        Voice => "voice",
        Ambient => "ambient",
        Webhook => "webhook",
        TaskEvent => "task-event",
        FileWatch => "file-watch",
        Hook => "hook",
    }
}

workflow_enum! {
    /// Where a run is: `running` until the engine finishes it.
    WorkflowRunStatus {
        Running => "running",
        Succeeded => "succeeded",
        Failed => "failed",
    }
}

workflow_enum! {
    /// Where a `gate` node's decision is: `pending` until a person decides
    /// (or the gate times out, which counts as `rejected`).
    WorkflowGateStatus {
        Pending => "pending",
        Approved => "approved",
        Rejected => "rejected",
    }
}

workflow_enum! {
    /// How one node ended in a run. `skipped` is a node no active edge
    /// reached, or one a failure upstream stopped from running. `running` is
    /// a node in flight: it appears only on a run that is itself still
    /// `running`, and is replaced by the node's final step.
    WorkflowStepStatus {
        Running => "running",
        Ok => "ok",
        Skipped => "skipped",
        Failed => "failed",
    }
}

/// A named graph, optionally bound to a project. The name is unique across
/// **all** workflows (case-insensitively) so the CLI and the voice agent can
/// run one by name.
///
/// `trigger` and `trigger_phrase` are **derived on every read** from the
/// workflow's trigger node, never stored here: they are what lets
/// `workflow list` say which workflows a spoken phrase could mean without
/// loading every graph.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct Workflow {
    #[ts(type = "number")]
    pub id: i64,
    /// The project the workflow belongs to, or null for a global one. Its
    /// `local_path` is a `cli` node's working directory. The FK is
    /// `ON DELETE CASCADE`: a workflow about a project goes with it.
    #[ts(type = "number | null")]
    pub project_id: Option<i64>,
    pub name: String,
    pub description: Option<String>,
    /// The trigger node's `mode`, or null when the workflow has no trigger.
    pub trigger: Option<WorkflowTrigger>,
    /// The trigger node's `phrase` (voice), or null.
    pub trigger_phrase: Option<String>,
    /// An `ambient` trigger's `events`, in the order configured; empty for
    /// every other trigger.
    pub trigger_events: Vec<String>,
    pub created_at: String,
    pub updated_at: String,
    /// When the newest run started (any trigger), or null if it never ran.
    /// Derived on every read from `workflow_runs`, never stored.
    pub last_run_at: Option<String>,
    /// The newest run's status, or null if it never ran.
    pub last_run_status: Option<WorkflowRunStatus>,
    /// When the newest *failed* run started, or null if none is kept.
    pub last_failure_at: Option<String>,
    /// For a `time` trigger: the newest `time` run's start plus
    /// `every_minutes` — the instant `due_time_workflows` stops excluding it,
    /// so it may be in the past (due on the next watcher tick). Null for any
    /// other trigger and for a time workflow that has never run on its timer
    /// (due at once).
    pub next_run_at: Option<String>,
    /// Off = never fires automatically (the time watcher and ambient events
    /// skip it); a manual run still works. Stored; a duplicate starts off.
    pub enabled: bool,
    /// The user-defined struct types pins can carry (naru task 1981). Empty
    /// = untyped: every pin is `any`.
    #[serde(default)]
    pub types: Vec<WorkflowType>,
    /// A built-in shipped with Naru and managed by it (naru task 2103):
    /// installed and updated on `serve` start, read-only except enable/disable.
    /// Derived on every read from `workflow_builtins`.
    #[serde(default)]
    pub builtin: bool,
    /// A customised copy of a built-in whose built-in has a newer revision
    /// than the one the copy was based on (naru task 2052). Derived on every
    /// read from `workflow_builtin_copies`, never stored; cleared by keeping
    /// or taking the new built-in.
    #[serde(default)]
    pub builtin_updated: bool,
}

/// A user-defined struct type of one workflow: a name and typed fields.
/// A field's `ty` is `string`, `number`, `bool`, `any`, `list<T>` or the name
/// of another struct of the same workflow (`core::wftypes`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct WorkflowType {
    pub name: String,
    pub fields: Vec<WorkflowTypeField>,
}

/// One named, typed field of a [`WorkflowType`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct WorkflowTypeField {
    pub name: String,
    pub ty: String,
}

/// One step of a graph. `config` is JSON whose shape depends on `kind`
/// (documented in `docs/workflows.md`), so it is typed in TypeScript as a
/// plain object: the editor narrows it by `kind`, and `Store` has already
/// refused any key or value the kind does not allow.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct WorkflowNode {
    #[ts(type = "number")]
    pub id: i64,
    #[ts(type = "number")]
    pub workflow_id: i64,
    pub kind: WorkflowNodeKind,
    pub title: String,
    #[ts(type = "Record<string, unknown>")]
    pub config: serde_json::Value,
    pub x: f64,
    pub y: f64,
    pub created_at: String,
    pub updated_at: String,
    /// The node's effective data pins (naru task 2535): its `config.pins`,
    /// then the server's default pins for its kind that it does not name
    /// (`core::wftypes::server_pins`). Derived on every read, never stored;
    /// empty on a `break`/`make` (their pins come from their struct) and a
    /// `comment`.
    #[serde(default)]
    pub pins: WorkflowPins,
}

/// One side-by-side list of a node's data pins (naru task 2535), the same
/// `{in, out}` shape as a node's `config.pins`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct WorkflowPins {
    #[serde(rename = "in")]
    #[ts(rename = "in")]
    pub inputs: Vec<WorkflowTypeField>,
    pub out: Vec<WorkflowTypeField>,
}

/// A directed edge between two nodes of one workflow. A workflow is a DAG:
/// `Store` refuses a self-edge or a cycle (`cycle`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct WorkflowEdge {
    #[ts(type = "number")]
    pub id: i64,
    #[ts(type = "number")]
    pub workflow_id: i64,
    #[ts(type = "number")]
    pub from_node: i64,
    #[ts(type = "number")]
    pub to_node: i64,
    /// The label an edge leaves its source on: `true`/`false` on an edge
    /// leaving a branch node, one of the node's options or `fallback` on an
    /// edge leaving a decide node (required on both), null on every other
    /// edge.
    pub branch: Option<String>,
    /// The output pin the edge leaves from (naru task 1981); null = the
    /// source's default (first) output pin. A `break` node's pins are its
    /// struct's fields.
    #[serde(default)]
    pub from_pin: Option<String>,
    /// The input pin the edge enters; null = the target's default (first)
    /// input pin. A `make` node's pins are its struct's fields.
    #[serde(default)]
    pub to_pin: Option<String>,
    /// `exec` (run order + text) or `data` (one pin's value only; both pins
    /// required, no branch) — naru task 2534.
    #[serde(default)]
    pub kind: WorkflowEdgeKind,
}

/// A workflow with all its nodes and edges: `show`'s payload and `delete`'s
/// echo, so a client renders (or recovers) a whole graph from one object.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct WorkflowView {
    pub workflow: Workflow,
    pub nodes: Vec<WorkflowNode>,
    pub edges: Vec<WorkflowEdge>,
}

/// The portable file `naru workflow export` writes and `import` reads
/// (naru task 2102). Nodes are keyed by a local `ref` (the exported node id)
/// so edges stay valid whatever ids the target assigns. Readers ignore
/// unknown fields; `version` gates what a reader accepts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct WorkflowExport {
    /// Always `"naru-workflow"`.
    pub format: String,
    #[ts(type = "number")]
    pub version: i64,
    pub exported_at: String,
    pub naru_version: String,
    pub workflow: WorkflowExportMeta,
    pub nodes: Vec<WorkflowExportNode>,
    pub edges: Vec<WorkflowExportEdge>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct WorkflowExportMeta {
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub types: Vec<WorkflowType>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct WorkflowExportNode {
    #[serde(rename = "ref")]
    #[ts(type = "number")]
    pub node_ref: i64,
    pub kind: WorkflowNodeKind,
    pub title: String,
    #[ts(type = "Record<string, unknown>")]
    pub config: serde_json::Value,
    #[serde(default)]
    pub x: f64,
    #[serde(default)]
    pub y: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct WorkflowExportEdge {
    #[ts(type = "number")]
    pub from: i64,
    #[ts(type = "number")]
    pub to: i64,
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub from_pin: Option<String>,
    #[serde(default)]
    pub to_pin: Option<String>,
    /// Absent (an older file or snapshot) = `exec`.
    #[serde(default)]
    pub kind: WorkflowEdgeKind,
}

/// Something an imported node names that this instance does not have. The
/// reference stays in the node's config untouched; it is only reported.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct WorkflowMissingRef {
    /// The new node's id on this instance.
    #[ts(type = "number")]
    pub node_id: i64,
    pub node_title: String,
    pub kind: WorkflowNodeKind,
    /// `agent`, `project`, `script` or `workflow`.
    pub what: String,
    pub reference: String,
}

/// What `workflow import` answers: the created (disabled) workflow plus
/// everything the person should know before enabling it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct WorkflowImportResult {
    pub workflow: Workflow,
    pub nodes: Vec<WorkflowNode>,
    pub edges: Vec<WorkflowEdge>,
    /// The file's name when a clash forced a suffix, else null.
    pub renamed_from: Option<String>,
    pub missing: Vec<WorkflowMissingRef>,
    pub warnings: Vec<String>,
}

/// One node of a [`WorkflowSnapshot`]. The id is kept so a restore can put a
/// node back under the id runs and gates already name.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct WorkflowSnapNode {
    #[ts(type = "number")]
    pub id: i64,
    pub kind: WorkflowNodeKind,
    pub title: String,
    #[ts(type = "Record<string, unknown>")]
    pub config: serde_json::Value,
    pub x: f64,
    pub y: f64,
}

/// One edge of a [`WorkflowSnapshot`], naming its nodes by snapshot node id.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct WorkflowSnapEdge {
    #[ts(type = "number")]
    pub from_node: i64,
    #[ts(type = "number")]
    pub to_node: i64,
    pub branch: Option<String>,
    #[serde(default)]
    pub from_pin: Option<String>,
    #[serde(default)]
    pub to_pin: Option<String>,
    /// Absent (an older file or snapshot) = `exec`.
    #[serde(default)]
    pub kind: WorkflowEdgeKind,
}

/// What a customised copy of a built-in is offered (naru task 2052): the
/// copy's graph, the built-in's current one, and the revision numbers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct WorkflowBuiltinUpdate {
    pub mine: WorkflowSnapshot,
    pub builtin: WorkflowSnapshot,
    /// The built-in's name, for display.
    pub builtin_name: String,
    /// The built-in revision the copy was based on; null when unknown.
    #[ts(type = "number | null")]
    pub base_rev: Option<i64>,
    #[ts(type = "number")]
    pub builtin_rev: i64,
}

/// How a copy answers an offered built-in update.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
#[serde(rename_all = "lowercase")]
pub enum WorkflowBuiltinAction {
    Take,
    Keep,
}

/// A workflow's whole definition at one moment: what a revision stores.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct WorkflowSnapshot {
    pub name: String,
    pub description: Option<String>,
    pub enabled: bool,
    #[serde(default)]
    pub types: Vec<WorkflowType>,
    pub nodes: Vec<WorkflowSnapNode>,
    pub edges: Vec<WorkflowSnapEdge>,
}

/// One saved version of a workflow (naru task 2053): who changed it, when,
/// why, and the full definition after the change. `rev` counts up per
/// workflow; a restore adds a revision and deletes none.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct WorkflowRevision {
    #[ts(type = "number")]
    pub id: i64,
    #[ts(type = "number")]
    pub workflow_id: i64,
    #[ts(type = "number")]
    pub rev: i64,
    pub author: String,
    pub reason: String,
    pub created_at: String,
    pub snapshot: WorkflowSnapshot,
}

/// One node's outcome inside a [`WorkflowRun`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct WorkflowStep {
    #[ts(type = "number")]
    pub node_id: i64,
    pub title: String,
    pub kind: WorkflowNodeKind,
    pub status: WorkflowStepStatus,
    /// What the node produced, capped at 64 KiB.
    pub output: String,
    pub error: Option<String>,
    #[ts(type = "number")]
    pub duration_ms: i64,
    /// Unix seconds when the node began running; set on the `running` step
    /// and kept once it finishes. `None` for a skipped step and for a row
    /// written before the field existed.
    #[serde(default)]
    #[ts(type = "number | null")]
    pub started_at: Option<i64>,
    /// A `cli` or `script` node's stdout and stderr interleaved as they
    /// arrived, capped at 64 KiB (naru task 2531): updated while the step is
    /// `running` and kept once it finishes. `None` for every other kind and
    /// for a row written before the field existed.
    #[serde(default)]
    pub log: Option<String>,
}

/// One execution of a workflow. The row is written `running` first and
/// finished once; a failed run is still a recorded run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct WorkflowRun {
    #[ts(type = "number")]
    pub id: i64,
    #[ts(type = "number")]
    pub workflow_id: i64,
    pub trigger: WorkflowTrigger,
    /// The text the trigger node handed on (may be empty).
    pub input: String,
    pub status: WorkflowRunStatus,
    pub steps: Vec<WorkflowStep>,
    pub error: Option<String>,
    pub started_at: String,
    pub finished_at: Option<String>,
}

/// One decision a `gate` node (naru task 1993) waits on: written `pending`
/// when the node starts, decided once by a person (or by the timeout, which
/// is a rejection with a `reason`). `workflow_id` is derived on read.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct WorkflowGate {
    #[ts(type = "number")]
    pub id: i64,
    #[ts(type = "number")]
    pub run_id: i64,
    #[ts(type = "number")]
    pub node_id: i64,
    #[ts(type = "number")]
    pub workflow_id: i64,
    pub message: String,
    pub status: WorkflowGateStatus,
    pub reason: Option<String>,
    pub created_at: String,
    pub decided_at: Option<String>,
}

/// One line an `output` node with `target: log` appended to a named log.
/// Append-only; `workflow_id`/`run_id` are `ON DELETE SET NULL`, so the line
/// outlives the run and the workflow that wrote it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct WorkflowLogEntry {
    #[ts(type = "number")]
    pub id: i64,
    pub log: String,
    pub text: String,
    #[ts(type = "number | null")]
    pub workflow_id: Option<i64>,
    #[ts(type = "number | null")]
    pub run_id: Option<i64>,
    pub created_at: String,
}

/// One append-only note on a task (naru task 1724). A sibling record, not a
/// `Task` field (the receipt precedent): the task's JSON, `compact()` and
/// `--quiet` key parity stay untouched. There is no update or delete — a
/// note is context added, never a rewrite of what was there.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct TaskNote {
    #[ts(type = "number")]
    pub id: i64,
    #[ts(type = "number")]
    pub task_id: i64,
    /// Non-empty, at most `Store::TASK_NOTE_MAX` bytes.
    pub body: String,
    /// The Claude Code session that wrote it, when known (the CLI reads
    /// `CLAUDE_CODE_SESSION_ID`); `null` from the web UI.
    pub session: Option<String>,
    /// SQLite `datetime` text, UTC.
    pub created_at: String,
}

/// A question an agent queued with `naru ask` (naru task 2014). Not ts-exported.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentQuestion {
    pub id: i64,
    /// The task the asker was working on, when it said.
    pub task_id: Option<i64>,
    /// The asking Claude Code session, when known.
    pub session: Option<String>,
    pub body: String,
    /// `open`, `answered`, or `expired` (its task closed first; the
    /// reason is in `answer`, naru task 2661).
    pub status: String,
    pub answer: Option<String>,
    pub created_at: String,
    pub answered_at: Option<String>,
    /// `question` (needs a person) or `notice` (a report, no answer needed).
    pub kind: String,
    /// When the live agent first saw it (`ask list --mark-read`); `null` = unread.
    pub read_at: Option<String>,
    /// The options offered (`naru ask --choice`, naru task 2700); empty = free text only.
    pub choices: Vec<String>,
}

/// The nine key colours of a theme (naru task 1840), each `#rrggbb`. Every
/// other CSS variable is derived from them by `core::theme::derive`.
/// `accent` is the CSS `--cyan` slot, `accent2` `--violet`, `good` `--green`,
/// `warn` `--amber`, `bad` `--red`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct ThemeSlots {
    pub bg: String,
    pub panel: String,
    pub text: String,
    pub muted: String,
    pub accent: String,
    pub accent2: String,
    pub good: String,
    pub warn: String,
    pub bad: String,
}

/// One text/surface pair under the WCAG 2.x minimum. Advisory only.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct ContrastWarning {
    pub pair: String,
    pub ratio: f64,
    pub min: f64,
}

/// A theme as read: `vars` and `warnings` are derived on every read, never
/// stored.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct Theme {
    pub id: String,
    pub name: String,
    pub builtin: bool,
    pub scheme: String,
    pub slots: ThemeSlots,
    pub vars: std::collections::BTreeMap<String, String>,
    pub warnings: Vec<ContrastWarning>,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
}

/// The derivation of a set of slots without a stored theme (the editor's
/// live preview).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../frontend/src/types/")]
pub struct ThemePreview {
    pub scheme: String,
    pub vars: std::collections::BTreeMap<String, String>,
    pub warnings: Vec<ContrastWarning>,
}
