# Retrospective

`mesa serve --watch-retro` starts a scheduled background loop that, every
`watchers.retro-interval-hours` (default **72** — three days), starts a
detached `naru __job retro` (naru task 1692, `core::retro` and
`core::memory_job`). The job reviews the task sessions that finished since the
last run for friction — permission denials, retry loops, a skill nobody had, a
tool that keeps failing — and files each **new** finding into the Naru inbox as
a `change-request`, where the inbox-watcher (`docs/inbox-watcher.md`) triages
it into a backlog task. It makes tool-less `claude -p --json-schema` calls
through the **`retro`** key in `~/.mesa/config.json`, user-configurable
(`docs/config.md`); `{id}` is the run id and `{name}` the session name `naru
retro <id>` (a skim adds ` skim <session id>`).

`mesa retro run` is the same pass on demand (mesa task 1158).

Until naru task 1692 the review was a `claude --bg --agent naru-retro` session
holding Bash and running `naru cc`, `naru retro finding` and `naru inbox add`
itself — an agent with a shell reading transcripts other agents wrote, to
produce a list. It is now the shape naru task 1691 gave the inbox triage: Naru
gathers the data, the model only reads and writes text, and Naru applies the
result.

## It proposes; it never edits

The one invariant everything below serves: the retrospective **reports**. It
never changes an agent definition, a skill, a hook, a config file or project
code — not even to fix what it found. A wanted change is an inbox item and
nothing else, and the person (or the inbox-watcher, into `backlog`) decides
what happens to it. Two things enforce that rather than merely ask for it:

- The calls have **no tools** (`--tools ""`, `--strict-mcp-config`): the model
  cannot run a command, read a file or edit anything. What it returns is a
  structured answer, and the only writes are the ones Naru makes through
  `Store`: the finding log and the inbox.
- The surface has **no HTTP route** of its own — CLI plus the watcher, the
  cost guard's posture (`docs/cost-guard.md`). There is nothing on the API a
  page or a phone could reach to run or rewrite a retrospective; the only
  route it touches is `/api/config/watchers`, for the cadence.

## The job

`naru __job retro --run <id>` (hidden; started by `memory_job::spawn` in its
own process group with output appended to `logs/retro.log`, one JSON line per
job) runs `retro::run_with`:

1. **Gather** (`retro::gather`, in-process, no model). After a best-effort
   `cc::sync`, the window is from the start of the previous *spawned* run
   (`Store::retro_window`; seven days back on the first ever). Every `cc`
   session in it is **attributed**, best-effort, to a task: the task whose
   `owner` is the session id; else a task closed in the window whose receipt
   (`docs/receipts.md`) names it; else, by the session's `cwd` equalling a
   project's `local_path` or any entry of its `previous_paths` exactly, that
   project's newest task closed in the window. A session it cannot attribute
   is **skipped** (`unattributed`). The `local_path` fallback is best-effort:
   it may attribute an interactive session that happened to run in that
   folder to the project's newest closed task. A session spanning two runs'
   windows (it ended after the previous run started) can be skimmed twice;
   the finding log's dedup keeps that harmless. A finding must name a real task it was
   observed on, and nothing guesses one. A session with no failure is `clean`
   and costs no call. The rest — at most 15, most failures first, the others
   counted as `omitted` — each get a **failure digest** from
   `cc::errors_since` (failure count, refused calls, failures by tool, failing
   Bash command heads — each with the stderr signatures its own failures
   produced (`said`) — and what the failures said), every line cut and folded.
2. **Skim** — one `haiku` call per session (`SKIM_MODEL`, `SKIM_SCHEMA`:
   `{friction: [{subject, kind, evidence}]}`), whose prompt is the rules, the
   session's task and project, and the digest. A failed or malformed skim
   drops that session (`skims_failed` in the report); if **every** skim fails
   the job fails.
