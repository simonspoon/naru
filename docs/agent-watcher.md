# Running Tasks, formerly Agent watcher (naru tasks 1909, 2541, 2551, 2564, 2568, 3122, 3129, 3157, 3181)

A live list of everything running on the machine, a dock panel titled
"Running Tasks" (id `watcher`, kept from when it was the "Agent watcher" so
saved layouts load it unchanged; starts closed; reopen from the Panels list)
and, on the phone tier, a full page at `#/agent-watcher` (the "Running Tasks"
row of the Panels list). The host sparklines it used to show below the list
are the separate System panel since naru task 3181 ("System panel" below).
The page draws from `GET /api/agents/orbit` (below, "Watcher page"); the
per-session timeline it drew before naru task 2541 is gone from the page, but
its endpoint `GET /api/agents/watch` stays — the orbit feed is built on it.
The orbit map (naru tasks 2541–2632: Naru's mark at the centre, jobs and
sub-agent "moons" around it, hover chat, tool-call bursts, pan/zoom) and the
queue panel were removed in naru task 3129; the feed still carries the fields
they drew (`naru`, `agents`, `tools`, `queue`), the page ignores them. It is
a **separate surface**: nothing of the Agents panel (`AgentSidebar`,
`GET /api/agents`, `AgentSession`/`AgentChild`) changed.

## Endpoint

`GET /api/agents/watch?minutes=N` — default 15, clamped 1..=60. Gated by
`require_agent_access` like every agents route; no `claude` binary is the same
502 `unavailable` as `/api/agents`. It reads the same 2s-cached panel list
(`panel_sessions` in `src/api.rs`, factored out of `list_all_agents`, whose
output is byte-identical) and runs `agents::watch` under `spawn_blocking`.

Payload (`AgentWatch`, ts-exported, camelCase, **all times Unix seconds**):
`now`, `windowMinutes`, `rows[]`. A row (`AgentWatchRow`): `key` (`sid`,
`sid/<agent id>`, `sid/pid:<n>`, or `sid/cmd:<i>:<name>` (child index) when no process matched),
`kind` (`session|subagent|shell`), `sessionId`, `parent` (the session key, for
children), `label` (sanitized, bounded), `detail`, `model`, `startedAt`,
`runs` (`[start, end]` working stretches inside the window, empty for a shell),
`lastEventAt` (newest event, any age), `historyFrom`, `outputAt` (shells),
`finished`, `tools` (`[start, end, name, summary, error]` other tool calls, below).

## What goes in

A session is included when `watch_includes`: it has a `pid` and is either not
`done` or still holds a running child (upstream says `done` the moment a turn
ends while its work goes on). Subagent rows are every `subagents/*.jsonl`
touched within the window; shell rows are the session's shell children.

Transcripts are read through `cc::watch_thread` (a 2 MiB tail via `read_tail`,
fail-open): every parseable `assistant`/`user` line with a timestamp is an
event; the session's own file skips sidechain lines (the `pulse_from_text`
rule), a subagent file keeps them. `runs` are the events inside the window
coalesced by `coalesce_runs` — the same arithmetic and gap
(`cc::THREAD_IDLE_GAP_SECS`) as the session timeline's `active_intervals`.

## Tool calls

`cc::watch_from_text` also pairs each `tool_use` block with its `tool_result`
(`tool_use_id`) into `tools`: `[start, end, name, summary, error]`, the two line timestamps; `summary` is a one-line
digest of the call's `input` (`cc::watch_tool_summary`: the `tool_target` key list —
`command`, `file_path`, `pattern`, `skill`, `url`, `query`… — `subagent_type: description`
for `Agent`, else the first string value; sanitized, capped at 200 chars, empty if none). `error` is the result's
`is_error` (a failure or a denial; `false` while open). `end`
is `-1` while no result has arrived (drawn to now, or to the last event of a
finished row). A subagent launch (`Agent`/`Task`) and a `run_in_background`
call are left out (they have their own row/segment); calls ending before the
window are dropped and the newest 300 per transcript kept.

## Shell output probe

