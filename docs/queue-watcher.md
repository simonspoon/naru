# Queue watcher

> Called the "todo watcher" until naru task 1898, to match a `todo` task being
> shown as "Queued". The old names keep working: `serve --watch-todo`, the
> config keys `commands.todo-watcher`, `watchers.todo-concurrency` and
> `serve.watch-todo` (read when the new key is absent; a save writes the new
> key and removes the old one), and the API fields `todo_concurrency` /
> `watch_todo` on a PUT. The `MESA_WATCH_TODO_*` test variables and the
> Rust identifiers `todo_dispatched` /
> `todo_reaper_tick` keep their names. New alerts are authored `queue-watcher`
> / `queue-reaper` and the reaper logs to `logs/queue-reaper.log`; items and
> logs written earlier keep `todo-watcher` / `todo-reaper`.

`mesa serve --watch-queue` starts a periodic background loop (a fixed-interval
`tokio::spawn`, the first true interval loop in the codebase — everything
else in `src/api.rs` is request-driven or a one-shot fire-and-forget refresh)
that keeps every project's todo backlog moving without a human manually
running `task next` and starting an agent. **Off by default**: auto-spawning
agents is real API cost and real code execution, so it must not fire just
because someone ran `mesa serve`.

- The per-tick fan-out is entirely driven by `Store::list_projects()`, which
  excludes archived projects (mesa task 504) — an archived project is never
  auto-dispatched onto (main-loop ruling 1), with no separate check of its
  own: it simply never appears in the list the watcher loops over. Unarchiving
  restores it starting with the next tick. Regression: a Rust unit test
  (`api::tests::queue_watcher_tick_skips_archived_project_dispatches_normal_one`)
  calls `queue_watcher_tick` directly against an archived + a normal project so
  the exclusion can't silently regress if `list_projects()` were ever swapped
  for `list_projects_all()`; `scripts/queue-watcher-check.sh` covers the same
  behavior end-to-end through the real dispatch loop.