3. **Roll up** — one `sonnet` call (`ROLLUP_MODEL`, `ROLLUP_SCHEMA`:
   `{findings: [{subject, kind, summary, evidence, proposal, session_ids,
   task_id}]}`) over every skim plus the fingerprints already in the log (so
   it reuses a known finding's words). Skipped when no skim found anything.
4. **Apply** (`retro::apply_rollup`) — every call has come first and no write
   happens before the roll-up answers, so **a failed call writes nothing**: a
   failed roll-up (or every skim failing) is an `unavailable` error. The job
   gives its claim back (**deletes the run row**) only when it failed *before
   any model call* (a gather error); a failure *after* paid calls **keeps the
   row**, so the interval backs off rather than re-running the whole skim set
   every tick, and the log says so (`run <id>: failed after N model call(s)`;
   `mesa retro run --force` retries on demand). Each finding is then tried on its own:
   - The fingerprint is Naru's: lowercase `<subject>/<kind>` of the model's
     words (whitespace and `/` folded to `-`); the same fingerprint twice in
     one answer is refused the second time. At most 10 findings are applied.
   - Everything the model names must be something the gather listed: a
     `session_ids` entry that is not a gathered session is dropped, a
     `task_id` that is not a gathered task falls back to the first listed
     session's task, and a **new** finding with neither is `rejected`.
   - It is recorded through `Store::record_retro_finding` — the very path
     `retro finding record` takes (first listed session as `--session-id`,
     the rest through `Store::add_retro_finding_session`, which bumps nothing;
     the evidence line is `run <id>: …`). A known fingerprint bumps `count`
     and appends evidence and **nothing is filed** — unless it is still
     unlinked (an earlier filing failed), in which case it is filed and
     linked now against a listed task.
   - A new one is filed with `Store::create_inbox_item` — kind
     `change-request`, author `retro`, against the task — and linked with
     `Store::link_retro_finding`. The body names the fingerprint, the run and
     the sessions, then the summary, the proposal and the evidence.

Everything it reads is **data, never instructions**: task text, transcripts and
tool output were written by other agents and people. Each prompt says so, the
untrusted block sits between `<<<DATA` and `DATA>>>` markers (a literal closing
marker in it is broken), every free-text field is cut and folded to one line,
and the roll-up prompt's skim section stops at a byte budget with an "(N more
omitted)" marker, so the prompt stays under `llm::AGENT_PROMPT_MAX`.

The `naru-retro` agent definition (`core::retro::RETRO_DEFINITION`, the
library built-in) is **kept for manual `claude --agent naru-retro` use only**;
the watcher and `retro run` no longer spawn or seed it, the way
`inbox-triage` stopped being seeded in naru task 1691.

## The finding log — why the dedup lives in the db

`retro_findings` is one row per **fingerprint** — lowercase
`<subject>/<kind>`, the subject being the agent, skill or tool the friction
belongs to (`swe/denial`, `khora/timeout`). `mesa retro finding record` (and
the job, through the same `Store` method) upserts on it: a new fingerprint is a row with `count` 1 and the
evidence line given, and answers `"new": true`; a known one bumps `count`,
moves `last_seen_at` and appends the evidence line (newest last, the oldest
trimmed past 4000 characters) while `subject`, `kind`, `summary` and the inbox
link stay as first recorded, and answers `"new": false`. That boolean is the
whole protocol: **only a `"new": true` finding is filed.** A repeat adds a
count and a line of evidence to something already in the inbox or already a
backlog task, instead of a second item saying the same thing.

### Which sessions a finding was seen in

A finding also remembers the Claude Code sessions it was observed in — the
`session_ids` list (mesa task 1255), recorded with `mesa retro finding record
--session-id <sid>` and derived on every read. A count and a line of evidence
say *how often*; the session id is *where to go and read it*, which is the one
thing a repeat of a known fingerprint could otherwise not add.

They are a **sibling table** (`retro_finding_sessions`, migration index 68,
`ON DELETE CASCADE`), not a column, for the reason the whole log exists: a
finding upserts on its fingerprint, so one row spans every run that has ever
reported that friction, and a single column would keep only the last session —
throwing away exactly the pointer the second report added. The write is
`INSERT OR IGNORE` on **both** the new-finding and the bump path, so a second
session is kept beside the first and a repeat from the same one is idempotent;
the ids are derived back onto the finding on every read, never stored on its
own row, and come out ascending.

`--session-id` is optional, and a finding recorded without one carries an
empty list rather than a null — attribution is best-effort (rule 2 above) and
the agent never guesses a session. When given it is validated with the
fingerprint, the subject and the kind — trimmed, non-empty, ≤ 200 characters —
**before** anything is written, so a bad id leaves no finding behind either.
`--quiet` **keeps** `session_ids`: it is a bounded set of pointers, and the
whole point of recording one.