Claude Code writes a Bash call's stdout to
`/private/tmp/claude-<uid>/<slug>/<session>/tasks/<id>.output`. A shell child is
matched to its `ps` row (`ppid` = the session pid and the same sanitized
command line, one row per child) from **one** `read_proc_table()`; then one
`lsof -a -p <pids> -d 1 -Fpn` names fd 1 of every matched pid. `parse_lsof`
keeps only paths containing `/tasks/` and ending `.output`; `output_at` is that
file's mtime. No `lsof`, no match, a tty or pipe — `output_at` is `null`. This
relies on a Claude Code internal convention, not a contract.

## Limits

At most the newest 50 subagent transcripts (by mtime) are read per session; they are walked back at least 30 minutes (a delegate mid-long-call writes nothing) and a finished one with no event in the window is dropped. No finished-shell history (a shell leaves `ps` the moment its call returns),
shells always hang under their session, the transcript tail is 2 MiB (older
history is cut and flagged by `historyFrom`), no cost figures, no CLI command,
no config keys, no phone tab-bar entry.

## Orbit feed (naru task 2540)

The data half of the watcher redesign (the orbit view; the page that draws it
is naru task 2541, "Watcher page" below). It
describes the whole machine as **jobs**, not tool-call rows.

`GET /api/agents/orbit` — gated by `require_agent_access` like every agents
route. It reads the same 2s-cached panel list (`panel_sessions`) and runs
`agents::watch` over it with a 60-minute window (`ORBIT_WATCH_MINUTES`, so a
job's finished stages stay on its ring), then `core::orbit::from_store`
assembles the rest from the store. An unreadable session list (no `claude`)
is **not** a 502 here: `agentsAvailable` is `false`, jobs are still listed
(state `idle`, no agents) and the queue is whole.

Payload (`AgentOrbit`, ts-exported, camelCase, times Unix seconds unless
said): `now`, `naru`, `agentsAvailable`, `jobs[]`, `queue[]`, `projects[]`.

- **`naru`** (`OrbitNaru`): `active`, `sessionId`, `projectId`, and `state` —
  `off` (no live session), `speaking` (the newest Naru turn is unplayed and
  younger than `orbit::SPEAKING_SECS` = 30 s; an older unplayed one was never
  played, so it is not speech), `resting` (`resting_since`), `working`
  (`working_since`: the agent holds a turn), else `listening`. Since naru
  task 2551 also `agentSessionId` — the Claude Code session driving the
  conversation, the panel row its spawn receipt names (`run:<job>` → the
  runner row with that `runId`, a legacy bare id → the row with that `id`;
  `orbit::naru_session`, no extra read) — its `agents` (that session's
  delegates, forks and background agents, the watcher's subagent rows read
  exactly as a task job's are) and `recent`: the conversation's newest five
  turns with text, oldest first, `{role: user|naru, text}`, each capped at
  `orbit::TURN_CHARS` = 400 characters.
- **`jobs`** (`OrbitJob`): `kind` `task` or `workflow`, `id` (task id or run
  id), `workflowId`, `title`, `projectId`/`projectName`, `color`, `stage`,
  `stages`, `progress` (0..1), `progressEstimated`, `state`, `sessionId`, `startedAt`,
  `agents[]`.
  - A **task job** is every `in_progress` task of a visible project, except an
    umbrella (a parent with subtasks) that no session works — it shows through
    its children, the queue-watcher's leaf rule. A session works a task when
    the task's `owner` is its id (`AgentSession::task_id`), its name is the
    stage driver's `task <id> · <stage> (<agent>)`, or it is the
    queue-watcher's `<project>: <task name>` (only while the task has no
    owner and the session owns no task, and then only the newest such session:
    an earlier attempt's blocked one carries the same name, naru task 2859).
    With several stage-driver sessions, the newest one's stage wins.
  - Its **agents** are the watcher's subagent rows of those sessions:
    `role` from the `agentType` (`orbit::role_of`: recon/Explore → `recon`,
    planner/Plan/ux-designer → `plan`, implementer → `build`, diff-reviewer →
    `review`, verifier → `test`, ui-verifier → `check`, else `agent`),
    `label` (the agentType), `detail` (its description), `state` `done`
    (finished), `working` (an event within `orbit::QUIET_SECS` = 60 s) or
    `waiting` (unfinished and quiet longer).
  - **Stage notes** (naru task 3157): a task note `stage <word>` (one or two
    words, at most 20 characters; e.g. `naru task note <id> "stage deploy"`)
    declares a stage the watcher cannot infer from a sub-agent — the task
    agent's own work, a merge, a deploy. The `execute-naru-task` skill tells
    task agents to write one. A longer `stage …` note is not a stage.
  - **Stage**: the newer of the newest stage note and what runs now — the
    newest stage driver's declared stage, else the newest unfinished
    sub-agent's role, else the newest finished sub-agent's (so the card keeps
    its last stage between sub-agents); a note wins a tie. `working` only
    when no stage was ever seen. Roles map to `recon` `plan` `build`
    `review` `verify` (test and check); a sub-agent with no known role
    (`agent`) carries no stage. A declared word (stage note, first line
    only, or stage driver) normalises exact known synonyms (`testing` →
    `verify`, `implement` → `build`) and is otherwise kept as given,
    lowercased (`deploy`, `merge`, `latest`); `working` and `agent` declare
    nothing. A stage note from an earlier attempt still counts until
    something newer is seen.
  - **Stages** (naru task 3157): the task's distinct stages in first-seen
    order — its sub-agents' roles (by start), stage drivers' stages and
    stage notes — what it actually went through, not a fixed pipeline: a
    `deploy` appears only on a task that deployed. `[]` when none was seen
    and for every workflow job.
  - **Checks** (naru task 3122): the task's acceptance bullet lines with
    their latest tick, `receipt::acceptance_ticks` over its notes (the same
    `{line, text, status, proof}` a receipt lists, `docs/receipts.md`;
    `status` `pass`, `fail` or `unticked`). `from_store` reads the notes of
    every `in_progress` task (for stage notes too). Empty (`[]`) for a task
    with no bullet line and for every workflow job.
  - **Progress**: with checks, passed lines ÷ lines (a `fail` is not done;
    `progressEstimated: false`). Else with subtasks, done ÷ non-cancelled
    subtasks (`progressEstimated: false`). Otherwise an estimate from the furthest
    stage seen (recon .15, plan .25, build .5, review .7, verify .85, deploy
    .95; .05
    before any) — a guess, flagged `progressEstimated: true`.
  - **State**: `waiting` while the task has an open `naru ask` question;
    else the most urgent over its sessions: `waiting` (blocked on the
    person: `state: blocked` or `waiting_for`), `stalled` (the queue-watcher's
    watchdog), `working`, else `idle` (no session, or one whose turn ended
    with nothing running).
  - A **workflow job** is every `running` workflow run of a visible workflow:
    `stage` is the running node's title, `progress` the steps that ended
    (ok, failed or skipped) ÷ the workflow's nodes (comment boxes excluded), `state` `waiting` while a gate
    of the run is pending, else `working`; its `agents` are the run's steps
    (`role` = node kind, `working` while running, else `done`; skipped steps
    left out).
- **`queue`** (`OrbitQueued`): every `todo` task of a visible project
  (`blocked` from the derived flag), then every enabled `time`-triggered
  workflow not running now, with its `nextRunAt` (stored UTC text). It carries
  **no order numbers**: projects run concurrently, so a position would mean
  nothing; the order is the task list's, then workflows by name.
- **`tools`** (`OrbitTool`, naru task 2568) on `naru`, on every job and on
  every agent: that node's own tool calls (`at` = the `tool_use` time,
  `name`, `summary`, `error`) started in the last `orbit::TOOL_SECS` = 30 s,
  oldest first, the newest `orbit::TOOL_MAX` = 24 kept. A job's are its
  matched sessions' main-thread calls, an agent's its subagent transcript's,
  Naru's its `agentSessionId`'s; a workflow job and its steps carry none.
- **`projects`** (`OrbitProject`): each project a job or queued item names,
  in project-list order, with its `color`.

**Colour**: `orbit::project_color` — `PROJECT_COLORS[project id % 8]`, so a
project keeps its colour wherever it appears and however lists are filtered.
Naru's own purple (`#a371f7`) is not in the palette; a global workflow is
`orbit::GLOBAL_COLOR` (`#8b949e`). Every item carries its colour, so the page
never recomputes it.

The System panel's sparklines come from `GET /api/system/stats` (`docs/system.md`).

## Watcher page (naru tasks 2541, 3122, 3129, 3157)

`frontend/src/pages/AgentWatcherView.tsx` draws; `frontend/src/agentOrbit.ts`
holds the cards, stage words, sparkline points, links and collapse state
(pure, tested). The feed polls every 5 s while the panel is visible.

- **Running** (`checkCards`): a section headed `Running (n)` with one card
  per running job — every task job, with or without acceptance lines, and
  every workflow job — in feed order. A card: the job's title (a link to its
  task panel or workflow, `jobHref`), project name in the project colour;
  then the headline: the current stage word for every job, checks or not
  (`stageText`: recon → Recon, plan → Planning, build → Building, review →
  Review, verify → Testing, deploy → Deploy, working → Working, any other
  word capitalised as given; a workflow's running node title), with a state
  badge beside it when the job is not simply working (`stateText`: `needs
  you` in amber, `stalled` in red, `idle`). Under it, a task's stage trail
  (`stageTrail`, from `stages`: e.g. Planning › Building › Review, the
  current one bold, earlier ones dimmed; it wraps, never scrolls sideways).
  A task with checks has a small `passed/lines checks` toggle at the end of
  the headline row (a button, `aria-expanded`, closed by default, per card
  and not remembered) that reveals them: a segmented bar (one
  segment per line: green pass, red fail, grey pending) and each line with a
  ✓ (pass), ✕ (fail) or empty (pending) mark, its text and its proof pointer
  (red on a fail, cut with an ellipsis, full text on hover). The card's top
  edge is red when any line failed, green when every line passed, else cyan
  (a job with no lines is always cyan). The cards sit in a grid of
  `minmax(min(100%, 22rem), 1fr)` columns, so a narrow tab or the phone page
  shows one column with no horizontal overflow; the grid scrolls. Nothing
  running: `Nothing running`. `agentsAvailable: false` adds a note that job
  states may be out of date.
- Project colours are the feed's (the agent palette, theme-independent);
  every text colour is a theme variable, so light and dark both read.

## System panel (naru task 3181)

`frontend/src/pages/SystemView.tsx`: the dock panel `system`, titled "System"
(the System group of the Panels list), and the phone page `#/system`. It polls
`GET /api/system/stats` every 5 s while visible and draws what was the
watcher's stats strip, unchanged:

- **Stats**: CPU, memory and GPU sparklines over
  the stats history and a disk bar, each with its newest percent; GPU says
  "unavailable" when the host cannot report it. Its head is a button
  (`aria-expanded`, naru task 2563) collapsing it to one line of
  `CPU MEM GPU DISK` percents; the state is per browser in `localStorage`
  `naru-watcher-stats-collapsed` (`'1'` = collapsed, absent = expanded;
  `loadCollapsed`/`saveCollapsed`, key unchanged from the watcher).

## Tests

`cc.rs` (`coalesce_runs`, `watch_from_text`, tool pairing), `agents.rs` (`watch_includes`,
`parse_lsof`), `orbit.rs` (colours, stage names, roles, and one store-backed
scenario through `from_store`, tool calls per node included; checks from
acceptance lines and ticks, and the no-lines fallback; stage notes against
sub-agents, the sticky last stage, a free `deploy`, the `stages` order), `api.rs` (`/api/agents/orbit` pairing and
Host refusal), `frontend/src/agentOrbit.test.ts` (stage words and vocabulary for jobs with
and without checks, state badges, the trail, sparklines,
links, collapse state, a card for every running job and its tone), and a section of
`scripts/agents-check.sh` (route, parent links, window clamp, foreign Host).
