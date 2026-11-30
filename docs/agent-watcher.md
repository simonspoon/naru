# Agent watcher (naru tasks 1909, 2541, 2551, 2564, 2568, 3122)

A live map of the whole machine, a dock panel (`watcher`, starts closed; reopen from the header `⋯` menu) and, on the phone tier, a full page at `#/agent-watcher` (nav
entry "Agent watcher", right after Terminal). Since naru task 2541 the page
draws the **orbit** (below, "Orbit page") from `GET /api/agents/orbit`; the
per-session timeline it drew before is gone from the page, but its endpoint
`GET /api/agents/watch` stays — the orbit feed is built on it. It is a
**separate surface**: nothing of the Agents panel (`AgentSidebar`,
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
is naru task 2541, "Orbit page" below). It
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
  `progress` (0..1), `progressEstimated`, `state`, `sessionId`, `startedAt`,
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
  - **Stage**: a stage driver's declared stage, else the newest unfinished
    agent's role, as `recon` `plan` `build` `review` `verify` (test and
    check) or `working`.
  - **Checks** (naru task 3122): the task's acceptance bullet lines with
    their latest tick, `receipt::acceptance_ticks` over its notes (the same
    `{line, text, status, proof}` a receipt lists, `docs/receipts.md`;
    `status` `pass`, `fail` or `unticked`). `from_store` reads the notes of
    `in_progress` tasks with an acceptance text only. Empty (`[]`) for a task
    with no bullet line and for every workflow job.
  - **Progress**: with checks, passed lines ÷ lines (a `fail` is not done;
    `progressEstimated: false`). Else with subtasks, done ÷ non-cancelled
    subtasks (`progressEstimated: false`). Otherwise an estimate from the furthest
    stage seen (recon .15, plan .25, build .5, review .7, verify .85; .05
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

System sparklines come from `GET /api/system/stats` (`docs/system.md`).

## Orbit page (naru task 2541)

`frontend/src/pages/AgentWatcherView.tsx` draws; `frontend/src/agentOrbit.ts`
holds every position and grouping (pure, tested). Both feeds poll every 5 s
while the panel is visible.

- **Naru** at the centre of an SVG (a 1000×1000 map; the live viewBox is the canvas view, below):
  a decorative `NaruMark` (naru task 2632) in an HTML box laid over the
  map at the upper part of the opaque Naru disc (`agentOrbit.ts::screenBox`
  maps it from the viewBox; WebKit, so the Mac app, does not paint the mark
  inside an SVG `<foreignObject>`) (which hides the spokes starting at the
  centre), in the current mark skin, with the "Naru" label inside the disc
  below it. In
  a browser that is in the conversation it wears exactly what the floating
  orb does — speaking, hearing, working/resting, paused, listening, offer, with
  the real mic and playback levels — read from `liveMarkFeed.ts` (LiveHub
  publishes it); otherwise the poll's `naru.state` through
  `agentOrbit.ts::orbitIndicator` (speaking/working/resting/listening; no
  session or `off` is idle), without level. Its colours are the removed
  header strip's (`orbitPalettes`: hearing `--cyan`, speaking `--violet`,
  thinking `--amber`, from the theme's `--*-rgb`); idle, paused and offer keep
  the mark's own. The mark is not mounted while the panel is hidden
  (`active`); the disc behind it is the hover target. No
  "waiting on you" tag.
- **Jobs** evenly spaced by angle from the top, clockwise (from seven jobs it
  turns half a step so none sits level with Naru). **Distance from Naru is
  the job's age** (naru task 2551; `startedAt` against the feed's `now`, so
  it moves out on every 5 s poll): `ageRadius` maps age on a log scale from
  `RING_MIN` (170, just started) to `RING` (280, `AGE_FULL_S` = 4 h and
  older) — about 13% of the way at a minute, a third at five minutes, 63% at
  half an hour, 75% at an hour. Each node is a plain disc ringed in the job's
  colour (no percent and no progress arc since naru task 2551; the feed's
  `progress` is no longer drawn), a glow while `working`, dimmed when `idle`.
  Its title and `project · stage` sit on the **inner** side (below the node
  in the top half, above it in the bottom half) — or on the outer side when
  the node is nearer Naru than 240, where the inner side has no room but the
  gap out to its dots has grown; the stage line says `needs you` (amber) or
  `stalled` (red) instead when the state is that, and `idle` when idle. A
  task with checks says `<passed>/<lines> checks` there instead of its
  inferred stage (`stageText`). Titles clip by crowding
  (`titleChars`: 16, 14, then 11 characters).