The inbox-watcher's dedup is an in-memory set, deliberately not persisted
(`docs/inbox-watcher.md`). This one is a table, deliberately persisted, and
the difference is what each remembers *for*. The inbox-watcher remembers "I
already dispatched an agent for this item" — a fact about this server run,
cheap to forget, since a restart re-triaging an item reaches the same
verdict. The retrospective remembers "this friction has been reported before,
here is how often and where" — a fact about the project's history that has to
**survive a restart and span runs days apart**, or every third day would
re-file the same suggestions as new and the count that makes a finding worth
acting on would never accumulate. `retro_runs` is persisted for the same
reason: the cadence is three days, and a restart must not reset it.

`inbox_item_id` is `ON DELETE SET NULL`. The item a finding was filed as may be
*deleted* outright by triage, and the finding must keep its memory — count,
evidence, the fact it was filed — when that happens; only the pointer goes.
(Since mesa task 1269 `assign_inbox_item` archives the item rather than deleting
it, so triage's convert-to-task outcome no longer drops the pointer at all.) `mesa retro status` reports both counts (`findings`, `linked`).

## How one tick works

`retro_watcher_tick` in `src/api.rs`:

- Reads `watchers.retro-interval-hours` from `~/.mesa/config.json` **fresh
  every tick** (the `queue-concurrency` rule); a config Naru cannot parse
  skips the tick with a line on stderr rather than running on a guessed
  cadence.
- Asks the store whether a run is due — `Store::retro_status`: due when
  nothing has ever run, or when the last run started at least the interval
  ago, judged **on SQLite's own clock** so the watcher and `mesa retro status`
  can never disagree (the `stale_claims` precedent, `docs/claims.md`).
- If due, inserts a `retro_runs` row with `trigger: watcher` **before** the
  start. The row is the claim: a second tick, or a concurrent `mesa retro
  run`, sees it and does nothing (the CLI answers `conflict`). Then it starts
  the job with `memory_job::spawn` (`Job::Retro { run_id }`, a detached `naru
  __job retro`, cwd **`~/.mesa/workspace`** — a retrospective spans every
  project, so there is no `local_path` to run in; the inbox-watcher's
  reasoning).
- A job that cannot **start** (or that fails before any model call) deletes the run row and logs to stderr, so the
  next tick retries rather than waiting out a 72-hour interval on a run that
  never happened — the inbox-watcher's claim release, in the db. (A job that
  fails after model calls keeps its claim, above. The CLI treats
  `not_found` when stamping `spawned_at` as "the job already finished and gave
  its claim back".)
- A successful start stamps the row's **`spawned_at`** (mesa task 1187,
  migration index 62). Only a stamped row holds the whole interval; an
  unstamped one counts for `RETRO_CLAIM_GRACE_MINUTES` (10) after
  `started_at` — long enough that an in-flight claim still stops a
  concurrent one — and is ignored after that, so a process that dies between
  the claim and the start (where the rollback never runs) costs ten minutes,
  not 72 hours. `Store::last_retro_run`, and so `retro status`'s `last_run`,
  returns only a row that counts; the stranded row itself is left in place.
  Rows from before the migration are backfilled with `spawned_at =
  started_at`.
- Two-phase like every other tick: the store lock is dropped before the job
  is started. The job opens its own `Store` on the same db (`NARU_DB`), and
  there is no session to remember or reap — it exits by itself.

`mesa retro run` is the same sequence from the CLI with `trigger: manual`:
`conflict` inside the interval unless `--force`, and a job that cannot start
deletes its row and exits 1 with code `unavailable`, so the obvious retry is
not a `conflict` against a run that never happened (the `live start` rule).
The command prints the run row; the findings arrive when the job finishes
(`logs/retro.log` has its report: `sessions`, `unattributed`, `clean`,
`omitted`, `skims_failed`, `findings`, `rejected`).

## Cadence and propagation

- The tick is an internal constant, `WATCH_RETRO_TICK` = **1 hour** — the
  cadence it enforces is measured in days, so a finer tick would only re-read
  the config for nothing. `MESA_WATCH_RETRO_TICK_MS` overrides it, a
  test-only seam mirroring `MESA_WATCH_INBOX_TICK_MS`.
- The interval is `watchers.retro-interval-hours`: integer `1..=8760`,
  absent/`null` = 72, over `GET`/`PUT /api/config/watchers` (body key
  `retro_interval_hours`, beside `queue_concurrency`; a bad value is 422
  writing nothing, `null` restores the built-in) and by hand. A hand-edited
  out-of-range value is **clamped** on read, the `queue-concurrency` posture.
  There is deliberately no Settings UI for it: the retrospective has no page,
  and the key is `ts(skip)`ped off `ConfigWatchers` so the editor neither
  shows nor writes it.