- Each tick (`queue_watcher_tick` in `src/api.rs`) reads the configured
  **per-project concurrency limit** from `~/.mesa/config.json`
  (`watchers.queue-concurrency`, `docs/config.md`) fresh — no caching, no
  restart, so a saved change takes effect on the very next tick. If the read
  fails (malformed file), the tick `eprintln!`s and returns without
  dispatching anything, rather than guessing a limit. For every
  project with a `local_path` that still exists as a directory, the tick
  counts that project's occupied slots — `max(in_progress leaves,
  live-work sessions)`, see below — and, if the count is under the limit,
  dispatches
  actionable tasks to fill the gap — up to `limit - count` in that one tick,
  not just one. Each dispatch calls `Store::next_task` for that project and, on an
  actionable task, immediately flips that task to `in_progress` itself —
  *before* spawning — then calls `agents::spawn_bg` for the **`queue-watcher`**
  command, with the task id and the session name `<project name>: <task name>`
  as its `{id}`/`{name}`. **The command line itself — including the prompt
  that runs the task — is user-configurable** in `~/.mesa/config.json`
  (`docs/config.md`); its default is
  `claude --bg --model {model} --name {name} -- "/execute-naru-task {id}"`
  (`{model}` is picked per task by the model router, naru task 2683, see
  *Model router* below; `opus` when it is off or fails)
  (naru task 2394; `"execute naru task: {id}"` until then),
  so by default the name reaches `claude --bg` as `-n/--name` and the
  auto-dispatched session shows up identifiably (prompt box, `/resume` picker,
  terminal title, Agents sidebar) instead of generically, running as plain
  Claude Code on Opus with no agent definition (naru task 2273: a trial of
  plain runs against supervised ones found them faster and cheaper). The
  prompt is the slash command of the `execute-naru-task` library built-in
  skill — the task lifecycle (claim, the work loop, notes, `naru ask`, end
  done or parked, never `in_progress`) — which Naru seeds to
  `~/.claude/skills/execute-naru-task/SKILL.md` before every spawn, never
  overwriting a file already there. Until
  then the default was `--agent supervisor` (mesa task 1075), and a template
  that still names it keeps working: Naru seeds the `supervisor` library
  built-in to `~/.claude/agents/supervisor.md` before every spawn
  (`docs/library.md`) — only that definition carries the rule of writing a
  `checkpoint-task-<id>` artifact past 120k tokens of context
  (`docs/cost-guard.md`), so a plain session writes none and is never relayed.
  Deriving the
  name is still Naru's job, not the template's: a template chooses whether to
  pass it. Claiming the task before the spawn closes
  the race window between dispatch and the agent's own task pickup step, so a later tick can't double-dispatch the same task while the
  agent is still starting up. A project with no `local_path`, or a stale one
  (the folder no longer exists), is skipped, matching the agents endpoint.
- **An `in_progress` task that has subtasks is an *umbrella*, not a worker,
  and does not count toward its project's limit** (mesa task 570). Before this
  rule, one epic parent held `in_progress` to "represent" its open children
  stopped the entire project from ever being dispatched again — the board
  looked correctly populated with `todo` work, nothing moved, and nothing
  anywhere said why. "Busy" is therefore counted over `in_progress` **leaves**
  (a task that is nobody's parent), not any `in_progress` row.
  - A project that still has room under its limit (counting only leaves)
    stays dispatchable, but while any of its `in_progress` tasks are
    umbrellas the pick narrows: `Store::next_subtask(&parent_ids)` instead of
    `Store::next_task(Some(project))`. `next_subtask` walks a recursive CTE
    over `parent_id` (descendants at any depth, the parents themselves
    excluded) and applies the *same* `todo`-and-not-blocked rule and the same
    priority-then-id ordering — both queries share the `BLOCKED_EXPR` /
    `PRIORITY_RANK` consts in `src/core/store.rs`, so they cannot drift on
    what "actionable" means.
  - So an open umbrella unblocks **its own children and nothing else**: the
    watcher never starts unrelated work alongside a parent someone is still
    holding. An umbrella whose subtree holds nothing actionable leaves the
    project parked exactly as before, which is the conservative half of the
    rule — the exemption is scoped to what the umbrella is for.
  - **The watcher only ever claims an actionable *leaf*.** Whatever the pick
    (`next_task` or `next_subtask`), `deepest_actionable` walks it down to
    its top-ranked actionable descendant first. This is what holds the
    at-most-`limit`-agents-per-project line, and it is not optional: claiming
    a task that still has actionable subtasks would make that very task read
    as an umbrella one tick later, and the watcher would spawn one *extra*
    agent onto one of its own children in the same repo, over the limit. An
    epic is therefore dispatched only once its subtree is exhausted — the
    roll-up moment its acceptance describes — and while it holds that claim
    its (now-empty) subtree counts toward the project's limit, exactly like
    an ordinary busy leaf.
  - The dispatched child is itself a leaf, so it counts toward the limit on
    the next tick like any other leaf.
  - Residual, inherent to the "status, not liveness" signal above: a *new*
    subtask created under an already-`in_progress` task mid-run turns that
    task into an umbrella, so the next tick dispatches the new child
    alongside whoever holds the parent — when nobody holds a *claim* on it
    (an owned parent is the next bullet's case). That is the feature the ticket asked
    for; it is only surprising if the parent was a leaf when its agent
    started. An agent that means to orchestrate its own children takes the
    `backlog` opt-out below rather than racing the tick.
  - **A claimed umbrella's subtree is its holder's** (naru task 2660). The
    `next_subtask` walk never descends through an `in_progress` task with an
    owner (a live claim, `docs/claims.md`), at any depth, so a `todo` subtask
    a supervisor creates under the task it holds is never dispatched to a
    second agent — the race that put two supervisors on task 1885. Only an
    *unowned* `in_progress` parent (a plain status flip) fans out; releasing
    the claim (`naru task release`) hands the subtree back to the watcher. A
    project whose every umbrella is claimed dispatches nothing, exactly like
    an exhausted subtree — so a holder that dies without releasing wedges its
    subtree until someone releases or closes the claim; `stale_claims` is the
    signal for that. Regression:
    `api::tests::queue_watcher_tick_skips_subtasks_under_a_claimed_umbrella`.
  - Regressions: `api::tests::queue_watcher_tick_dispatches_subtask_under_in_progress_parent`
    (whole lifecycle: first child dispatched, siblings and unrelated tasks
    wait, exhausted subtree does not fall back, closing the umbrella resumes
    whole-backlog dispatch) plus
    `core::store::tests::next_subtask_scopes_to_descendants_shares_next_task_rules`,
    and the same lifecycle end-to-end in `scripts/queue-watcher-check.sh`.
- **`backlog` is the agent-side opt-out, and the only one** (mesa task 613).
  Both picks filter `status = 'todo'`, so a `backlog` task is invisible to the
  watcher on either path — an agent that authors tasks it intends to dispatch
  itself (a planner writing stories, any agent creating subtasks mid-run)
  creates them `--status backlog` and flips each to `in_progress` at the
  moment it hands the work out. Left as `todo`, they are simply unclaimed
  work in a project the watcher serves, and it will dispatch one within a
  tick — correctly, by its own rule — unless they sit under a task the
  agent holds a claim on (above). Note what does *not* help: a claim on the
  new task itself does not gate dispatch (`next_task` only ever returns
  `todo` rows, so the claim is already invisible to it), and `updated_at`
  freshness is not consulted at all. Regression:
  `api::tests::queue_watcher_tick_never_dispatches_backlog_tasks` (both picks,
  plus release-to-`todo` dispatching normally, so the opt-out is proven to be
  the status and nothing else).
- If `spawn_bg` fails (the `claude` CLI missing or erroring), the claimed
  task is reverted back to `todo` so the project isn't wedged — an
  unrecoverable spawn must not silently stop that project from ever being
  picked up again.
- **The project folder is marked trusted before every spawn** (naru task
  2570). Claude Code refuses a folder it has never been told to trust
  ("Workspace not trusted"), which used to land every new or moved project in
  the inbox until someone edited `~/.claude.json` by hand. So
  `dispatch_task_session` first sets
  `projects[<canonical local_path>].hasTrustDialogAccepted = true` in Claude
  Code's config (`core::claude_trust`: `$CLAUDE_CONFIG_DIR/.claude.json`
  when that is set, else `$HOME/.claude.json` — the file the spawned `claude`
  reads, since it inherits the server's environment), creating the entry or
  the file if missing. The edit carries every other key and value over as its
  original text in its original order, writes a temp file and renames it over
  the original only if a re-read shows nothing changed meanwhile (else it
  starts over, up to five times), writes nothing when the flag is already
  set, and never touches a file it cannot parse. The temp file is created
  with the original's mode, and a symlinked config is edited where it points.
  `/`, `$HOME` and any folder above `$HOME` are refused.
  Each write is one `queue-watcher: task N: marked <path> trusted` line on
  the server's stderr. A spawn refused as untrusted anyway is trusted again
  and retried once; only a second refusal is a failed spawn (below). The
  trust step is best effort: a failure is logged and the spawn goes ahead.
  Regressions: `core::claude_trust::tests`,
  `api::tests::queue_watcher_tick_trusts_the_project_folder_and_retries_an_untrusted_spawn`.
- **A failed spawn is reported once and backed off** (mesa task 1338; the
  backoff became time-based in mesa task 1477). Seen
  live: every spawn for a task failed with "Workspace not trusted", and the
  watcher claimed and reverted it on every tick, forever, with the error only
  on the server's stderr.
  - The failure files an inbox alert (kind `task-summary`, so the
    inbox-watcher never triages it; author `queue-watcher`; against the task,
    through the same `Store::create_inbox_item` the reaper uses) naming the
    task id, the project folder the spawn ran in and the error text —
    ANSI escapes stripped and cut to 2 KiB, the same text serving as the
    dedup key. **One per `(task, error text)`**: the same task failing again
    with the same error files nothing new, a different error files one. A
    filing that fails is tried again on the task's next failure.
  - A `supervisor` definition that cannot be seeded before the spawn is a
    failed spawn in every respect (reverted, backed off, alerted) — it used
    to skip the task and leave it `in_progress` with no agent, wedging the
    project's slot.
  - **Backoff rule:** `AppState::todo_spawn_failed` records the task id with
    its `updated_at` as it stands *after* the watcher's own revert, and the
    tick passes the task over while its `updated_at` still reads that value
    **and** the backoff window since the failure is still open
    (`spawn_backed_off`, a pure function over an `Instant`). The window is
    2 minutes for the first failure and doubles per consecutive failure
    (2, 4, 8, 16), capped at 30 minutes (`spawn_backoff_window`); when it runs
    out the task is retried by a later tick with no write, and a failure that
    repeats restamps the instant and bumps the count (the alert dedup is
    untouched, so the same error files nothing new). The alert says the
    watcher will retry automatically in about the first window. Any later
    write by anyone — a person or agent touching the task, e.g. `mesa task
    update <id> --status todo` once the folder is trusted — moves `updated_at`
    and makes it eligible at once, on the next tick; a successful spawn drops
    the entry. The comparison is on the text timestamp, which has one-second
    resolution, so a write in the same second as the revert goes unnoticed.
  - **A backed-off task never wedges its project.** Both picks take an
    exclusion list (`Store::next_task_excluding` / `next_subtask_excluding`;
    the plain `next_task`/`next_subtask` are the same queries with an empty
    one), so the tick moves on to the next actionable task. The deepest-leaf
    walk skips backed-off tasks too, and a task whose only actionable
    subtasks are backed off is still a batch — it is skipped for that tick
    rather than claimed, so the umbrella rule above holds.
  - In memory, like `inbox_dispatched`, and not persisted: a `serve` restart
    retries every such task at once (and may alert once more). Not pruned — one
    small entry per task whose spawn has failed.
  - Regressions: `api::tests::spawn_backed_off_holds_only_while_updated_at_is_unchanged`,
    `api::tests::spawn_backoff_window_doubles_and_is_capped`,
    `api::tests::queue_watcher_tick_alerts_once_and_backs_off_a_failed_spawn`,
    `api::tests::queue_watcher_tick_never_claims_a_batch_whose_subtasks_are_backed_off`,
    `api::tests::queue_watcher_tick_treats_a_failed_definition_seed_as_a_failed_spawn`,
    `api::tests::spawn_error_text_strips_escapes_and_caps_the_length`,
    and the spawn-failure blocks at the end of `scripts/queue-watcher-check.sh`
    (the last one runs with `MESA_WATCH_TODO_SPAWN_BACKOFF_MS=600` and asserts
    an untouched task is retried, the alert still filed once).
- **A project's occupied slots are `max(in_progress leaves, live-work
  sessions)`** (mesa task 802). The second signal is the number of `claude`
  sessions whose `cwd` is under this project's `local_path` (the same
  `agents::is_under` the agents endpoints use) that hold a live shell child or
  a live subagent — `pid.is_some() && liveShells + liveSubagents > 0`,
  `docs/agents.md`. Upstream buckets a session `done` as soon as its turn ends,
  while the Bash call that turn started is still running; Naru believed it, and
  filled the slot with a second agent in the same checkout. The session list is
  fetched **before** the store lock is taken — it is a `claude` shell-out, and
  holding the lock across it would freeze every other request.
  - **`max`, not a sum.** A session working a genuinely `in_progress` leaf is
    both signals at once, so adding them would count it twice and halve the
    effective limit.
  - The signal is deliberately **one-directional**: live work can only
    *withhold* dispatch, never authorize it. So a failing `claude agents`
    **fails open** — it `eprintln!`s and counts as *zero* live sessions rather
    than skipping the tick, because a broken liveness probe must not park the
    watcher, and the task-status half still stands on its own.
- Residual risks, both inherent to the two signals above:
  - Task status is a **status**, not a liveness check: if a dispatched agent
    crashes before finishing, its task stays `in_progress` and that project
    goes quiet until someone edits the row — though the tick's own
    `next_task` call now *reports* it: its no-actionable-task payload carries
    a `stale_claims` count of `in_progress` tasks nobody has renewed a claim
    on for an hour, and `mesa task list --stale-claim-minutes N` names them
    (`docs/claims.md`). Nothing is released automatically; the row still
    needs an explicit `mesa task release`.
  - A genuinely long-running background shell (a `sleep`, a watch loop, a
    server an agent left running under its session) parks that project's slot
    until the process exits. That is intended — there really is work in
    flight, and the alternative is a second agent in the same checkout — and
    unlike a stuck `in_progress` row it is **self-clearing**: the slot frees
    itself the moment the process dies, with no db edit. Killing the agent (or
    just its shell) is the escape hatch.
- **Lowering the limit never touches in-flight work.** The config is read at
  the top of every tick, but a lower value only narrows how many *new* tasks
  the tick is willing to pick — an already-`in_progress` leaf stays
  `in_progress` regardless. If the current leaf count is already at or above
  the (now-lower) limit, the tick simply dispatches nothing new until enough
  of them finish to drop the count back under it.
- **A dispatched session is stopped once its task is no longer `in_progress`**
  (mesa task 1057). The watcher used to only ever *start* agents: a session
  whose task closed sat idle for hours holding a worktree, a simulator and a
  context window, and nothing but a person noticing ever ended it. So each
  successful dispatch records the short job id off `claude --bg`'s
  `backgrounded · <id>` receipt against the task it was started for
  (`AppState::todo_dispatched`), and a second loop — `todo_reaper_tick` —
  reaps them.
  - Each pass reads the task and looks the job up in one unfiltered
    `claude agents --json` listing (`reap_verdict` is the whole decision, a
    pure function of the two). `in_progress` is the one status that means
    "still mine"; `done`, `cancelled`, a task pushed back to `todo`/`backlog`
    and a deleted task all mean the agent is finished with what it was
    started for. A row with no `pid`, or a job the listing no longer names, is
    simply forgotten — there is nothing to stop. Anything else live is
    `agents::stop(job_id)`, i.e. `claude stop <id>` through the same binary
    (and the same `MESA_CLAUDE_BIN` seam) the spawn went through.
  - **A `busy` session is left for the next pass**, never stopped. An agent
    that has just closed its task is usually still writing its closing report
    or its inbox summary, and cutting that off would lose the very thing the
    run was for.
  - **A closed task whose session still has live work is logged, then
    waited out** (mesa task 1191, made routine by 1490). A session holding a
    live shell child or a live subagent after its task closed — a dev server
    it started, a check script, a delegate still writing — is not stopped on
    that pass: the reaper notes the shell/subagent counts, keeps the entry and
    stops the session once the work has ended (and it is not `busy`), as
    above. The wait is capped: `REAP_LIVE_WORK_GRACE` (10 minutes, from the
    pass that first saw the work) after which it is stopped anyway. This is
    routine and files **nothing** by itself: one line goes to the **reaper
    log**, `logs/queue-reaper.log` under Naru's home directory (`~/.naru`, or
    `~/.mesa` on an install that still has it — beside `config.json` and
    `workspace/`), written when the work ends, one per event:
    `<UTC time> task=<id> session=<job id> reason=closed|re-dispatched
    still_running="<n> shell(s), <n> subagent(s)" outcome=<how it ended>`,
    where the outcome is `finished within the grace; session stopped`,
    `finished; session ended on its own`, or `still running after the grace;
    force-stopped`. Only that last outcome files an inbox alert (kind
    `task-summary`, author `queue-reaper`, against the task) — saying the work
    was cut off and naming `claude attach <id>`. A task deleted in the
    meantime has nothing to file against, so nothing is filed (one stderr
    line) and the grace still runs. A log that cannot be written is one stderr
    line, never a failed pass.
  - **An `in_progress` task is not left alone blindly** (mesa task 1191).
    The watcher's dispatch reads task status, not the session, as the "in
    process" signal, so a dispatched agent that died or wedged used to leave
    its project quiet until a person noticed. The reaper now acts on the
    first and reports the second:
    - a session that is **gone** (listed with no `pid`, or unlisted for
      `REAP_ABANDON_GRACE` = 60s after the dispatch, since a job `claude
      --bg` has only just backgrounded may not be listed on the very next
      pass) is **re-queued** (naru task 1697): a task still `in_progress` with
      no claim (`owner` null) is set back to `todo` through the store, so
      auto-dispatch resumes, and the dispatch is forgotten. No inbox alert —
      one line goes to the reaper log instead, `<UTC time> task=<id>
      session=<job id> reason=session-died outcome=re-queued to todo (attempt
      n/2)`. The count is per task, in memory (`AppState::todo_requeued`),
      capped at `REAP_REQUEUE_MAX` = 2: the next death **parks** the task in
      `backlog` and files one `task-summary` alert (author `queue-reaper`) that
      the session died that many times, so a task that kills every agent is not
      retried forever (the park alert is best-effort: a failed filing is one stderr line, not retried, since the task already sits in backlog). The re-queue only happens while the dead session's entry is still current — not superseded by a relay or re-dispatch since the pass's snapshot — and removes that entry under the same lock. The count is dropped when the reaper next sees the task
      not `in_progress` (closed, deleted, moved by hand) and when it parks. A
      task with a claim held, a task that left `in_progress` meanwhile (just
      forgotten), or a failed status write keeps the old behaviour: one alert
      saying the loop is stalled until the task is moved (e.g. `mesa task
      update <id> --status todo`), then the dispatch is forgotten;
    - a session that is listed, alive, not `busy`, with no live work, and has
      been so **continuously** for `REAP_STALL_AFTER` — the same
      `STALE_CLAIM_MINUTES` (60) hour `task next`'s stale-claim diagnostic
      uses; the clock resets whenever it is seen busy or with live work —
      **parks** the task (naru task 2400): an agent idle that long has
      usually finished and is waiting on the person (a release tag, an
      answer), and its `in_progress` would otherwise hold the project's queue
      slot. The task goes to `backlog` with its claim dropped and a task note
      saying why, one alert per job id says the same, and the next pass stops
      the idle session as for any task that left `in_progress`. When the
      task has an open `question` ask (naru task 2818), the note and alert
      also name it — its id, the first line of its body cut to 120
      characters, and `naru ask answer <id>` then re-queue — and, when a live
      session is current, one live result says the task was parked (waiting
      on a question, or with nothing running); both happen once, at the park. If the task
      moved meanwhile or the write fails, the old alert (the agent looks
      stalled, `claude attach <id>`) is filed instead and the entry kept.
    - **Stall sentinel** (naru tasks 1953, 2985; `sentinel_tick` in
      `src/api.rs`, called from the reaper pass *before* its empty-map
      return). It covers every live session that owns an `in_progress` task:
      each such task's `owner` (a session uuid) plus every non-superseded
      dispatch whose task is `in_progress` (matched by job id, or `run_id`
      for a `run:<id>` job), de-duplicated by uuid. Nothing covered means
      nothing is listed, no `claude` shell-out. The listing is the fresh
      `agents_cache` entry or `agents::list_panel()` (it includes `naru run`
      rows); a session with no live row is skipped — the reaper and the
      stale-claim sweep own dead sessions.
      A session is **active** while it is `busy`, holds a live shell or
      running subagent, or any watched file is newer than the last pass saw:
      its own transcript, its subagents' transcripts, the task's worktrees
      (`<local_path>/.claude/worktrees/t<id>-*` and each worktree's git
      index mtime, no recursion). Activity clears the idle clock, the nudge
      and both flags. Otherwise it is idle, and the clock runs against
      `watchers.stall-minutes` (default 20, `MESA_WATCH_TODO_STALL_MS` for
      gates). **Orphan signal:** a resumed `claude --bg` session keeps its
      job id and uuid but its row's `startedAt` moves to the resume time, and
      the subagents run in-process, so a subagent transcript last written
      before `startedAt` whose last record is not `end_turn` died with the
      old process (`agents::subagent_health`, 24 h look-back). While such
      orphans exist and nothing was re-dispatched since, the **short clock**
      applies: `min(stall-minutes, 5 min)`. The same rule keeps a dead
      subagent from reading as running (`agents::delegate_alive`): an orphan
      is never running, nor is one stuck on a pending `Bash` call past
      `cc::ACTIVE_SECS` while its session has no live shell and is not
      blocked on a person; it is listed `Finished`, not counted.
      The ladder: stage 1, for a `run:<id>` job, one `naru run send` naming
      the cause (the orphans and the resume time, else the silence) and asking
      it to report and continue (a `--bg` session has no direct nudge in v1).
      Stage 2, one more window later (at once when no nudge was possible),
      each once per episode and best-effort: one phone notification through
      `core::notify::send`; one inbox alert authored `queue-reaper`; and, on
      that filing, one open `question` ask on the task (skipped when one is
      already open) and, when a live session is current, one live result. The
      body names the task id, name, silence and job id (else the uuid's first
      8 characters) and, with orphans, the resume time and subagent names.
      Memory is `AppState::sentinel`, keyed by session uuid, rebuilt from the
      store each pass, so a serve restart only restarts the clocks. It never
      stops, kills, moves or re-dispatches anything; the Agents panel marks the
      row `stalled` (`AgentSession.stalled`).
    Each alert is fire-once through flags on the sentinel's in-memory entry,
    set only once the filing succeeded, so a failed filing is retried
    on the next pass.
    - **Stall alerts expire** (naru task 2400). Every reaper pass archives
      (outcome `report`, reason "its task left in_progress") each live
      `task-summary` by `queue-reaper` (or the older `todo-reaper`) whose body
      is a stall text — the watchdog's "has been silent for", the hour rule's
      "looks stalled", or "ended without closing task" — once its task is no
      longer `in_progress` (`Store::archive_stall_alerts`). Park, force-stop
      and other authors' items stay. The same call expires the sentinel's
      open stall ask (answer "expired: task N left in_progress", naru task
      2985), and the hour park never names that ask as the task's open
      question.
  - **Re-dispatching a task stops the session it supersedes**, at the moment
    of the spawn rather than on a reaper pass: Naru starting a second agent on
    a task says the first is finished with it, whatever the task's status
    reads a moment later. The old entry is *marked* superseded rather than
    dropped, and forgotten only once its stop succeeds — a job dropped on a
    stop that then failed would be both unstopped and untracked. A superseded
    entry is what the reaper reads as a closed task, since the task itself is
    `in_progress` again under the new session.
  - **The cost guard may relay a dispatched session** (mesa task 1527,
    `docs/cost-guard.md` "The relay"): under `--watch-cost`, a session in this
    map that passes the context ceiling with a `checkpoint-task-<id>` artifact
    on its still-`in_progress` task is `claude stop`ped and re-dispatched for
    the same task through the same spawn as the dispatch above
    (`dispatch_task_session`); the old entry is marked superseded *before* the stop (so a reaper pass in
    the window never reports the stopped session as dead) and swapped for the
    new job in one lock scope; if the stop or the spawn fails it is
    un-superseded, so the reaper still reports the task as abandoned. The fresh session reads the checkpoint (`core::supervisor`).
  - Every shell-out is best-effort and off the store lock. A failing listing
    keeps every entry rather than forgetting sessions Naru can no longer see,
    and a failing stop keeps its entry so the next pass retries. A pass with
    an empty map returns before any lock and spawns no process at all.
  - The map is **in memory**, like `inbox_dispatched` and the cost guard's
    `cost_stopped`, and deliberately not persisted: a `serve` restart forgets
    the sessions spawned before it, which leaves them to be stopped by hand
    — and forgets the three alerts above with them, so a session dispatched
    before a restart is neither reaped nor reported. A replacement `queue-watcher` template that prints no `backgrounded · <id>`
    receipt records nothing and so leaves nothing to stop — the same
    limitation the attach pane already has. (A multi-line **script** template
    is not that case: its stdout is read exactly as an argv command's is, so
    a script whose last line is `claude --bg …` still hands Naru the id.)
  - The reaper runs on its own `WATCH_TODO_REAP_TICK` (20s) interval loop,
    started alongside the dispatch loop under `--watch-queue` — so a closed
    task's session ends well inside a minute. It served `--watch-inbox` too
    from mesa task 1192 until naru task 1691 made the inbox triage a
    self-exiting `naru __job` with no session to stop
    (`docs/inbox-watcher.md`); `DispatchTarget` has only the task variant now. It shares `MESA_WATCH_TODO_TICK_MS` rather than adding a seam of
    its own — the two loops are one feature.
  - Regressions: `api::tests::todo_reaper_tick_stops_a_dispatched_session_once_its_task_closes`,
    `api::tests::queue_watcher_tick_stops_the_session_a_re_dispatch_supersedes`,
    `api::tests::todo_reaper_tick_logs_live_work_and_alerts_only_when_it_is_force_stopped`,
    the two other `todo_reaper_tick_reports_*` tests and the six
    `reap_verdict_*` unit tests, plus the reaper block in
    `scripts/queue-watcher-check.sh` end-to-end.
  - **The close guard** (mesa task 1515) is the reaper's mirror on the agent's
    side: `naru task update <id> --status done` run inside a Claude Code
    session (`CLAUDE_CODE_SESSION_ID` set and non-empty) is refused —
    exit 1, `conflict` — while that session's own work is still running,
    because the close is exactly what lets the reaper stop the session and cut
    that work off. CLI only (not `receipt::update_task`, not the API), and only
    for a close of a task that is not already `done`; no env var means no probe
    and byte-identical behaviour. The probe is `agents::close_blockers`
    (`agents::list_all()`, the row whose `session_id` matches: its live shells
    and running subagents) and **fails open** — a probe error, no matching row
    or a probe that has not answered in 5s (one stderr line) allows the close;
    a row with no pid still has its subagents judged, only the shell half needs
    the pid. The caller itself is excluded: a shell child
    that is an ancestor of the `naru` process (the `zsh -c` running this very
    call) and a subagent whose transcript ends on a pending `Bash` call
    containing `task update`, the id being closed and `done` as whole words (a
    subagent running *this* close; a sibling updating another task still
    blocks, since the reaper kills the whole session). The refusal lists
    each blocker on its own line (subagent id/type/description with
    `TaskStop <id>`, the id without the transcript's `agent-` prefix; shell
    pid/command — the command after `eval` in Claude Code's snapshot wrapper —
    with `KillShell`/`kill <pid>`) and ends
    with the way out: `--force "<reason>"` (required, non-empty) closes anyway.
    Every refusal and every forced close (one where the probe would have
    blocked) is one line in `logs/task-close-guard.log`, beside the reaper log:
    `<UTC> task=<id> session=<sid> outcome=refused|forced still_running="<n>
    shell(s), <n> subagent(s)" reason="<reason>"`; a log that cannot be written
    is one stderr line, never a failed command. Covered by the close-guard block
    in `scripts/queue-watcher-check.sh` and the `close_*`/`a_subagent_running_*`
    unit tests in `src/core/agents.rs`.