- **Relaxing**: when the full age range would paint two things over each
  other (a crowded ring), `layoutOrbit` narrows it towards the ring 15 units
  at a time until nothing that moves with age meets anything (`clashes`;
  two of the fixed parts — Naru's disc, the dots on `DOT_RING` — meeting
  each other is ignored, since narrowing cannot move them). Older still sits farther out,
  only less far: one to four slots keep the whole range, seven or eight end
  up nearly on the ring.
- **Naru's own sub-agents** (naru task 2551, `naru.agents`) take one more
  slot after the jobs: dots in Naru's violet, 22° apart, each at its own age
  by the same scale, joined to Naru by a twig, styled and labelled like a
  job's dots and capped the same way.
- **Hover block**: pointing at Naru, a job or any dot shows a block with its
  name, its detail line and its newest four messages, tool calls left out,
  each squashed to one line of at most 280 characters, in a readable sans
  font, placed beside the pointed-at thing (right, else left) and clamped
  inside the window (`placeHover`). Naru's messages are the conversation's
  `recent` turns (you / naru); a job's are its session's
  `GET /api/cc/sessions/{sessionId}/chat`, a sub-agent's
  `.../subagents/{agent id}/chat` (the id is its key after the `/`) — the
  existing chat routes, no new endpoint; a workflow job or step has no
  transcript and says so. It re-reads every 5 s while shown and never takes
  the pointer itself. The SVG `<title>` tooltips are gone (the block
  replaces them; a job link keeps an `aria-label`).
- **Sub-agent dots** cluster on the job's outer side on `DOT_RING` (440, the
  same however close in the job is), 14° apart, labelled by
  role (a workflow step: its node title), `✓` when done. Glowing in the job's
  colour = working, dashed grey = waiting, grey = done. `maxDots` caps a
  cluster by the room on the ring (6 alone, 4 with five jobs, 2 with eight);
  unfinished agents are kept first, then the newest done.
- **No overlaps**: `agentOrbit.test.ts` lays out up to eight slots (jobs,
  plus Naru's cluster) with full clusters, every job new, every job hours
  old, alternating and spread over the scale, and asserts no two painted
  boxes (estimated text widths; Naru as a disc) meet and all stay inside the
  viewBox. Nine slots and up are not covered, as nine jobs never were.
- **Checks** (naru task 3122; `checkCards` in `agentOrbit.ts`, tested): a
  panel in flow between the canvas and the stats, headed `Checks (n)`, with
  one card per task job that has checks, in feed order: the task's
  acceptance lines drawn as its stages. A card: the task's title (a link to
  its task panel), project name in the project colour, `passed/lines`, a
  segmented bar (one segment per line: green pass, red fail, grey pending),
  then each line with a ✓ (pass), ✕ (fail) or empty (pending) mark, its text
  and its proof pointer (red on a fail, cut with an ellipsis, full text on
  hover). The card's top edge is red when any line failed, green when every
  line passed, else cyan. The cards sit in a grid of
  `minmax(min(100%, 22rem), 1fr)` columns, so a narrow tab or the phone
  page shows one column with no horizontal overflow; the panel takes at most
  45% of the view and scrolls. **Fallback**: a task with no acceptance
  bullet line gets no card and its orbit node is drawn exactly as before;
  with no such task at all the panel is not shown. It collapses like the
  others (`naru-watcher-checks-collapsed`).
- **Stats** (a strip below the canvas): CPU, memory and GPU sparklines
  over the stats history and a disk bar, each with its newest percent; GPU
  says "unavailable" when the host cannot report it.
- **Queue** (over the canvas's top-right corner, headed `Queue (n)`, the
  list capped at the canvas height and scrolling): no numbers on items. Tasks
  under one heading per project in project-list order, heading tinted with the
  project colour, each item with a project-coloured left bar; a blocked task
  is dimmed. Every timed workflow under one grey "Workflows" heading, grey bar,
  dashed outline.