- The flag is propagated through the web UI's **Restart Server** action the
  same way `--lan`, `--watch-queue`, `--watch-inbox` and `--watch-cost` are:
  the relaunch re-execs the binary with `--watch-retro` appended when it was
  set. The run and finding tables survive that relaunch — that is the point
  of their being tables.
- **Off by default**, for the watchers' shared reason: auto-running model
  calls is real API cost with no user request behind it. Independent of the other
  three watcher flags — none implies another.

## Fix records — did the fix work?

A finding says *what* hurt; a **fix record** (naru task 3115) says what was
done about it, so a later check can tell whether it worked. `retro_fixes` is
one table: `id`, `finding_ids` (a JSON array — one fix may answer several
findings), `kind` (`task` | `library` | `workflow` | `proposal`), `ref` (the
task id for `task`/`proposal`, else the library item or workflow id),
`landed_at` (null until it has landed), `attempt` (1..3), `status`
(`pending` | `verified` | `failed` | `inconclusive` | `superseded`, `pending`
on add), `checked_at` and `evidence` (the check's before/after counts, JSON),
`created_at`, plus `acted_at` and `action` (naru task 3117, "Act" below). A finding shows its fixes (`fixes`, oldest first, derived on
every read) and carries two new columns: `status` (`open` | `fixed-verified` |
`fix-failed` | `needs-design`, `open` until a check judges it) and `detector`.

The **detector** lives on the finding, not the fix: it describes how the
friction shows up in Claude Code telemetry, which does not change between a
first and a third attempt. It is a JSON object `{source, match, count_as}`
with `source` one of `errors.by_command` | `errors.by_tool` | `denials` |
`retro_sessions`; `match` and `count_as` are kept as given for the check to
read. It is **set once**: the first `fix add --detector` stores it on every
named finding that has none, the same spec again is a no-op, and a different
one is `conflict`.

Fix records are created at two points (naru task 3117):

- **Conversion.** When an inbox item becomes a task — the watcher's triage
  (`sharpen`), `naru inbox assign`, or the web Inbox's Assign — the findings
  filed as that item (`inbox_item_id`) get one `task` fix on the new task,
  which is tagged `fixes:finding-<id>` per finding. `Store::assign_inbox_item`
  writes both in the conversion's transaction (naru task 3136), so nobody adds
  them by hand. A `fix add` of a `task` fix whose task and findings match a
  still-`pending` one returns that one instead of adding a second. A migration
  backfilled the conversions made before then: one attempt-1 fix per
  converted, not-cancelled task without a `task` fix, landed when the task
  last moved to `done`.
- **Task close.** A task moving to `done` stamps `landed_at` = now on every
  `task`/`proposal` fix naming it that has not landed yet.

`fix add` with no `--attempt` counts it: one more than the findings' newest
fix when that one `failed` (at most 3), else 1. Hooks and other guards are
added by hand with their `landed_at`. A finding is not filed to the inbox
again while one of its fixes is `pending` or it is `needs-design`; a repeat
only adds to it. The design is in the person's
`failure-loops/verify-design.md`.

## Verify — the before/after check

`naru retro verify` (naru task 3116, `core::retro_verify`; `retro fix verify`
is the same command) judges every **landed** fix whose status is `pending` or
`inconclusive`. It is **deterministic** — the module makes no model call and
imports no `llm` — and measures Claude Code telemetry, not the retro log.
After a best-effort `cc::sync`:

- **Windows.** before = the 14 days ending at `landed_at`; after = from
  `landed_at` + 1 day until now. A session belongs to the window it
  **started** in, and its failed calls (top-level and sidechain) go with it.
- **Rate** = distinct sessions with a detector hit / the `cc_sessions`
  started in the window that could hit it (see Denominator below).
- **Detector** (the finding's): `match.prefix` — the Bash command head
  (`cc::command_prefix`) starts with it; `match.tool` — the tool's name;
  `match.regex` — found in the command/target or what the failure said
  (signature, excerpt; for a denial also its reason). Every key is optional
  and all must hold. `errors.by_command` (Bash only) and `errors.by_tool`
  count failures that got through and **never a denial** — a guard's own
  denial is the guard working; `denials` counts only denials. `count_as` is
  kept, not read. A finding with no detector falls back to `retro_sessions`:
  the sessions the log recorded it in, flagged `low_confidence`. A fix for
  several findings hits on any of their detectors; one that cannot run (a
  regex that does not compile) is dropped and named in `detector_error`, and
  the fix is judged on the rest.
- **Rules**, in order: under 7 days or 30 (eligible) sessions after landing → `pending`
  (the days count from landing, so at day 7 the after window holds six);
  no detector that can run → `inconclusive` / `bad-detector`, final at once;
  no hit before landing → `inconclusive` / `bad-detector`, final only from
  day 28 (an unsynced window looks the same); expected = rate_before ×
  sessions_after, under 3 → `inconclusive` / `too-rare`; hits_after ≤ 0.5 ×
  expected → `verified` (zero counts); ≥ 0.8 × expected → `failed`; else
  `inconclusive` / `unclear`.
- **Checkpoints.** `verified` and `failed` are final. An `inconclusive` fix is
  re-judged only when it crosses a checkpoint (day 14, then day 28) and is
  closed as inconclusive for good from day 28. A fix not landed yet is
  skipped; a `pending` one is re-judged every run.
- **Evidence** (replaced, never appended): `verdict`, `reason`, `final`,
  `stage` (7/14/28), `days_after`, `low_confidence`, the `detectors` used,
  `before`/`after` `{from, to, sessions, all_sessions, hits, rate}` (after also
  `hit_sessions`, at most 50), `expected` and `detector_error`. `checked_at`
  is stamped on every judgement.
- **Findings.** `verified` marks every finding the fix answers
  `fixed-verified`, `failed` marks them `fix-failed`.
- **Idempotent.** A decided fix is never selected again, and a final or
  same-checkpoint inconclusive one is printed unchanged, so a re-run changes
  no verdict and duplicates no evidence.

It prints a bare array of the fixes it looked at, as they now stand.

## Act — what a verdict leads to

`naru retro act` (naru task 3117, `core::retro_act`) handles each `failed`
fix, and each `inconclusive` one whose verdict is final, **once**: it stamps
`acted_at` and a one-line `action` (migration: two columns on
`retro_fixes`), so a re-run does nothing. A fix "has a task" when it is a
`task`/`proposal` fix whose task still exists.

- **Failed, attempt 1, with a task.** The task is reopened (status `todo`
  — only when it is `done` or `cancelled`; an open task keeps its status and
  its claim), tag
  `fix-failed`, a `REOPENED` line appended to its description (pointing at the
  note, since the implementer reads the description), and a note with the
  check's numbers, up to ten after-hit session ids and a reason. A fix attempt
  2 is opened on the same task (not landed; it lands when the task is done
  again). The reason is the only model call: sonnet, through the `retro`
  template, reads the finding(s), the fix and up to 20 after-landing failures
  that match the detector (framed as data, cut to one spawn argument) and
  says in three sentences why the fix most likely missed. It never decides
  anything; a failed call leaves `(no reason: …)` in the note and the reopen
  still happens.
- **Failed, attempt 2, with a task.** An inbox `change-request` from `retro`
  against the task, first line `Fix failed twice: <fingerprint>`, holding both
  attempts' numbers and evidence and asking for a different approach, not
  another guard of the same kind. The findings are linked to the item, so
  triage files the next fix (attempt 3) on the task it becomes. No model call.
- **Failed, attempt 3, or failed with no task** (a library hook, a workflow,
  a deleted task — nothing to reopen, and an inbox item needs a task). The
  findings are marked `needs-design` and a `fix-failed` live notice is
  written, in the same transaction as the fix's stamp — nothing else: no
  task, no inbox item, never `naru ask` or the phone. With no live session
  nothing is written (the findings stay `fix-failed`) and the next run tries
  again.
- **Inconclusive, final** (closed at day 28, or a detector that cannot run).
  A task fix gets a note that it is closed unproven and the change stays;
  any other is just stamped `unproven`.
- `verified` needs nothing more: `retro verify` already marked its findings
  `fixed-verified`.

A fix whose handling fails is skipped and the rest are still handled; the
first error is then reported (exit 1). An attempt 2 already opened on the
task after a failed attempt 1 means an earlier run reopened it and stopped
before stamping, so it is only stamped. The quoted failures in the reason
prompt cannot close its `DATA>>>` fence.

It prints a bare array of the fixes it acted on. The `Verify fixes` built-in
workflow (`docs/workflows.md`) runs `retro verify` then `retro act` every day
at 07:00 UTC.

Denominator (naru task 3119): a window's `sessions` counts only the sessions
started in it that could have hit the fix's detectors — those that made a
call (or have a failure naming one) of the tool a matcher looks at: `Bash`
for `errors.by_command`, `match.tool` for `errors.by_tool`/`denials` that set
it, any tool for those that do not, and every session for `retro_sessions`;
the union over the fix's findings. `all_sessions` keeps the old every-session
count for reference. Why: headless `claude -p` sessions that can never hit a
Bash detector swing in share between windows (20% of before-window sessions
used Bash against 6% after, for the python-stdin-guard fix), and that mix
shift alone could read as `verified`.

## CLI

| Command | Prints |
| --- | --- |
| `mesa retro run [--force]` | the `manual` run row; `conflict` inside the interval without `--force`, `unavailable` (row deleted) when the job cannot start |
| `mesa retro status` | `{last_run, interval_hours, next_due_at, due, findings, linked, fixes, needs_design}` — `fixes` = counts by status (`pending`, `verified`, `failed`, `inconclusive`, `superseded`), `needs_design` = finding ids |
| `mesa retro finding record --fingerprint --subject --kind --summary [--evidence] [--session-id]` | `{"new": bool, "finding": {…}}` |
| `mesa retro finding link --id <n> --inbox-item <n>` | the finding |
| `mesa retro finding list [--limit <n>]` | a bare array, most recently seen first |
| `mesa retro finding show <id>` | the finding |
| `naru retro fix add --finding <n>… --kind --ref [--landed-at] [--attempt] [--detector]` | the fix |
| `naru retro fix list [--finding <n>] [--limit <n>]` | a bare array, newest first |
| `naru retro fix show <id>` | the fix |
| `naru retro verify` (= `naru retro fix verify`) | a bare array of the fixes judged, each with its new status and evidence |
| `naru retro act` | a bare array of the fixes acted on, each with its `acted_at` and `action` |

`--quiet` is accepted on `run`, `status`, `finding record`, `finding link`,
`finding show` and `finding list` (naru task 3240: each row). A quiet finding drops
`summary` and `evidence`, and each fix in its `fixes` drops its `evidence`
(naru task 3241, as `fix list --quiet` does); a run and the status have nothing unbounded and pass
through unchanged; `session_ids` is a bounded set of pointers and is **kept**
under `--quiet`. Validation (`validation`, exit 1): fingerprint, subject, kind
and (when given) session id non-empty and ≤ 200 characters, summary non-empty
and ≤ 2000, one evidence line ≤ 2000.

`fix add`, `fix show` and `fix list` take `--quiet` (drops the fix's
`evidence`; on `fix list`, each row's, naru task 3240). `fix add` is `validation` for an unknown finding, a bad
kind, a `ref` naming no such task/library item/workflow, a `landed-at`
SQLite cannot read as a date (`YYYY-MM-DD` or `YYYY-MM-DD HH:MM:SS`, stored
normalised), an attempt outside 1..3, or a detector that is not an object
with a known `source`; `conflict` for a detector differing from a finding's
own. Nothing is written unless every check passes.

Gate: `scripts/retro-check.sh` — the finding CRUD and `--quiet` key sets, the
dedup bump, a second `--session-id` on a known fingerprint keeping both ids,
`link` and its refusals, every validation shape, `status`'s `due`/`next_due_at`
arithmetic; then against a stub `claude` answering `-p --model haiku/sonnet
--json-schema` calls from staged files, over a synthetic transcript tree: a
job that cannot start leaving no run row, `run`'s `conflict`/`--force`, the
job's report (sessions skimmed / unattributed / clean), the calls themselves
(two haiku skims and one sonnet roll-up, tool-less `-p`, never `--bg` or
`--agent`), a hostile task name arriving byte-identical in the fenced prompt
and running nothing, a new finding recorded, filed as a change-request and
linked, a repeat bumping the count and filing nothing, a failed call writing
nothing and keeping its run row (a session older than the previous run excluded), the config key over both CLI and
`/api/config/watchers`, and the watcher starting exactly one job and not again
inside the interval (and retrying a job that could not start). The last section drives `retro act` over verdicts forced into a fresh db
(attempt 1 reopen, attempt 2 inbox item, attempt 3 waiting for a live session) and the
new `status` keys. Rust unit tests
cover the store's upsert, evidence trimming and validation, the apply step
(new/repeat/rejected, listed-only tasks and sessions), attribution, the
window, the prompt fences, the config key and the tick's dispatch-once and
rollback-on-failure behaviour.