- The tick cadence is a fixed internal constant (`WATCH_TODO_TICK`, 60s), not
  user-configurable. `MESA_WATCH_TODO_TICK_MS` overrides it, a test-only seam
  (mirrors `MESA_CLAUDE_BIN`) so `scripts/queue-watcher-check.sh` isn't stuck
  waiting a full tick per assertion. `MESA_WATCH_TODO_SPAWN_BACKOFF_MS` is
  the same kind of seam for the failed-spawn backoff's 2-minute base
  (`WATCH_TODO_SPAWN_BACKOFF`); the 30-minute cap is fixed.
- The flag is propagated through the web UI's **Restart Server** action the
  same way `--lan` is: `serve`'s post-shutdown relaunch re-execs the binary
  with `--watch-queue` appended when it was set, so restarting the server
  never silently turns the watcher off.
- The flag can also be a config key (mesa task 1621): `serve.watch-queue` in
  `~/.mesa/config.json`. The loop always runs and each tick checks whether the
  watcher is enabled (the flag if given, else the config read fresh), so
  Settings → System → Server toggles it live, within a minute (its tick; the reaper never stops running, so a session dispatched before the switch went off is still reaped); `--watch-queue=false`
  forces it off for a run. See `docs/config.md` "Serve".
- Gate: `scripts/queue-watcher-check.sh` (flag on/off, dispatch + claim,
  at-the-limit skip, path-less/stale-path skip, spawn-failure revert, a
  failing spawn tried once per task and alerted once while the pick moves on
  and a touch after the fix dispatching it,
  archived-project skip + unarchive-resumes-dispatch, umbrella
  subtask-dispatch lifecycle, a configured `queue-concurrency` filling to the
  limit in one tick and picking up the next task once one finishes, a real
  process holding a real shell child parking the slot until it is killed, and
  the fail-open path where an erroring `agents` probe still dispatches)
  against a stub `claude`
  binary — plus the reaper (a dispatched session left alone while its task is
  in_progress and while it is still `busy`, stopped exactly once when its task
  closes, the old session stopped when a task goes back to `todo`, and a
  session that dies with its task still `in_progress` put back to `todo`
  with a log line and no alert, parked in `backlog` with one `queue-reaper`
  alert after two such re-queues, and only alerted when the task holds a
  claim) — no CLI surface of its own beyond the `serve` flag, matching the
  agents surface's "no `mesa agent` CLI" precedent.