- **Canvas** (naru task 2564): no heading and no running/queued count —
  the dock tab or nav entry names the view. The orbit SVG fills
  `.agent-watch-canvas`, everything the stats strip leaves, and is a pan/zoom
  surface: the viewBox is the view (`ViewBox`; `fitView`, `zoomView`,
  `panView` in `agentOrbit.ts`, tested). Drag pans (a drag ending on a job
  does not follow its link); the wheel, a trackpad pinch (ctrl-wheel) and a
  two-finger touch pinch zoom about the pointer; `+`, `−` and `Fit` buttons
  sit in the top-left corner. Zoom is held to `VIEW_MIN`..`VIEW_MAX` (200 to
  4000 units across). Until the person pans or zooms, every update fits the
  view to everything painted (`orbitBoxes`: the ring plus every layout box,
  at least `FIT_MIN` = 700 across), so new nodes come into view; the first
  pan or zoom makes the view the person's, held across every live update,
  and `Fit` hands it back to the auto-fit. Hover blocks do not open while a
  press is down. Nothing is remembered across reloads.
- **Small tabs**: when the map is drawn small (a narrow dock tab), every
  label grows (`textBoost`: enough for the smallest, `DOT_PX`, to reach
  `LABEL_MIN_PX` = 9 CSS px, at most `BOOST_MAX` = 1.6×), its baseline moved
  out from its node in step (`boostY`), cut back to the largest boost at
  which no grown label meets anything (`safeBoost`); the auto-fit takes the
  grown labels in (`orbitBoxes(layout, b)`). Naru's own name stays its size.
  Zooming in fades the boost.
- **Collapse** (naru task 2563; the checks panel since naru task 3122): each panel head is a button
  (`aria-expanded`): the stats collapse to one line of `CPU MEM GPU DISK`
  percents with no graphs, the queue to a `Queue (n)` chip. The stats strip
  is in flow under the canvas, so neither form ever covers a node; the
  queue floats over the canvas. The state is per browser, in `localStorage` keys
  `naru-watcher-stats-collapsed` / `naru-watcher-queue-collapsed` (`'1'` =
  collapsed, absent = expanded; `loadCollapsed`/`saveCollapsed` in
  `agentOrbit.ts`).
- **Tool-call bursts** (naru task 2568; `frontend/src/toolBurst.ts`, pure and
  tested): each poll, every call not seen in the previous poll leaves its
  node — Naru, a job or a dot (a sub-agent past the dot cap: its job) — as a
  chip with a kind icon and colour (`shell` `$` amber, `read` `▤` cyan,
  `write` `✎` green, `search` `⌕` magenta, `web`/MCP `◎`, `naru` (a shell
  call running `naru …`) `◆` and `agent` `✦` violet, else `•`), the tool
  name and one word of detail (a file's base name, a command's name, a URL's
  host; at most 14 characters). A new sub-agent under a node is an `Agent`
  chip. Per node per poll the calls coalesce by tool name (`Read ×5`); past
  `BURST_MAX` = 3 chips the oldest groups fold into one `+n`. An `error`
  call tints its chip red; a call first seen open that later fails bursts
  once more, red. Chips
  leave sideways — horizontally away from Naru (a dot: from its job), flipped
  when the widest would leave the view — since every label sits above or
  below its node, stack in a column, fly 40 units and fade out over 2.4 s;
  under `prefers-reduced-motion` they appear in place and only fade. They are
  SVG in the map, so they pan, zoom and boost with it, and take no pointer.
  The first feed after opening only records (no replay of the last 30 s).
- Project colours are the feed's (the agent palette, theme-independent);
  every text colour is a theme variable, so light and dark both read.
- A job links to its task panel or workflow; a queued item likewise.

## Tests

`cc.rs` (`coalesce_runs`, `watch_from_text`, tool pairing), `agents.rs` (`watch_includes`,
`parse_lsof`), `orbit.rs` (colours, stage names, roles, and one store-backed
scenario through `from_store`, tool calls per node included; checks from
acceptance lines and ticks, and the no-lines fallback), `api.rs` (`/api/agents/orbit` pairing and
Host refusal), `frontend/src/agentOrbit.test.ts` (layout, overlap, queue
grouping, sparklines, check cards and the `n/m checks` stage line), `frontend/src/toolBurst.test.ts` (kinds, details,
coalescing, new-call diffing, chip placement), and a section of
`scripts/agents-check.sh` (route, parent links, window clamp, foreign Host).