## Stale-claim sweep (naru task 2033)

Every reaper pass (whatever the watcher switches say) looks for a task that is
`in_progress`, claimed, and whose claim **and** last write are at least
`watchers.stale-claim-minutes` old (default 30, clamped 1..=1440, hand-edited
in `config.json` only, no Settings field). If `claude agents` and the `naru run`
jobs show no live session on it (session id equals the owner, the panel ties it
to the task, or it is one of the watcher's own live dispatches), the task goes
back to `todo` with the claim dropped, gets a note, and an `ask` row tells the
live agent. A task with subtasks is left alone, an unlistable `claude` skips
the pass, and the change is re-checked under the store lock. Gate:
`scripts/queue-watcher-check.sh`.

## Run profile (naru task 2647)

A reaper pass that finds a dispatched task `done`, in a project with a run
profile, and a commit citing the task, restarts the project's dev server once
and reports the health check as a task note and a live result. Everything
about it is in `docs/run-profile.md`.

## Model router (naru task 2683)

Before `dispatch_task_session` spawns a task's session, a tool-less Haiku call
picks the model (`haiku`/`sonnet`/`opus`/`fable`) from the task text and fills
the template's `{model}`; any failure, the switch `watchers.model-router: off`,
or a saved template without `{model}` means `opus` and no call. A re-dispatch
or a cost-guard relay reuses the logged decision. `forget_dispatch` and a failed
spawn log each decision's outcome. The live voice agent is never routed. Full
rules, the rubric and the log format: `docs/model-router.md`.
