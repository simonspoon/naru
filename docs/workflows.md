# Workflows (deterministic graphs of steps)

A **workflow** is a saved graph of typed steps that Naru runs in a fixed order.
It replaced diagrams (mesa task 1607): the diagram tables were dropped by
migration index 83 (`user_version` 84) and nothing was carried over, because
saved diagrams were stale and unused. A workflow is not a canvas of cards, it
is a DAG the **engine** walks — **the graph decides what runs, never an agent.**
The only model call anywhere is one `prompt` node's one synchronous call.

Source of truth: `src/core/workflow.rs` (validation and engine),
`src/core/store.rs` (rows and graph rules), `src/cli.rs` (`naru workflow`),
`src/api.rs` (routes and the watcher), `scripts/workflow-check.sh` (the gate).

## Model

| Table | Holds | Notes |
| --- | --- | --- |
| `workflows` | `id`, `project_id` (nullable, `ON DELETE CASCADE`), `name`, `description`, `enabled` (default 1, naru task 1633), timestamps | `name` is unique **case-insensitively across all workflows** (so the CLI and the voice agent can run one by name) and never a plain number (`<id\|name>` tries the integer first) |
| `workflow_nodes` | `id`, `workflow_id` (cascade), `kind`, `title` (≤ 200), `config` (JSON), `x`, `y`, timestamps | `kind` is fixed at creation; `config` is validated per kind |
| `workflow_edges` | `id`, `workflow_id` (cascade), `from_node`, `to_node` (both cascade), `branch`, `from_pin`, `to_pin`, `kind` (`exec`\|`data`, default `exec`) | a DAG: no self-edge, no cycle (data edges included) |
| `workflow_runs` | `id`, `workflow_id` (cascade), `trigger`, `input`, `status`, `steps` (JSON), `error`, `started_at`, `finished_at`, plus a store-only `owner_pid` | the newest **50 finished** runs per workflow are kept (pruned on insert; a `running` row is never pruned — it is a live claim) |
| `workflow_log` | `id`, `log`, `text`, `workflow_id` and `run_id` (both `ON DELETE SET NULL`), `created_at` | append-only; written by an `output` node with `target: log` |

All writes go through `Store`. `Workflow` carries two **derived, never stored**
fields read off its trigger node on every read — `trigger` (`manual|time|voice|ambient|hook`
or `null`), `trigger_phrase` and `trigger_events` (an ambient trigger's `events`, else `[]`) — so `naru workflow list` can say which workflow
a spoken request could mean without loading every graph. Four more are derived
from `workflow_runs` the same way (mesa task 1632), so `workflow list` and
`GET /api/workflows` carry list status: `last_run_at`/`last_run_status` (the
newest run, any trigger), `last_failure_at` (start of the newest `failed` run
still kept) and `next_run_at` (a `time` workflow or a cron `schedule`: the newest `trigger =
time` run's start plus `every_minutes`, the instant `due_time_workflows` stops
excluding it, so it may be past; `null` for any other trigger, or a time
workflow never run by its timer, which is due at once). There is no stored
enabled flag: a workflow is **on** exactly when its trigger is `time`.

Graph rules (`Store`):

- **At most one `trigger` node** per workflow, and a trigger has **no incoming
  edges** (`validation`). A *run* needs exactly one (`validation` otherwise).
- Both "at most one trigger" and "no cycle" are check-then-insert, so node and
  edge creation run inside `BEGIN IMMEDIATE` (the CLI and the server are
  separate processes). `execute_run` also refuses (`failed`, naming a
  cycle) a graph whose topological order is shorter than its node count — a
  hand-edited database.
- An edge's endpoints must both belong to the edge's workflow (`validation`).
- A **self-edge** or an edge that would close a **cycle** is `cycle`.
- An exact duplicate `(from, to, branch)` is `conflict`.
- **An exec output carries one edge** (naru task 2868; `validation`, naming the
  existing edge and saying to add a `parallel` node). An exec output is
  `(from node, branch)` — the plain success exit (branch null), the `failure`
  exit, or one labelled exit of a branch/decide/switch/gate/trycatch/parallel
  node — except on a `break` node, whose pins are its handles, where it is
  `(from node, from pin)`. Fanning out is only ever a `parallel` node's job
  (below). **Data edges are never counted or refused**: any number may leave
  one output pin. A graph written before the rule is rewritten by
  `core::fanout` (see "Fan-out normalisation").
- **A join input carries one exec edge** (naru task 2882; `validation`): an
  exec edge into a `join` enters one of its `inputs` (`to_pin`, default the
  first free one); see the `join` paragraph below. Every other node takes any
  number of incoming exec edges.
- An edge leaving a `branch` node **needs** `branch` (`true`/`false`); an edge
  leaving a `decide` node **needs** one of that node's `options` or `fallback`
  (`validation`, naming the options); an edge leaving a `switch` node needs one
  of its case labels or `default`; an edge leaving a `gate` node needs
  `approved` or `rejected`; an edge leaving any other node
  **refuses** one. `branch` is free text in the db (a decide option), so
  `WorkflowEdge.branch` is a string; changing a decide node's config
  is refused (`validation`, naming the edge id and label, nothing written) while
  an edge leaves it on a label that is neither `fallback` nor one of the new
  options. An edge leaving a `parallel` node needs one of its output labels (or
  `failure`), with the same guard on a config change. Options are stored trimmed, so one that is empty or a duplicate after
  trimming is `validation`.
- Deleting a node deletes its edges; the echo is `{node, edges}`. Deleting a
  workflow echoes the whole destroyed `{workflow, nodes, edges}` — the
  recovery transcript, there is no confirmation prompt — and keeps its log
  lines, unattributed. Unscoped `list` hides the workflows of an archived project
  (and of one under an archived ancestor) like every unscoped read; a global
  workflow is always visible.

## Node kinds and their config

Unknown keys and bad values are `validation`; only the *shape* is checked (a
script that does not exist yet, a binary that is not installed are runtime
failures, so a graph can be authored before everything it names is in place).
Stored config is the validated, normalized form.

| Kind | Config | What it does |
| --- | --- | --- |
| `trigger` | `{"mode": "manual"\|"time"\|"voice"\|"ambient"\|"hook", "every_minutes": 1..=10080 (required iff time), "events": ["idea"\|"can-help"\|"wake", …] (required iff ambient: non-empty, no duplicates, refused on any other mode), "phrase": "…" (optional, meant for voice but accepted on any mode)}` (`hook` needs no other key: it is run by `workflow run --hook`, below) | the run's source; its output **is** the run input. Without `--config`, `{"mode":"manual"}` |
| `prompt` | `{"model": "haiku"\|"sonnet"\|"opus"\|"local:<name>" (a name never starts with `-`), "thinking": bool (default false), "prompt": "…" (non-empty), "timeout_secs": 1..=3600 (default 600)}` | one synchronous model call; the node's output is the model's text answer, trimmed |
| `agent` | `{"agent": "<name>", "prompt": "…", "model"?, "timeout_secs"?: 1..=3600, "result_type"?, "retry"?}` | one model call acting as a library agent definition; output is text or canonical typed JSON |
| `cli` | `{"command": "…" (non-empty), "timeout_secs": 1..=86400 (default 600), "always"?: bool}` | `bash -c <command>` **verbatim** (the author wrote it, as with scripts); output is stdout. `"always": true` (naru task 2033) makes it a closing node: it ignores its edges, runs after every other node whatever happened (a failed run included) and gets the run input plus a `run_status=succeeded` / `run_status=failed error=<message>` line; its own failure never replaces the run's earlier error |
| `script` | `{"script": "<id or name>", "values": {"name": "…"}, "timeout_secs": 1..=86400 (default 600)}` | runs a stored script (`docs/scripts.md`); output is stdout |
| `branch` | `{"op": "contains"\|"regex"\|"score_above"\|"score_below"\|"equals", "value": "…" (a number for `score_*`)}` | evaluates its input to a verdict; output is its input, unchanged |
| `decide` | `{"question": "…" (non-empty, may contain `{input}`), "options": ["a", "b", …] (2 or more, distinct, non-empty, none named `fallback`), "threshold": 0..=1 (default 0.5)}` | a local judgement (`core::decide`, `docs/decide.md`) that picks one option; routes like a `branch`, one edge per option plus an optional `fallback` edge |
| `switch` | `{"op": "equals"\|"contains"\|"regex" (default `equals`), "cases": [{"match": "…", "label": "…" (default: the match)}, …] (2 or more, non-empty matches, distinct labels, none named `default`)}` | a many-way branch on its input; routes to the first matching case's edge, else the `default` edge |
| `gate` | `{"message": "…" (optional), "timeout_secs": 1..=86400 (default 3600), "on_timeout": "reject" (the only value)}` | pauses the run until a person approves or rejects it; routes to the `approved` or `rejected` edge |
| `subworkflow` | `{"workflow": "<id or name>"}` | runs that workflow with this node's input as its trigger input (naru task 1994); output is the output of the child's last successful step. A failed child fails the node |
| `task` | `{"action": "create"\|"update"\|"read", "project": "<id or name>" (create), "task": N (update, read), "description", "status", "priority", "result"}` | creates, updates or reads one Naru task (naru task 1996). Create needs `project`; update and read need `task`; an update needs one of `description`/`status`/`priority`/`result`; a field the action does not take is `validation`. Any value may hold `{input}`, replaced by the node's input (so an upstream node can pick the task id); a create with no `description` uses the input. Output is the task as JSON; a missing task, unknown project or bad status fails the node. Updates go through the receipt chokepoint like `task update`. |
| `http` | `{"method": "GET"\|"POST"\|"PUT"\|"PATCH"\|"DELETE" (default GET), "url": "http://…", "headers": {"Name": "value"}, "body": "…" (POST, PUT, PATCH), "timeout_secs": 1..=600 (default 30)}` | one HTTP request (naru task 1997); `{input}` is replaced in `url` (percent-encoded, unless the url starts with `{input}`, which is then the whole url), header values and `body`. Output is JSON `{status, ok, body, json}` (`json` the body parsed, else `null`; the body is capped at 32 KiB and `truncated: true` is added when cut). A non-2xx status is data (`ok: false`); a refused connection or a timeout fails the node. Pins `any` in, `any` out. |
| `board` | `{"kind": "markdown"\|"html" (default markdown), "title": "…", "body": "…"}` | pushes a board to the live whiteboard (naru task 2001), the way `naru live board push` does. `body` has `{input}` replaced and defaults to the input; ≤ 2 MiB, `title` ≤ 200 characters. No live conversation fails the node (`naru live start` first). The input passes through unchanged. Pins `any` in, `any` out. |
| `notify` | `{"mode": "phone"\|"speak" (default phone), "message": "…", "title": "…", "open": "<route>"}` | tells a person (naru task 1998). `phone` sends through `vox` exactly as `naru notify` does (`title`, and an Open Naru button to `open`); `speak` appends a `naru` turn to the live conversation so the page speaks it (`unavailable` and a failed node when none is live). `message` has `{input}` replaced and defaults to the input; ≤ 4096 bytes. The input passes through unchanged; a failed send fails the node. Pins `any` in, `any` out. |
| `trycatch` | `{"wrap":{"kind":"cli\|script\|prompt\|agent\|notify","config":{...}},"timeout_secs":N}` | runs the wrapped node once (naru task 1995). Success routes `ok` with the wrapped output; a failure is caught: the node and the run still succeed, the output is the error text, and the `caught` edges run. Edges need `--branch ok\|caught`; an unwired branch skips everything behind it |
| `retry` | `{"wrap": {"kind": "cli"\|"script"\|"prompt"\|"agent", "config": {…the wrapped kind's config…}}, "attempts": 1..=10 (default 3), "backoff_ms": 0..=60000 (default 0), "backoff_factor": 1..=10 (default 1), "timeout_secs": 1..=3600}` | runs the wrapped node, retrying on failure (naru task 1991); output is the wrapped node's |
| `output` | `{"target": "log", "log": "<name>" (default `default`)}`, `{"target": "task", "project": "<id\|name>", "status": "backlog"\|"todo" (default todo)}`, `{"target": "inbox", "task_id": N (optional), "kind": "change-request"\|"alert"\|"question"\|"external" (default change-request)}`, `{"target": "board", "title": "…"}`, `{"target": "reply", "decision": "block"\|"allow"\|"context" (required), "message": "…" (`{input}` replaced; defaults to the input)}` | delivers its input; output is a short receipt. `reply` (naru task 1639) writes nothing anywhere: its output is the compact JSON `{"reply":"<decision>","message":"<message>"}`, which `workflow run --hook` reads (an `allow` with an empty input is normal, so it is handled before the "nothing to deliver" early return). A key that does not apply to the target is refused |

**`agent`** (naru task 1982). A `prompt`-style call that acts as a **defined agent**:
config `{"agent": "<library agent name>", "prompt": "…" (`{input}` is replaced by the
node's input, else the input follows after a blank line), "model"?: haiku|sonnet|opus
(default: the definition's own `model:` when it is one of those, else sonnet),
"timeout_secs"?: 1..=3600 (default 600), "result_type"?: a type of the workflow's
Types card (absent or `text` = plain text), "retry"?: bool (default true), stage mode only: "result_prompt"?: string replacing the fixed sentence that introduces the stage reports (naru task 2236)}`. At run
time the agent is looked up in the library (the effective rows: a fork or built-in,
project scope first-class) — an unknown name fails the node (`unknown agent …`). The
definition's body (frontmatter stripped) and the task go as **one tool-less
`workflow-prompt` call** (no new config template, no `--agent`, no tools: the agent
contributes its instructions, not its tools). With a `result_type` the prompt asks for one JSON
value of that type and the reply (a ``` fence tolerated) is validated by
`wftypes::render`; an invalid reply is retried once with the reason (unless `retry` is
false), then the node fails with `the agent's reply is not a valid <type>: <reason>`
and downstream is skipped. The output is the trimmed text, or the canonical JSON.
Its pins are fixed and written by the server on every save (`pins` in the config is
refused): `input` in; `result` (typed) and `status` (`ok`) out.

**`prompt`.** One model call (`core::llm`) — **no API key anywhere**. The prompt (the node's text, a blank line, then the node's
input; just the text when the input is empty) goes in as **one user message**,
no tool is ever offered, and the answer is the model's text, trimmed.
`thinking` is **off by default**.

| `model` | Backend |
| --- | --- |
| `haiku`, `sonnet`, `opus` | **one synchronous print-mode call**: the `workflow-prompt` config template (`docs/config.md`) resolved by `agents::workflow_prompt_script` — the same template path every spawn uses — i.e. `claude -p --model <m> --name "workflow <workflow> · <node>" --tools "" --strict-mcp-config --output-format json --settings '{"alwaysThinkingEnabled":<thinking>}' -- <prompt>` |
| `local:<name>` (a name never starts with `-`) | Ollama's HTTP API: `POST {OLLAMA_HOST}/api/chat`, `{model, messages: [one user message], stream: false, think: <thinking>}`; the answer is `message.content`. `OLLAMA_HOST` defaults to `127.0.0.1:11434`, with or without a scheme (as Ollama reads it); Ollama not running is a node failure that says so. Plain HTTP over `curl` with the request on stdin, so the prompt is never on argv |

**How the answer comes back — deterministic, no agent deciding anything.**
The engine runs the script with `agents::capture` (its own process group,
killed whole on a timeout) and parses stdout as `claude -p`'s result object —
`{"type":"result","subtype":"success","is_error":false,"result":"<text>",…}`
(checked against the real CLI). The answer is `result`. A nonzero exit,
output that is not that object, `is_error: true`, a non-`success` subtype or an
empty `result` is a node failure naming it, with the stderr tail where there is
one; **`timeout_secs` (default 600) bounds the whole call** and a timeout
fails the node. There is nothing to poll, stop or read back from a
transcript, and no session is left behind to clean up. (Telling the model to
deliver its answer with a `naru workflow …` command was rejected: it needs the
Bash tool this node must not have — its input is untrusted upstream text — and
makes the engine's progress depend on a model obeying an instruction.)

The store lock is **never held** while the agent runs
(only a brief read of the library's prompt table before the call). The call
starts in the workflow's project `local_path` (else `~/.naru/workspace`, the
one folder whose Claude Code trust prompt is answered once).

**`cli`.** The input arrives on **stdin** *and* as `NARU_INPUT` (set only when
the input is ≤ 64 KiB — a process environment has a hard limit; stdin always
carries it all). Stdout is the output; a nonzero exit fails the node with the
stderr tail; past `timeout_secs` the whole process group is killed. The cwd is
the workflow's project `local_path` (when that folder exists), else
`~/.naru/workspace`.

**Size limits.** The sum of a `script` node's values is capped at **64 KiB**:
they travel as argv/environment, so over the cap the node fails with a message
naming the limit rather than the OS refusing the exec. A `cli` node has no such
cap (its input rides on stdin). A `prompt` node on an Anthropic model is capped
at **24 KiB** (`llm::AGENT_PROMPT_MAX`) — its prompt is one single-quoted
argument of the spawn script, which quoting can grow fourfold against Linux's
128 KiB single-argument limit — and fails before anything is spawned; a
`local:` node sends its body on curl's stdin and has no cap.

**Process groups.** Every `cli` and `script` process (and a local prompt's curl) runs in its own
group (`agents::capture`). Past the deadline the group is killed; and when the
node's own process exits, the group is killed **too**, so a backgrounded
grandchild (`sleep 1000 &`) can neither hold the node's pipes open nor outlive
it. A command that deliberately daemonizes must `setsid` out of the group.

**`script`.** Any value may contain the literal token `{input}`, replaced by
the node's input text. The script runs under `timeout_secs` (default 600),
killed by process group past it, via `scripts::run_with_timeout`. The substituted text is handed to the script as one
**argument value** (`$1`… and `NARU_ARG_<NAME>`), never a fragment of a shell
command line — so `$()`, backticks and quotes arrive byte-identical
(`scripts-check` and `workflow-check` pin it). Values are validated against the
script's declared args (`scripts::validate_values`); the script runs in its own
project's `local_path` (which must exist) or `~/.naru/workspace`. A nonzero
exit fails the node.

**`branch`.** `contains` is a case-sensitive substring test; `equals` compares
both sides trimmed (stdout ends in a newline, the config rarely does);
`regex` is a **POSIX extended regular expression** evaluated by `grep -E` (no
regex crate is linked; the dialect is whatever the machine's `grep -E`
speaks, and the same `grep` validates the pattern at node-create time);
`score_above`/`score_below` compare the **first decimal number** in the input
(`-?digits[.digits]`) against `value`, and no number at all is `false`. A
branch passes its input on **unchanged** — a gate like `score_above` over a
model's score therefore hands the *score*, not the text it scored, to the nodes
after it; gate on the thing you want to carry forward.

**`decide`.** Like a `branch`, but it *judges* rather than matches (mesa task
1655). The node calls `core::decide::decide` **in-process** — no process, no
network, no model, no key; the backend is the `decide` config section (rules
file or `off`, `docs/decide.md`) — with the `question` (every `{input}` replaced
by the node's input text) and the node's input as the context the rules may
read. Each option is its own outgoing edge, labelled with the **exact option
text** (`workflow edge create <wf> <from> <to> --branch <option>`), plus an
optional edge labelled `fallback`.

- A choice that is not null **and** whose `confidence` is at least `threshold`
  activates only its option's edges.
- Otherwise — a null choice, a confidence below the threshold, the backend
  `off` — the `fallback` edges are active. With **no** fallback edge nothing is
  active and everything downstream is `skipped`; the run still succeeds (a
  low-confidence verdict is an answer, not a failure).
- A decide **error** (an unreadable or invalid rules file, an unknown backend)
  takes the `fallback` edge too when the node has one, the message in the
  output's `error` key; with no fallback edge the node **fails**, and so the
  run, like any failing node (the `branch` regex error is the precedent).
- The output is a JSON object, so downstream nodes read the verdict:
  `{"choice": "<option>"|null, "confidence": n, "agreement": n, "threshold": n,
  "backend": "rules"|"off", "rule": "<id>"|null, "fallback": bool}` (plus
  `"error"` after a decide error). `choice` is the engine's pick even when the
  threshold sent the run down `fallback`; `fallback` says which way it went.
  Unlike a `branch`, the input is **not** passed on — a downstream node that
  needs the original text takes it from a second edge off an earlier node.

**`switch`** (naru task 1990). A many-way `branch`: the input (trimmed) is
tested against each case's `match` in order with the node's `op` (the `branch`
node's `equals`, `contains` and `regex`; a regex is POSIX ERE and is checked at
create/update), and the **first** matching case wins. Its edges carry the case
`label` (the `match` when no label is given); an edge with no `branch` or one
that is neither a case label nor `default` is `validation`, and changing the
config is refused while an edge leaves on a label the new cases lack (the
decide rule). The `default` edge takes the run when no case matches; with no
`default` edge a non-match skips everything downstream and the run still
succeeds. The output is `{"value": "<input>", "matched": bool, "label":
"<case label>"|null}`; like `decide`, the input is not passed on. The editor
draws one source handle per case label plus `default` last, in the switch group
colour (`--wf-switch`, derived from `good` and `warn`, `docs/themes.md`), with
an operator select and an editable cases list (at least two).

**`output`.** `log` appends a line to the named log (`workflow log <name>`);
`task` creates a task (the input is its description) in the named project;
`inbox` files an item of the given kind naming `task_id` (an inbox item always
names the task it came from); `board` pushes a markdown board onto the
**current live session** (none is a node failure naming `naru live start`).
An **empty input** (blank text) is **not a failure**: the node succeeds with
output `nothing to deliver` and writes no record, so a silent run — an empty
transcript, a filter that let nothing through — files nothing and still
succeeds.

**`parse-json`** (naru task 1985) turns text into a typed value. Config:
`type` (optional; `any` by default, else `string`, `number`, `bool`,
`list<T>` or a struct of the workflow's Types card; a malformed name is
`validation`). Pins: `text: string` → `value: <type>`, fixed by the kind
and written into `config.pins` by the validator (a supplied `pins` is
ignored). The editor draws it in the amber data group colour (`--amber`; the
board export uses `#ffb444`). The input is parsed as JSON and checked against
`type` by `wftypes::render`; the output is the compact JSON (a bare string is
output raw). Invalid JSON fails the node with `invalid JSON: …`, JSON of the
wrong shape with e.g. `expected number, got "x"`; the run is recorded as
`failed` with that reason on the step. The editor offers an output-type select.

**`variable`** (naru task 1986) gets or sets a named, typed value shared by
the nodes of **one run** (a map local to the run: never persisted, never
shared across runs). Config: `op` (`set` or `get`, required), `name`
(required; letters, digits, `_` and `-`, starting with a letter or `_`, up to
64) and `type` (optional, as for `parse-json`; `any` by default). Pins, fixed
by the kind and written into `config.pins` by the validator (a supplied
`pins` is ignored): `set` is `value: <type>` → `value: <type>`; `get` is
`trigger: any` → `value: <type>`. `set` parses its input as JSON, checks it
against `type` exactly as `parse-json` does, stores the compact value under
`name` and passes it on as its output; `get` outputs the stored value. A `set`
of invalid JSON or the wrong shape fails the node with the `parse-json`
reasons; a `get` before any `set` fails it with `variable "x" is not set`.
Order is the graph's: a `get` has no data link to its `set`, so wire an edge
from the `set` (directly or through other nodes) to the `get`; nodes with no
ordering edge run in topological order, ties by node id. A `get` with no
active incoming edge is skipped like any orphan. Drawn in the amber data
group colour (`--amber`; board export `#ffb444`); the editor offers an
operation select, a name field and a type select.

**`mapfilter`** (naru task 1987) maps or filters a list, in-process (no
shell, process or model). Config: `mode` (`map` or `filter`, required) and
`expr` (required). Pins, fixed by the kind and written into `config.pins` by
the validator: `list: any` → `list: any`. The input is a JSON array, or plain
text taken as its non-empty lines; any other JSON (an object, a number) fails
the node with `mapfilter input must be a list`. `map` replaces `{item}` in the
`expr` template with each item (one pass, so item text is never re-read); the
output is a JSON array of strings. `filter` keeps the items matching one
predicate: `contains:X`, `not-contains:X`, `eq:X`, `regex:RE` (Rust regex) or
`nonempty`; the output is the kept items, unchanged. An unknown predicate or
a bad regex is `validation` at create/update. Drawn in the amber data group
colour (`--amber`; board export `#ffb444`); the editor offers a mode select
and an expression field.

**`foreach`** (naru task 1988) runs a script once per item of a list. Config:
`body` (a bash script, required) and `timeout_secs` (1..=3600 per item,
default as for `cli`). Pins, fixed by the kind: `list: any` → `results:
list<string>`. The input is a JSON array, or plain text taken as its non-empty
lines; any other JSON fails the node with `foreach input must be a list`. The
body runs under `bash -c` once per item, in order, in the run's cwd; the item
arrives as `$1`, `$NARU_INPUT` and on stdin and is **never spliced into the
script text** (so a hostile item stays literal; `{input}` is not substituted).
The output is a JSON array of each run's trimmed stdout. A nonzero exit or a
timeout on any item fails the node with `item <index> exited <code>: …`, and
the items after it do not run. The
body is one inline step, not a downstream subgraph. Drawn in the amber data
group colour (`--amber`; board export `#ffb444`); the editor offers a body
textarea and a per-item timeout field.

**`parallel` and `join`** (naru task 1989, 2868, 2882) are the flow pair: a
fan-out and a gather. A `join` runs **only when every incoming edge is
active**, and its output is a JSON array of the incoming outputs (pins: one
`any` input per label → `out: list<string>`). If any incoming branch was
skipped (a branch's other verdict, a skipped upstream, a branch stopped by a
sibling's failure) the join is `skipped` and the run still succeeds; a failed
upstream node fails the run as usual.

A `join` has a list of **exec inputs** (naru task 2882). Its config is
`{"inputs": ["lint", "test", "build"]}`: 2 to 32 unique, trimmed, non-empty
labels of at most 40 characters (the same rules as a `parallel` node's
`outputs`, minus the reserved `failure`). A missing or empty `inputs` is stored
as `["1", "2"]`; any other key is `validation`. Each input is an input pin
(`{"name": <label>, "ty": "any"}`, in order). **Input order sets result
order**: the output array lists the incoming edges by the position of the input
each enters, not by edge id and not by which branch finished first. An exec
edge into a join names its input with `--to-pin <label>` (API `to_pin`); left
out it takes the first input that has no exec edge. An input carries **one**
exec edge: a second is `validation` (`node N's input "x" already has a
connection (edge E); a join input carries one edge: add an input to the join`),
and so is an unknown label (the message lists the inputs) or no free input for
an edge that names none (add an input to the join's config first). A
`--branch failure` edge into a join takes an input like any other exec edge and
still never satisfies it. A config change that drops an input an exec edge
enters is `validation` (the pin edit guard: `edge E would no longer type-check:
… has no In pin "x"`). A join's inputs take exec edges only: a data edge into
a join is `validation` ("never reads input pin"), and one left in a stored graph
is reported by the migration and by import, never moved. Only a join limits its
incoming exec edges: any other node still takes several (the two sides of a
`branch` may meet again).

`parallel` is **the only way to fan out, and its branches really run
concurrently** (naru task 2868; the engine, below). Its config is
`{"outputs": ["lint", "test", "build"]}`: 2 to 32 unique, trimmed, non-empty
labels of at most 40 characters, none of them `failure`. A missing or empty
`outputs` is stored as `["1", "2"]`; any other key is `validation`. Each exec
edge leaving a `parallel` node carries `--branch <label>` (or `failure`, its
failure exit); a missing or unknown label is `validation`, and so is a config
change that drops a label an edge still uses. The node passes its input through
to every branch, so its output is its input, and a data edge from its `out` pin
is unaffected. Drawn in the flow group colour (`--wf-flow`; board export
`#fb923c`).

Build one with the existing commands:

```bash
naru workflow node create WF parallel Fan --config '{"outputs":["lint","test","build"]}'
naru workflow edge create WF <trigger> <fan>
naru workflow edge create WF <fan> <lint-node>  --branch lint
naru workflow edge create WF <fan> <test-node>  --branch test
naru workflow edge create WF <fan> <build-node> --branch build
naru workflow node create WF join Gather --config '{"inputs":["lint","test","build"]}'
naru workflow edge create WF <lint-node>  <gather> --to-pin lint
naru workflow edge create WF <test-node>  <gather> --to-pin test
naru workflow edge create WF <build-node> <gather> --to-pin build
```

**`retry`** (naru task 1991) wraps one `cli`, `script`, `prompt` or `agent`
node held in its own `wrap` config (control kinds, including `retry`, are
`validation`; the wrapped config is validated as its own kind). The wrapped node
runs up to `attempts` times; between tries the engine waits
`backoff_ms * backoff_factor^n` (n = failures so far, capped at 10 minutes).
`timeout_secs`, when set, replaces the wrapped node's own timeout and bounds
**each attempt**. The first success is the node's output (pins: `input: any` →
`output: any`); if every attempt fails the node fails with
`failed after N attempt(s): <last error>`. Flow group colour (`--wf-flow`; board
export `#fb923c`). The editor takes the wrapped config as JSON.

**`delay`** (naru task 1992) waits, then passes its input through unchanged
(pins: `in: any` → `out: any`). Config is exactly one of `{"seconds": 0..=3600}`
or `{"until": "HH:MM" | "YYYY-MM-DDTHH:MM:SSZ"}` (both UTC; `HH:MM` is the next
such time of day). An `until` more than 3600 s ahead fails the node at run time
(an instant already past waits 0); anything else, including `seconds` over
3600, is `validation` at create. The
wait runs with no store lock held. There is no cancel flag in the engine yet, so
a run cannot be stopped mid-wait. Flow group colour (`--wf-flow`; board export
`#fb923c`); the editor offers a Duration / Until choice.

**`gate`** (naru task 1993) is a human approval. When it starts, the engine
writes a `pending` row in `workflow_gates` (CASCADE from the run), sends a
best-effort phone notification (`core::notify`, an "Open Naru" button to
`/open/workflows/<id>`, plus Approve / Cancel buttons answered inside Telegram,
`docs/notify.md` "Answering from Telegram"; a missing `vox` is only logged), and polls the row once
a second **with no store lock held** until a person decides or `timeout_secs`
pass. The input passes through unchanged; the node's route is `approved` or
`rejected`, so its edges carry `--branch approved|rejected` (a `decide`-style
string branch: a missing or other label is `validation`). A rejection is data,
not a failure: the run goes on down the `rejected` edge and still ends
`succeeded`. A timeout **is** a rejection: the gate row records
`status: rejected, reason: "timed out"` (the step's output is the unchanged
input; read the reason from the gate row or `gate list --all`). Decide with
`naru workflow gate approve|reject <id>` (`--quiet` drops `message`), `naru
workflow gate list [--run N] [--all]` (pending gates of running runs, newest
first), or over the API: `GET /api/workflow-gates[?run=N&all=true]` and
`POST /api/workflow-gates/{id}/decide {"decision": "approved"|"rejected"}`,
both on `require_agent_access`, reads included; a gate already decided is
`conflict` (409), settled by a conditional `UPDATE ... WHERE status='pending'`.
The run stays `running` while it waits. A `serve` restart fails the orphaned
run (`reconcile`) and its pending gate stops being listed; there is no resume.
The editor draws the card in the flow colour (`--amber`; board export
`#fb923c`) with `in`, and two flow handles `approved` / `rejected`; on a shown
run a waiting gate's card carries an amber "waiting" badge, its message and
**Approve** / **Reject** buttons (44px tall at the phone tier), and a decided
one reads "approved" or "rejected — timed out".

**`trycatch`** (naru task 1995) handles a failure path without failing the run.
It wraps one `cli`, `script`, `prompt`, `agent` or `notify` node (the same `wrap`
shape as `retry`, which itself does not take `notify`, plus an optional `timeout_secs`, 1-3600) and runs it once. Its
edges carry `ok` or `caught` in `branch`: a passing wrap activates the `ok`
edges, a failing one activates the `caught` edges while the node itself is
`ok` and the run keeps its `succeeded` status. If the branch taken has no edge,
everything behind it is skipped, as for `branch` and `gate`. In the editor it
is drawn in the flow group colour with `ok` (green) and `caught` (amber)
handles.

**`subworkflow`** (naru task 1994) runs another workflow as a node. The child
is found by id or case-insensitive name; the node's input becomes the child's
`manual` run input, and the node's output is the last successful step of the
child's run. A child run that fails fails the node (the error names the child),
and the child's run is recorded as its own run. The store lock is not held
while the child runs. The node has one `in` and one `out` pin (both `any`) and
plain edges. **Recursion rules:** a workflow may not call itself, directly or
through other workflows, and a chain may be at most 8 workflows deep
(`SUBWORKFLOW_MAX_DEPTH`). `Store` refuses both, plus an unknown child, as
`validation` when the node is created or updated; the run checks again (a child
may have been edited since), failing the node with the same message. Flow group
colour (`--amber`; board export `#fb923c`); the editor offers a picker of the
other workflows. There is no per-node timeout: the child's own nodes carry theirs.

**`task`** (naru task 1996) is the one node that writes to the task store directly: `create`, `update` or `read` one task, with `{input}` allowed in every value. Its output is the task JSON, so a later `branch`, `parse-json` or `task read` can use it. Pins are `any` in, `any` out; the editor tints it with `--wf-task` (`docs/themes.md`). Point it at a scratch project when testing: a created `todo` task is dispatchable by the queue-watcher.

**`notify`** (naru task 1998) is the workflow's way to reach a person: `phone` mode shells out to `vox` like `naru notify`, so a machine without it fails the node with `unavailable` and a pointer to `vox init`. `speak` mode writes a `naru` live turn through `Store` (the page reads it aloud; the server has no speaker of its own), so it needs a live conversation. The editor tints it with `--wf-http` (the action group, `docs/themes.md`).

**`board`** (naru task 2001) calls `Store::add_live_board` on the live session (`current_live_session`), so it shows on the whiteboard panel like any pushed board; only `markdown` and `html` are offered (a `diagram` or `image` push stays with `naru live board push`). The editor tints it with `--wf-http` (the action group, `docs/themes.md`).

**`git`** (naru task 1999) runs `git` in a folder through argv, no shell: `commit` (`git add -A`, or only the config's `paths`, then `git commit -m <message>`), `branch` (`git switch -c <name>`, or `git switch` when the branch exists) and `diff` (`git diff [base]`, `--stat` with `stat: true`, capped at 64 KiB). The folder is `cwd`, else the project's `local_path`. `{input}` may appear in `message`, `name` and `base`; a name or base that starts with `-` or holds whitespace is `validation` (config) or a node failure (after substitution), and commit signing is switched off for the call. The identity is the user's own git config. The node outputs the JSON `{result, ok, status}` and the edges leave by the `result` (text: sha, branch name or diff), `ok` (bool) and `status` pins, `result` when none is named. A commit with nothing to commit is data (`ok` false, `status` `nothing to commit`); any other git failure fails the node. Pins are fixed, so a `pins` key is `validation`. The editor tints it with `--wf-http` (the action group, `docs/themes.md`).

**`file`** (naru task 2000) reads or writes one text file, no platform-specific code. Config: `op` (`read`|`write`), `path` (required; a relative path resolves against the run's folder, the project's `local_path`), and for `write` only `content` (may hold `{input}`; absent = write the incoming input) and `append` (default false = truncate). A write creates missing parent folders; a read is capped at 64 KiB with `[truncated]` marked. A missing or unreadable file fails the node; `content`/`append` on a read, an unknown `op`, a blank `path` or a `pins` key are `validation`. The node outputs the JSON `{result, path}` (the text read or written, and the resolved path); edges leave by the `result` or `path` pin, `result` when none is named. It can touch any path the server user can, the same power as a `script` node, and every workflow route is behind `require_agent_access`. The editor tints it with `--wf-http` (the action group, `docs/themes.md`).

**`memory`** (naru task 2002) adds to or searches a project's notebook (`naru memory`, `docs/project-memory.md`), no platform-specific code. Config: `op` (`add`|`search`), `text` (add only; may hold `{input}`; absent = add the incoming input), `query` (search only; same rule), `limit` (search only, 1..=50, default 10) and `project` (id or name, `{input}` allowed; absent = the workflow's own project, and a global workflow with none fails the node). `add` goes through the guarded `Store::add_notebook_entry_in`, so the entry bound applies; `search` is the notebook's full-text search and outputs one JSON line `{id, snippet}` per hit. Empty text or query, an unknown project, an unknown `op`, a key belonging to the other op or a `pins` key are `validation`/node failures. The node outputs the JSON `{result, id}` (the entry added / the hit lines, and the new entry id or empty); edges leave by the `result` or `id` pin, `result` when none is named. The editor tints it with `--wf-http` (the action group).

**`schedule`** (naru task 2004) is a trigger *source*: the workflow's entry node, started by the watcher on a timetable, with nothing flowing into it. Config: exactly one of `every_minutes` (1..=10080, the same interval rule as a `time` trigger) or `cron` (a 5-field `minute hour day-of-month month day-of-week` expression, **UTC**, no platform-specific code: `*`, `n`, `a-b`, `*/s`, `a-b/s` and comma lists; day-of-week 0-6 with 7 also Sunday; when both day fields are restricted a day matches on either, as in Vixie cron). Neither, both, a bad field, a 4- or 6-field expression or an unknown key are `validation`; the stored cron has its whitespace normalised. A workflow has **one** entry node, so a `schedule` and a `trigger` cannot share a workflow (and the `trigger` mode `time` stays as it was; `schedule` is the way to get a cron). The watcher treats it as another due source: an `every_minutes` schedule is due when no run with `trigger = time` started within the interval; a `cron` schedule when the current UTC minute (the store's clock) matches and no `time` run has started in that minute yet. The claim is still the run row (`Store::claim_time_workflow_run`). A manual run works too and its input is the node's output. Pins: no input; output `event`. The editor tints it `--wf-schedule` (the trigger group's red family) with a calendar icon; `next_run_at` in the list is filled for a `trigger` of mode `time` and for an enabled `schedule` with `cron` (the next matching UTC minute, scanned forward up to a year by `workflow::next_cron_run`); an `every_minutes` schedule gets none.

**`webhook`** (naru task 2005) is a trigger *source*: the workflow's entry node, started by an HTTP call, with nothing flowing into it. Config: optional `type` (a pin type name, default `any`; unknown keys are `validation`). `POST /api/workflows/{id}/webhook` with a JSON body (`Content-Type: application/json`, the same gate as every mutating route; `require_agent_access`, reads and writes alike, so no extra secret) claims a run with trigger `webhook`, and the raw body becomes the node's typed output pin `body` through the `parse-json` rule: a body that is not JSON or does not fit `type` fails the webhook node and so the run. The route is synchronous like `/run` and answers the finished run record (a failed run is still 200 with `status: "failed"`); 404 is an unknown workflow and 422 a workflow with no webhook node, an over-limit body, or one without exactly one entry node. A workflow has **one** entry node, so a `webhook` cannot share a workflow with a `trigger` or `schedule`; nothing may connect into it. Platform-neutral (no platform-specific code). The editor tints it with the trigger group's `--red`, a plug-arrow icon, and the inspector shows the body type, the endpoint and a copyable `curl` line. Pins: no input; output `body` (typed from `type`).

**`task-event`** (naru task 2006) is a trigger *source* fired by a task write. Config: `event` (`created` default, `status` or `any`), optional `status` (a task status; only with `status`/`any`, else `validation`) and optional `project` (an id or a case-insensitive name; blank = every project); unknown keys are `validation`. It is an entry node like `schedule`/`webhook` (one per workflow, nothing flows in). A task **creation**, or a **change of status** (a write that leaves the status alone fires nothing), starts one run per matching enabled workflow, id order, with trigger `task-event`, in a detached `naru __job workflow-run` (the task write never waits for it). The firing sits in `core::receipt::{create_task, update_task}`, the one chokepoint both the CLI and the API already use; `Store` stays low-level, and a workflow `task` node writes through `Store`, so it never fires one. Firing is best-effort: a failure to start is a stderr warning, never a failed task write. **Recursion guard:** the detached job exports `NARU_TASK_EVENT_RUN=1`, so a `cli`/`script` node that shells out to `naru task ...` fires nothing. The run input and the node's output pin `task` (a string) is compact JSON `{"event","task_id","project_id","status","old_status","name"}` (`old_status` is `null` for a creation; `name` is the task's derived name, passed byte-identical). Platform-neutral (no platform-specific code). The editor tints it with the trigger group's `--red`, a check-box-and-bolt icon, an event radiogroup, a status select (hidden for `created`) and a project field. Pins: no input; output `task`.

**`file-watch`** (naru task 2007) is a trigger *source* fired when a path changes. Config: `path` (required, a file or folder, 1 to 4096 characters, no globs) and `event` (`any` default, `created`, `modified` or `deleted`); unknown keys and bad values are `validation`. It declares one `event` output pin (`string`, the change as JSON text) and, like the other sources, is an entry node: a workflow has at most one and nothing may connect into it. Detection is polling, with no platform-specific code: each `serve --watch-workflows` tick (`WATCH_WORKFLOWS_TICK_MS`, default 60 s) compares the path's mtime and size with the state it last saw, kept in memory only. The first sight of a path only records it, so a start-up or restart never fires; a later change starts one run (trigger `file-watch`) whose input is JSON `{"path","event","mtime","size"}` (`mtime` in epoch seconds; both are null for a deletion). A change that happens and reverts between two ticks (a create-and-delete) is missed. Editor: header in the trigger group colour (`--red`), a Path field and an Event select.

**`verify`** (naru task 2003) runs a check and reports pass/fail with evidence, no platform-specific code and no model call. Config: `mode` (`test` default | `browser`), `command` (required; run under `bash -c` in the run's folder like a `cli` node), `url` (browser mode only; may hold `{input}`; reaches the command as `$NARU_VERIFY_URL`, never spliced into its text, so a browser-mode command is typically a `khora` script), `expect` (text that must appear in the combined stdout+stderr) and `timeout_secs` (1..=3600, default 300). **Pass** = exit 0 and, when `expect` is set, that text found. A failing check is **data**: the node succeeds with `pass` false; only a spawn failure or the timeout fails the node. An unknown `mode`, an empty `command`, `url` in test mode, a bad timeout, an unknown key or a `pins` key are `validation`. The node outputs the JSON `{pass, evidence, exit_code}` (evidence is stdout then stderr, trimmed and capped at 64 KiB); its pins are `input`; `pass` (bool), `evidence` (string), `exit_code` (number), and edges leave by the pin they name. The editor tints it with `--wf-http` (the action group).

**`comment`** (naru task 2008) is an editor-only group box: a titled, translucent, coloured rectangle drawn behind the other nodes on the canvas to group and label them. It has **no runtime effect**: it has no pins, `Store` refuses any edge into or out of it (`validation`), and `execute_run` drops it from the run order, so a run never gives it a step (no `skipped` row either). Config: `text` (optional, shown under the title) and `color` (a theme token: `accent` default, `accent2`, `good`, `warn`, `bad` or `muted`; anything else, an unknown key or `pins` is `validation`). `naru workflow node create <wf> comment "Title" --config '{"text":"…","color":"warn"}'`. The editor draws it 320×200 with no handles, tinted by the colour's theme variable (`color-mix` at low alpha, so it follows every theme), with a swatch row in its panel; the palette chip uses `--wf-comment`. No platform-specific code.

**`http`** (naru task 1997) makes one request and hands the response on as JSON, so a later `parse-json`, `branch` or `output` can use `status`, `ok` or `json`. Only `http://` URLs are accepted: `ureq` is built without TLS here, so an `https://` URL is `validation` (reach a TLS service through a `cli` node running `curl`). The node can reach `localhost` and the LAN, which a `cli` node can already do. The editor tints it with `--wf-http` (`docs/themes.md`).

## Enabled and duplicate (naru task 1633)

`Workflow.enabled` is a stored switch (migration column `workflows.enabled`,
default on). **Off means it never fires by itself**: `due_time_workflows`
(the time watcher) and `ambient_workflows` (`workflow emit`,
`POST /api/workflows/events`) skip it. A manual run (`workflow run`, the Run
button, the run route) always works. Set with `workflow update --enabled
true|false` or `PATCH {"enabled": bool}`; the overview's "On" column and the
project list/builder show and toggle it.

`Store::duplicate_workflow` copies the workflow's project and description, every
node (kind, title, config, position) and every edge (remapped onto the new node
ids, branch labels kept) in one `BEGIN IMMEDIATE` transaction. The copy is
created **disabled**, so a duplicated time or ambient workflow never
double-fires until switched on. Run history and log lines are not copied. The
default name is `<name> (copy)`, then `(copy 2)`…, satisfying the
case-insensitive unique-name rule; an explicit taken `--name` is `conflict`.

## Export and import (naru task 2102)

A workflow moves between Naru instances (machines may run different
versions) as one JSON file: `naru workflow export <id|name> [--out FILE]`, the
workflow page's **export** button or `GET /api/workflows/{id}/export` writes
it; `naru workflow import FILE [--project P]`, the **import…** button on the
global and project Workflows pages or `POST /api/workflows/import` reads it.

```json
{"format": "naru-workflow", "version": 1, "exported_at": "…", "naru_version": "…",
 "workflow": {"name": "…", "description": "…", "types": [ … ]},
 "nodes": [{"ref": 12, "kind": "cli", "title": "…", "config": { … }, "x": 0, "y": 0}],
 "edges": [{"from": 12, "to": 13, "branch": null, "from_pin": null, "to_pin": null}]}
```

Nodes are keyed by a local `ref` (the exported node id) so edges stay valid
whatever ids the target assigns. No runs, logs or gate decisions travel.

Import (`Store::import_workflow`, one `BEGIN IMMEDIATE` transaction, an
`import` revision) rules:

- **Always disabled**, global unless `--project`/`project_id` is given.
- **Never overwrites**: a taken name (case-insensitively) becomes
  `<name> (imported)`, `(imported 2)`…; `renamed_from` carries the file's name.
- **Tolerant**: unknown fields are ignored; a `version` newer than this
  Naru's (1) imports with a `warnings` entry. Not JSON, a wrong `format`, a
  missing `version`, an unknown node kind, a dangling or self edge or a cycle
  is `validation`/`cycle` and writes nothing. Node configs are stored as
  exported (as `duplicate` does), not re-validated.
- **A pre-rule graph is normalised** (naru task 2868): a file whose `parallel`
  node has unlabelled edges, or that fans out from one exec output, is imported
  with parallel nodes and labels added ("Fan-out normalisation", below), and a
  `warnings` entry says so.
- **Missing references are reported, never dropped or remapped**: `missing`
  lists `{node_id, node_title, kind, what, reference}` for an `agent` node's
  agent (library), a `script` node's script (id or name), a `subworkflow`
  node's workflow and any node config's `project`, when this instance has
  none. The web UI shows them in a panel under the create row until dismissed.

## Engine semantics

1. **Order** is a topological sort (Kahn), the ready set a `BTreeSet`, so ties
   break by **node id**. Nodes outside a `parallel` fan-out run one after
   another in exactly that order; a fan-out is rule 7 below.
2. The trigger runs first; its output is the run `--input` text (possibly empty).
3. An **edge is active** when its source ran `ok` and — for an edge leaving a
   `branch` — its `branch` equals the source's verdict (`true`/`false`) — or
   `decide` — its `branch` equals the chosen option, or `fallback`.
   **Failure exit** (naru task 2533): every node also has a failure exit, an
   edge with `branch` `failure` (accepted from any node kind, so a decide
   option or switch case may not be named `failure`). It is active only when
   its source **failed**, and it carries the source's error text as its
   input (so it leaves no pin and type-checks as `string`); it is inactive
   when the source ran `ok`, and a failed node's other (success) edges are
   inactive. A decide/switch saved before the label was reserved with an
   option or case named `failure` now has those edges read as failure exits.
   A failure edge into a `join` never satisfies it (a join needs every
   incoming edge active), and an `always` node ignores its edges, so either
   target handles the failure without anything running from it.
4. A node with at least one incoming edge runs iff **at least one incoming
   exec edge is active** (a data edge never activates; see "Exec and data"); its **input** is the outputs of its active upstream nodes
   joined by `"\n"` in **edge-id order** (a `join`'s output is instead a JSON
   array in **input order**: the position of each edge's `to_pin` among the
   node's `inputs`; an edge naming no known input sorts after them, by edge id;
   naru task 2882). A node whose incoming edges are all
   inactive is `skipped`. A node with no incoming edges that is not the trigger
   is unreachable, so it is `skipped` too.
5. A **failed node fails the run** unless it has at least one `failure` edge:
   then the failure is **handled** — the step is still recorded `failed` with
   its error, its failure edges fire, and the run goes on (and can finish
   `succeeded`). An unhandled failure is as before: nothing downstream runs,
   every node not yet run is recorded `skipped`, and `WorkflowRun.error` names
   the node. A run is `failed` iff an unhandled failure occurred. `trycatch`,
   `retry` and `always` nodes behave as they always did.
6. Each node leaves one `WorkflowStep`:
   `{node_id, title, kind, status: ok|skipped|failed, output, error, duration_ms, started_at, log}`,
   output capped at 64 KiB. `started_at` (naru task 1957) is unix seconds when
   the node began running: stamped on the persisted `running` step, kept when
   it finishes, `null` for a skipped step and for rows written before the
   field existed — so a reader derives a running step's elapsed time as now
   minus `started_at`. The run row is written `running` first (the
   claim) and finished exactly once; a run records even when it fails.
   **Live steps** (mesa task 1631): before a node's process starts the engine
   persists the steps so far plus one with status `running` for that node
   (`Store::update_workflow_run_steps`, only while the run is `running`), and
   persists again when it ends, so `run-show` / `GET /api/workflow-runs/{id}`
   on an in-progress run show where it is. `running` appears only on a
   `running` run; a persist failure never fails the run, the final finish is
   authoritative.
   **Live output** (naru task 2531): a `cli` or `script` node's step also
   carries `log`, its stdout and stderr interleaved in arrival order, capped at
   64 KiB (`\n[truncated]` past it; `agents::capture_live`). While the node
   runs the engine re-persists the `running` step with the log so far, at most
   every 500 ms while it grows, and the finished step keeps the whole log (a
   failed or timed-out node too). Every other kind, and a row written before
   the field existed, has `log: null`; a cli or script node wrapped in
   `retry`/`trycatch` streams nothing. The log rides in every run read, so a
   run listing can carry up to 64 KiB more per such step.

7. **Parallel fan-out** (naru task 2868). When a `parallel` node runs `ok`, its
   edges are split into **branches**, one per output label that has an edge. A
   branch holds the nodes reachable (by exec or data edges) from that label's
   target and **not** reachable from any other label of the node, minus every
   node that has an upstream source (any edge kind) that is not already done,
   not the `parallel` node itself and not in the same branch — repeated until
   nothing changes. Such nodes (a `join`, anything the branches merge into, a
   node that also reads from outside) and `always` nodes are never in a branch:
   they run afterwards in the normal sequence, which skips what is already
   done. Each branch runs its nodes in topological order **on its own thread**
   (`std::thread::scope`); a nested `parallel` node inside a branch fans out
   again the same way. The `parallel` node waits for every branch, then the
   outer sequence continues. While the branches run the node reads as `ok` to
   them (they take their input from it), its step stays `running` and its
   `duration_ms` covers the whole fan-out. A `parallel` node whose edges are
   not all labelled (a hand-edited database) is not fanned out and runs as
   before, and so does any non-`parallel` output with several exec edges:
   sequentially, in order, as the engine always did.
8. **A failure inside a branch** is handled as in rule 5 when the failing node
   has its own `failure` edge wired (the edge fires inside the branch). An
   **unhandled** one ends that branch (its remaining nodes are `skipped`); the
   sibling branches stop at their next node boundary (a node already in flight
   finishes — nothing is killed — and nodes not started are `skipped`, nested
   fan-outs inside siblings included); and the `parallel` node's step ends
   `failed` with the error `branch "<label>": node N (title) failed:
   <message>`. From there the `parallel` node is an ordinary failed node: with
   its `failure` exit wired the failure is **handled** (that edge fires
   carrying the error text and the run goes on; a `join` after the fan-out is
   skipped since not every branch reached it), and unwired the run fails with
   the usual `node P (title) failed: …` (a nested `parallel` node's failure
   reaches the outer one the same way). There is still no run cancellation.
9. **Steps under concurrency.** A step is appended when its node starts, so
   `steps` is in **start order** (branch nodes interleave by when they began,
   not by id), and is updated in place when the node logs or ends; several
   steps may be `running` at once, each with its own `started_at`, so a reader
   must not assume at most one `running` step or that it is the last. Live-log
   persistence (rule 6) is per node.

**Locking.** The engine takes the store only through a `StoreAccess` closure,
for the brief reads and writes around a node, and **never holds it while a
node's process runs**. The CLI wraps the `Store` it owns in a `Mutex`; the API
hands over its `Arc<Mutex<Store>>` on a `spawn_blocking` thread — one engine for
both, so a long run never stalls another request. `StoreAccess` is `Sync`: the
branch threads of a fan-out share it. The run's shared state — the finished
nodes (`done`), the step list and the `variable` values — each sit behind their
own lock, taken for the length of a read or write and **never while a node's
process runs** (a `variable` node locks its map only to read or write it, so a
long node in one branch never blocks another); the step list's lock is held
across its own brief persist so two branches' writes land in order.

**Crashes.** A run row carries the pid of the process that owns it
(`owner_pid`, store-only, not on `WorkflowRun`). `serve` reconciles before it
binds (`Store::reconcile_workflow_runs`, `reconcile_script_runs`' rule): a
`running` run whose owner is dead — or is the starting server itself — becomes
`failed` with `server restarted: …`; a run owned by another **live** process (a
CLI run, a second `serve`) is never touched.

**Detached runs** (naru task 1958). `naru workflow run <wf> --detach` (or
`POST /api/workflows/{id}/run` with `{"detach": true}`) writes the `running`
row, starts a hidden detached `naru __job workflow-run --run <id>`
(`core::memory_job`: own process group, stdio off, output to
`logs/workflow-run.log`) and answers at once — the CLI prints
`{"run_id","status":"running"}`, the route is 202 with the same body. The job
becomes the row's `owner_pid`, so the run outlives the CLI or server that
started it; read it with `workflow run-show <id>`. If the job dies, the row
stays `running` until the next `serve` start reconciles it to `failed` as
above. A job that cannot start fails the row and answers `unavailable`.
Without `--detach` nothing changes.

## Fan-out normalisation (naru task 2868)

Before the one-edge rule a `parallel` node's edges carried no label and any
node could have several edges on one exec output. `core::fanout::plan` is the
one pure function that rewrites such a graph, and it is run (all three through
`store::normalize_workflow_fanouts`, raw writes on a connection):

- once for **every stored workflow, built-ins included**, when a database
  crosses `user_version` 112 (the `MIGRATIONS` entry at index 111, whose SQL is
  a no-op; `migrate` runs the Rust step in the same transaction right after
  it, so it is atomic and idempotent). No revision is recorded for it;
- by `workflow import` (a `warnings` entry when it changed something, and one
  per output it could not fix);
- when a snapshot is put back (`Store::apply_workflow_snapshot`: restoring a
  revision, taking a built-in's update, reseeding).

The rules: a `parallel` node's edges with no label get the node's unused labels
in edge-id order, then `1`, `2`, … (the config becomes `outputs: ["1".."n"]`,
n = max(2, edge count)). Any other node with several exec edges on one output
gets a new `parallel` node titled "Parallel", placed halfway between the source
and its targets; the source's output (keeping its branch label and source pin)
is re-pointed to it and the old edges move to its outputs `1`, `2`, … in
edge-id order, keeping each edge's `to_pin` and id. An output whose edges leave
**different** source pins is **left as it is** (one pass-through input cannot
serve them) and reported: the migration prints one stderr line per workflow
output it could not normalise (`naru: migration left workflow <id> (<name>) as
it was: node <n>: <reason>`), and `Store::workflow_fanout_violations()` lists
what still breaks the rule at any time, read-only (workflow id and name, node
id, reason; empty once everything is normalised). The same list in SQL, for the
multi-edge case: `SELECT workflow_id, from_node, IFNULL(branch,''), COUNT(*)
FROM workflow_edges WHERE kind = 'exec' GROUP BY 1, 2, 3 HAVING COUNT(*) > 1`.
The engine still runs such a leftover graph sequentially (rule 7).

## Join input normalisation (naru task 2882)

Before join inputs a `join` had one `in` pin and its result was in edge-id
order. `core::joins::plan` is the one pure function that gives every incoming
exec edge an input of its own, and it is run (all through
`store::normalize_workflow_join_inputs`, raw writes) exactly where the fan-out
normalisation is: once for **every stored workflow, built-ins included**, when a
database crosses `user_version` 113 (the `MIGRATIONS` entry at index 112, whose
SQL is a no-op; `migrate` runs the Rust step in the same transaction), by
`workflow import` (a `warnings` entry when it changed something, and one per
join it could not fix) and when a snapshot is put back.

The rules: a join whose edges all hold a known, distinct input is never touched
(whatever its order). Otherwise the join's edges, in edge-id order, each get an
input — the one they already hold when it is known and not held by an earlier
edge, else the join's next unused input, else the next free number — and the
config's `inputs` is rewritten in that same edge order, padded to two, so **the
result keeps exactly the order it had**. A legacy join (no `inputs` key) with n
edges becomes inputs `"1"` … `"max(2, n)"`, edge i on input i. A data edge into
a join no longer feeds it: it is left as it is and reported. A join with more than 32 incoming
edges is **left as it is** and reported (`naru: migration left workflow <id>
(<name>) as it was: node <n>: …`); the engine still runs it, its edges naming no
input sorting by edge id.

## Claude Code hooks (naru task 1639)

A workflow whose trigger is `{"mode":"hook"}` can answer a Claude Code hook.
`naru workflow run "<name>" --hook` reads all of stdin as the run input (Claude
Code pipes the hook event JSON), runs the workflow synchronously with run
trigger `hook`, and answers by exit code and stdout instead of printing the run
record. `--hook` conflicts with `--input`, `--input-file`, `--trigger` and
`--detach`, and refuses a workflow whose trigger is not `hook` (`validation`,
exit 1). The answer comes from `output` nodes with target `reply`.

```json
{"hooks": {"PreToolUse": [{"matcher": "Bash",
  "hooks": [{"type": "command", "command": "naru workflow run \"Guard\" --hook"}]}]}}
```

Every step with status `ok`, kind `output` and a reply as its output votes:

| Outcome | Exit | stdout | stderr |
| --- | --- | --- | --- |
| any `block` | 2 | empty | the block messages, joined by `\n` (`blocked by a naru workflow` when they are empty) |
| else any `context` | 0 | `{"hookSpecificOutput":{"hookEventName":<input's hook_event_name>,"additionalContext":<messages joined by \n>}}`; plain message text when the input is not JSON or has no string `hook_event_name` | empty |
| `allow`, or no reply reached | 0 | empty (plain stdout would be injected as context for `UserPromptSubmit`/`SessionStart`) | empty |
| run `failed` | 1 | empty | `naru: workflow run <id> failed: <error>` (a non-blocking error for Claude Code: fail open) |

Precedence is block, then context, then allow. Only replies in the run itself vote:
a `reply` inside a `subworkflow`'s child run does not reach the parent's
answer. Claude Code reads `additionalContext` only on the events that take it
(`UserPromptSubmit`, `SessionStart`, `PreToolUse`, `PostToolUse` and a few
more); elsewhere a `context` reply is ignored. Errors before the run
(`not_found`, `validation`) print the usual error JSON on stderr and exit 1.
The decision mapping is `workflow::hook_reply`, a pure function of the finished
run.

A clap usage error also exits 2, which Claude Code reads as a block: a typo'd
flag in `settings.json` blocks every call. Test the command by hand first;
`naru workflow run X --input '{...}'` prints the record instead, which shows
what each reply node produced.

## Version history (naru task 2053)

Every workflow keeps its history, like a library item: each saved version is a
row in `workflow_revisions` (`workflow_id`, `rev` counting up per workflow,
`author`, `reason`, the whole definition as JSON, `created_at`; `ON DELETE
CASCADE`). A snapshot holds the name, description, `enabled`, `types`, every node
(id, kind, title, config, position) and every edge. **All writes stay in
`Store`:** every graph mutation (`touch_workflow`) and every workflow update
records a revision automatically.

- **Author and reason.** The author is the surface that wrote it: `cli` by
  default, `web` for the server (`Store::set_actor`). The reason is `edit` for
  an ordinary change, `seed` for a reseed, `restore of N`, `copy of <name>`,
  `baseline` (a workflow that predates history gets a revision 1 on the first
  open) or `collapsed from <name>`.
- **No noise.** A graph equal to the newest revision (name and `enabled` do not
  count) adds nothing; edits by one author within 30 seconds of that author's
  own `edit` revision fold into it, so a save that is many node and edge calls
  is one revision.
- **Restore** (`Store::restore_workflow_revision`) writes a revision's graph
  back onto the **same workflow** — id, name, project, `enabled` and runs kept —
  nodes keep their ids (a node deleted since comes back under its old id), and
  the result is recorded as a new `restore of N` revision. Nothing is ever
  deleted from the history; restoring what is already current is `validation`.
- **Reseed is a revision.** a built-in install builds the
  shipped definition under a scratch name; when it differs from the existing
  workflow, the existing one's graph is replaced **in place** (nodes matched by
  kind and title, so ids survive) as a `seed` revision, and the scratch copy is
  deleted. An unchanged definition writes nothing. `scripts/self-deploy.sh` no
  longer renames anything.
- **Collapse.** `naru workflow history collapse [--dry-run] [--backup PATH]`
  folds the old `Task loop`, `Task loop: implement and review` and their
  `(pre-… backup|rollback)`, `(copy[ N])` and `(old)` copies of the same project
  into revisions of the current one: it backs the db up first (refusing to go
  on if that fails; no backup when there is nothing to fold), stores each copy's
  graph as a `collapsed from <name>` revision, reads it back, moves the copy's
  runs to the current workflow and only then deletes the copy, and ends with a
  `current after collapse` revision so the newest revision is the live graph. A
  copy with no current workflow to fold into is left and reported. Idempotent.
- **CLI**: `workflow revisions <wf>` (a bare array, without the snapshot),
  `workflow revision show <wf> <rev>` (`--quiet` drops the snapshot),
  `workflow revision diff <wf> <from> <to>` (`{changed, lines}`, `- `/`+ `/`  `
  text lines, nodes and edges matched by kind and title, never id) and
  `workflow revision restore <wf> <rev>` (prints what `show` does).
- **API** (`require_agent_access`): `GET /api/workflows/{id}/revisions` (every
  revision with its snapshot, newest first — the page diffs any two itself) and
  `POST /api/workflows/{id}/revisions/{rev}/restore` (the restored
  `{workflow, nodes, edges}`).
- **Web**: **History** in the builder header's ⋯ menu swaps the graph for a
  revision list (`#rev`, reason, author, age, `+a −r` against the previous
  one) beside a diff (against the previous revision or any chosen in "compare
  with…") or the full snapshot as text, and a confirmed **restore**. The pure
  parts — `snapshotLines`, `diffRevisions`, `revisionEntries` — are
  `frontend/src/workflowHistory.ts`; `core::workflow::snapshot_lines` builds the
  same lines for the CLI, so keep the two in step.

## Typed pins (naru task 1981)

Pins carry types. A **type** is a string: `string`, `number`, `bool`, `any`,
`list<T>`, or the name of a **struct** the workflow defines. A workflow's
structs live in `workflows.types` (JSON, migration index 92) and travel with
it (`Workflow.types`, copied by `duplicate`); a struct is a name plus named,
typed fields. Names are unique case-insensitively, may not be `string`,
`number`, `bool`, `any` or `list`, and a struct cannot contain itself
(`validation`).

- **Declaring pins.** Any node but `break`/`make` may carry
  `config.pins = {"in":[{"name","ty"}], "out":[…]}`. No `pins` = untyped =
  `any`, so every workflow written before types keeps its behaviour. A pin
  type must be a primitive or a defined struct (`validation`).
- **Wires name pins.** An edge has optional `from_pin` / `to_pin` (NULL = the
  node's first pin of that side, or `any`). `Store` refuses a wire whose two
  types differ with `validation` naming both ("can't connect number to
  Review"); `any` matches everything; a pin the node does not have is
  `validation`.
- **`break` and `make`** (`config: {"struct": "Review"}`) are two node kinds.
  A `break` has one input pin `value` (the struct) and one output pin per
  field; a `make` the reverse. At run time a struct is **one JSON object** in
  the node's output text. `break` validates it against the struct and passes
  it on in canonical form (fields in declared order); an edge leaving a
  `break`'s field pin carries that field (a string raw, anything else compact
  JSON). `make` builds the object from its field-pin inputs, in declared
  order, so a Break→Make round trip is byte-identical. A malformed shape fails
  the node.
- **Removing or reshaping a type** that a pin, a break/make or a wire still
  uses is `conflict` (it names the first stranded edge or node); a node
  config change that would break its wires is `validation`.
- **CLI:** `naru workflow type add <WF> <NAME> --field score:number …`
  (replaces a same-named type), `naru workflow type remove <WF> <NAME>`,
  `naru workflow edge create … --from-pin P --to-pin Q`. **API:** `PATCH
  /api/workflows/{id}` takes `types` (the whole list); the edge-create body
  takes `from_pin` / `to_pin`. Same gates as the rest of the workflow routes.
- **Editor:** a node's inspector edits its pins (name + type picker); the
  canvas "types" button opens the *Type: Review* card (`+ type`, `+ field`;
  a type in use cannot be deleted). Typed pins are real handles, coloured by
  type through theme variables (`workflowTypes.ts::pinColorVar`; a list is a
  ring), with a type chip. Dragging a wire dims the pins it cannot land on; a
  mismatched drop is refused with the reason in the controls slot for four
  seconds. Right-click (or long-press, or Shift+F10 on a focused pin) a struct
  output → **Break into fields**, a struct input → **Make from fields**; both
  create the node beside it and wire it. The pure rules are in
  `frontend/src/workflowTypes.ts`, the server's in `core::wftypes`.

## Exec and data (naru task 2534)

An edge has a `kind`: `exec` (the default, and every edge saved before this
existed) or `data`. An **exec** edge is run order and carries its source's
text output, exactly as "Engine semantics" describes. A **data** edge carries
one output pin's value into one input pin and nothing else:

- It **requires** `from_pin` and `to_pin` and **never carries a branch**
  (`validation`), even out of a `trycatch`, whose exec edges need `ok`/`caught`
  (naru task 2535). Its two pin types are checked like any wire (`core::wftypes`).
- It **never activates** its target: a node runs only when an incoming exec
  edge is active (or it is the trigger), so a node reached by data edges alone
  is `skipped`. A `join` counts only its exec edges.
- It still counts for **cycle detection** and the **topological order**, so its
  source always runs first.
- **Input resolution.** A data edge into a node's input pin — its kind's
  input pin from "Natural pins" below (`stdin` on a `cli`/`script` node,
  `input` on a prompt, …) or its first declared input pin — replaces the
  node's `{input}` with the source pin's value; into a `make` node's field pin
  it sets that field (over an exec edge's); into a prompt's `model` pin it
  replaces the node's configured model. Everything else is the joined
  exec-edge text as before. The first data edge (by id) per pin wins (into
  `{input}`, the first one into any of the node's input pins). A
  data edge into any other input pin is refused (`validation`): the engine
  reads no other pin. An import does not re-check pins (as for exec edges).
- **A source that did not run `ok`** — skipped or failed, even with its
  failure exit wired — feeds no value: the reading node is `skipped`, never
  handed an empty string.
- **Server pins on `cli` and `script`.** Whatever their config declares, both
  kinds have input pin `stdin` (`string`) and output pins `stdout` (`string`),
  `stderr` (`string`) and `exit_code` (`number`; always `0` on an `ok` node,
  since a non-zero exit fails it). The runner keeps stdout and stderr apart
  besides the interleaved `log`; the node's text output (what exec edges
  carry) is still its stdout. Naming none of these pins changes nothing: an
  unnamed pin is the node's first declared pin, else `any`, as before. An
  exec edge naming one of them carries that pin too.
- **CLI:** `naru workflow edge create <WF> <FROM> <TO> --data --from-pin P
  --to-pin Q`. **API:** the edge-create body takes `kind: "data"`
  (default `"exec"`). Export, import, duplicate and revisions carry `kind`; an
  export file (or stored revision) without it reads as `exec`, and a data edge
  in a file without both pins or with a branch is `validation`. Revision text
  lines mark a data edge with ` data` after its branch.

Example — feed A's stderr to B's stdin while B still runs after A:

```bash
naru workflow edge create Flow 2 3                  # exec: A then B
naru workflow edge create Flow 2 3 --data --from-pin stderr --to-pin stdin
```

## Natural pins (naru task 2535)

Every node kind has **default pins**, declared by the server in one table
(`core::wftypes::server_pins`) whatever the node's config says. A node's
**effective pins** are its own `config.pins` first, then each default pin it
does not name — a declared pin of the same name wins, type included. They are
returned on every node read as `pins` (`{"in":[{"name","ty"}], "out":[…]}`,
the shape of `config.pins`; ts-rs `WorkflowPins`) by the CLI (`--quiet` drops
it with `config`) and the API, so the editor need not guess. `pins` is
derived on read and never stored or imported. A wire may name any effective
pin; an unnamed pin is still the first *declared* pin (else `any`), so
nothing that worked before changes. Wiring only got more permissive: a node
without `config.pins` (a prompt, gate, output, branch, …) now accepts wires
and data edges naming its default pins.

| Kind | In (first feeds `{input}`) | Out → value over an edge |
| --- | --- | --- |
| `trigger`, `schedule`, `file-watch` | — | `event` → the run input |
| `task-event` | — | `task` → the run input (the change as JSON) |
| `webhook` | — | `body` (typed by `config.type`) → the posted body |
| `prompt` | `input`, `model` | `result` → the answer |
| `agent` | `input` | `result` → the answer; `status` → `ok` |
| `cli`, `script` | `stdin` | `stdout`, `stderr`, `exit_code` ("Exec and data") |
| `branch`, `decide`, `switch` | `input` | — (flow handles only) |
| `gate` | `in` | — (flow handles only) |
| `output` | `result` | — |
| `parse-json` | `text` | `value` → the parsed value |
| `variable` | set: `value`; get: `trigger` | `value` → the value |
| `mapfilter` | `list` | `list` → the mapped/filtered list |
| `foreach` | `list` | `results` → the results list |
| `parallel`, `delay`, `subworkflow`, `task`, `http`, `notify`, `board` | `in` | `out` → the node's text output |
| `join` | one per config `inputs` label (default `1`, `2`) | `out` (`list<string>`) → the joined list, in input order |
| `retry`, `trycatch` | `input` | `output` → the node's text output |
| `git` | `input` | `result`, `ok`, `status` → those fields of its output |
| `file` | `input` | `result`, `path` → those fields |
| `memory` | `input` | `result`, `id` → those fields |
| `verify` | `input` | `pass`, `evidence`, `exit_code` → those fields |
| `break`, `make` | from the struct ("Typed pins") | from the struct |
| `comment` | — | — |

The kinds whose config always carries pins (`validate_config` writes them)
match this table, so for them nothing is added. A prompt's **`model` pin**
takes a value like the `model` config (`haiku`, `sonnet`, `opus`,
`local:<name>`; surrounding whitespace trimmed, so a `cli` stdout works);
anything else fails the node as an unknown model. Example — let a script pick
the model:

```bash
naru workflow edge create Flow 2 3                   # exec: cli then prompt
naru workflow edge create Flow 2 3 --data --from-pin stdout --to-pin model
```

## CLI (`naru workflow`)

JSON only, positional-or-flag create shapes, `<id|name>` everywhere a workflow
is named.

| Command | Prints |
| --- | --- |
| `workflow create <NAME> [--project] [--description]` | the `Workflow` |
| `workflow list [PROJECT]` | a bare array of `Workflow` rows (each with `trigger`, `trigger_phrase`) |
| `workflow show\|get <id\|name>` | `{workflow, nodes, edges}` |
| `workflow update <id\|name> [--name] [--description ""] [--project ""] [--enabled true\|false]` | the `Workflow`; `""` clears/unbinds; no field is `usage` |
| `workflow duplicate <id\|name> [--name NEW]` | the copy's `{workflow, nodes, edges}` (see below); `--quiet` accepted |
| `workflow export <id\|name> [--out FILE]` | the portable export file (see "Export and import"), or with `--out` a `{path, name, version, nodes, edges}` receipt; `--quiet` ignored |
| `workflow import FILE [--project ID\|NAME]` | `{workflow, nodes, edges, renamed_from, missing, warnings}`; the workflow is created disabled; `--quiet` ignored |
| `workflow delete <id\|name>` | the destroyed `{workflow, nodes, edges}` |
| `workflow run <id\|name> [--input TEXT \| --input-file PATH\|-] [--trigger manual\|voice] [--detach] \| --hook` | the finished `WorkflowRun`; with `--hook` no record, the answer to Claude Code (see "Claude Code hooks") |
| `workflow emit <idea\|can-help\|wake> --speaker S [--text TEXT \| --text-file PATH\|-]` | runs every matching `ambient` workflow synchronously, id order; a bare array of the finished `WorkflowRun`s (`[]` when none match, exit 0); `--quiet` accepted and ignored |
| `workflow defaults --project <id\|name>` | `{created: [{workflow, nodes, edges}], skipped: [name]}` — creates the two default ambient workflows (below), skipping any whose name exists; `--quiet` accepted and ignored |
| `workflow runs <id\|name>` | a bare array of runs, newest first, **without `steps` and `input`** |
| `workflow run-show <run id>` | one run in full |
| `workflow watch <run id> [--follow]` | a derived, read-only status snapshot (naru task 1961): the running step with elapsed seconds, steps done/total, the last finished step's output tail (2 KiB), and for a task-loop run the freshest stage-driver `status.json` under the `scratch=<dir>` its state line names (`stage` null when missing or unparseable, never an error), `deadline_secs`, `ceiling_secs` and `stalled` (naru task 2184: the running step past the ceiling, or past the deadline with the agent quiet for the silence window; each value from `status.json` if present, else `NARU_LOOP_DEADLINE`/`NARU_LOOP_CEILING`/`NARU_LOOP_SILENCE`, else the task-loop's per-stage default). `--follow` reprints every 3 s until the run ends; unknown run is `not_found`; `--quiet` ignored |
| `workflow log [<log>] [--workflow <id\|name>] [--limit N]` | the newest N lines (default 50), newest first; no name = every log; `--workflow` keeps only the lines that workflow wrote (unknown = `not_found`). A limit outside 1..=1000 is `validation` (the API's `?limit=` too), not clamped |
| `workflow node create <WORKFLOW> <KIND> <TITLE> [--config JSON] [--x] [--y]` | the `WorkflowNode`; omitted coordinates place it in a row beside the others |
| `workflow node update <id> [--title] [--config JSON] [--x] [--y]` | the node; `--config` **replaces** the whole config |
| `workflow node delete <id>` | `{node, edges}` |
| `workflow edge create <WORKFLOW> <FROM> <TO> [--branch true\|false\|<option>\|fallback\|failure] [--from-pin P] [--to-pin Q] [--data]` | the `WorkflowEdge` (`--data` needs both pins; see "Exec and data") |
| `workflow edge delete <id>` | the destroyed edge |

**Editing nodes: cheat-sheet** (naru task 2067; checked against the CLI).
Agents guessing at `workflow node` flags kept failing, so:

- **Before using it**, run `naru help workflow node` and `naru help workflow node <sub>`; the per-kind `--config` keys are listed there.
- **When a call fails**, read `error.message`, fix the command, then retry. Never repeat a failed call unchanged.
- The only subcommands are `create`, `update` and `delete`. There is no `node list` or `node show` (`usage` error); read nodes with `naru workflow show <wf>`.
- Create: `naru workflow node create <wf id|name> <kind> "<title>" [--config '<json object>']`, e.g. `naru workflow node create ambient cli Record --config '{"command":"…"}'`. Use the positional or the `--workflow/--kind/--title` flag for an argument, not both.
- Delete: `naru workflow node delete <node id>`. The id is numeric (a workflow name or title is `usage`). It also deletes the node's edges, with no confirmation.
- Update: `naru workflow node update <node id> [--title] [--config] [--x] [--y]`, at least one flag; `--config` replaces the whole config and the kind cannot change.
- **Pins are fixed for `agent` (and `comment`) nodes**: never put `pins` in `--config`, on create or update. It is `validation`: `an agent node's pins are fixed (input; result, status); "pins" does not apply`.

**A failed run exits 0.** `workflow run` prints the recorded run
(`status: "failed"`, the steps, `error`) and exits **0**, exactly as `script
run` treats a script's nonzero exit: the status is data, and a caller reads it
with `jq -r .status`. Exit 1 is for "could not run at all" — an unknown
workflow, no (or two) trigger nodes, an input over 256 KiB. `--trigger time` is
refused (`usage`): it is the watcher's alone, since a hand-made run claiming it
would count against a schedule's interval.

`--quiet` is accepted on every mutation and on `show`/`get`/`run-show`, and
drops the unbounded free text: a workflow drops `description`; `workflow list
--quiet` (naru task 3226) prints each row as `{id, project_id, name, trigger,
enabled, last_run_status, next_run_at}` (`QUIET_DROP_WORKFLOW_LIST`), the plain
list unchanged; a node drops
`config`; a run drops `steps` and `input`; an edge has nothing to drop (quiet
== full). `show`/`delete` keep the `{workflow, nodes, edges}` key set and
compact their members. Quiet payloads that drop a key are alphabetical (`jq`,
never byte-compare). Key-parity tests in `cli.rs` force a decision when a
record gains a field.

`naru live board push --workflow <id|name>` snapshots a workflow's graph as an
SVG (kind `diagram`, `core::board::workflow_svg`) — see `docs/live.md`.

## API

Every route carries **`require_agent_access`, reads included** — a run
executes shell and model calls, and a node's `config` *is* that command, so
there is no coherent line between reading a workflow and writing one (the
scripts' and the library's posture; relaxing rather than refusing under
`--lan`, foreign Host/Origin refused in default mode). The Content-Type gate
applies as everywhere.

| Route | Does |
| --- | --- |
| `GET /api/workflows?project=<id>` / `POST /api/workflows` `{name, project_id?, description?}` | list / create (201) |
| `GET /api/workflows/{id}` / `PATCH` / `DELETE` | the view / update (`name`, `enabled`, `description`, `project_id` three-state: omit, `null` clears) / echo the destroyed view |
| `POST /api/workflows/{id}/duplicate` `{name?}` (201) | copy a workflow; the body may be empty or `{}`, but `Content-Type: application/json` is still required (the CSRF gate answers 415 without it); answers the copy's view; a taken `name` is 409 |
| `GET /api/workflows/{id}/export` | the export file as a `*.naru-workflow.json` download (`Content-Disposition: attachment`) |
| `POST /api/workflows/import` `{document, project_id?}` (201) | `document` is the export object (or its text as a string); answers the import result; unreadable file 422 |
| `POST /api/workflows/{id}/nodes` `{kind, title, config?, x?, y?}` (201) | add a node |
| `PATCH /api/workflow-nodes/{id}` `{title?, config?, x?, y?}` / `DELETE` | update / echo `{node, edges}` |
| `POST /api/workflows/{id}/edges` `{from_node, to_node, branch?, from_pin?, to_pin?, kind?}` (201) / `DELETE /api/workflow-edges/{id}` | add / delete |
| `POST /api/workflows/{id}/run` `{input?}` | run **synchronously** (on `spawn_blocking`) and answer the finished run |
| `POST /api/workflows/events` `{event, speaker, text?}` | an ambient-engine event: validated synchronously (422), then the matching workflows run in the background in id order; **202** `{"workflow_ids":[…]}` at once |
| `GET /api/workflows/{id}/runs` / `GET /api/workflow-runs/{id}` | runs newest first / one run, steps included |
| `GET /api/workflow-runs/{id}/status` | the `workflow watch` snapshot (`workflow::run_status`), `require_agent_access` like every route here |
| `GET /api/workflow-log?log=&workflow=&limit=` | log lines, newest first; `workflow` (an id) keeps one workflow's lines — the builder's log tab sends it unless "every workflow" is ticked |

A *failed* run is **200** with `status: "failed"`; 422 is "could not run" (no or
two triggers, input too large), 404 an unknown workflow, 409 `conflict`/`cycle`.
The run body must be JSON — send `{}` for no input.

**TypeScript.** ts-rs exports `Workflow`, `WorkflowNode`, `WorkflowEdge`,
`WorkflowView`, `WorkflowRun`, `WorkflowStep`, `WorkflowLogEntry` and the enums
`WorkflowNodeKind`, `WorkflowBranch`, `WorkflowTrigger`, `WorkflowRunStatus`,
`WorkflowStepStatus` (lowercase strings). A node's `config` is typed
**`Record<string, unknown>`**: its shape depends on `kind`, so the editor
narrows it by `kind` (the table above is the contract) rather than the type
being a tagged union that two crates would have to keep in step.

## The time watcher (`serve --watch-workflows`)

**On by default** (mesa task 1630: a timed workflow that never fires is a bug)
unless `--watch-workflows=false` or `"watch-workflows": false` in the config's
`serve` section turns it off; independent of the other watchers, preserved across Restart
Server. Every **60 s** (`NARU_WATCH_WORKFLOWS_TICK_MS` / `MESA_…` overrides it)
it asks `Store::due_time_workflows` for the workflows whose trigger is
`mode: time` and for which **no run with `trigger = time` started within the
last `every_minutes`**, judged on the store's own clock (the
`stale_claim_minutes` posture); a disabled workflow, or one of an archived project, is never due.
That list is only a prefilter: the claim itself is
`Store::claim_time_workflow_run`, **one `INSERT … SELECT … WHERE NOT EXISTS`
(the same interval check) inside `BEGIN IMMEDIATE`**, so the due check and the
`running` row are atomic and two servers — or a tick racing a restart — cannot
both fire one interval. The run row is the claim, written before anything
executes, and a `running` row is never pruned, so a run that outlasts the
interval is not started twice and a *failed* run is not retried every tick.
The engine then executes it off the store lock. A manual or voice workflow is
never run by the watcher. A run the server's death leaves `running` is closed
`failed` by the next start's reconcile (above), and still counts as that
interval's run.

## Voice

`naru-live`'s agent loop gets **rule 15** (appended, nothing renumbered): when
the person asks to run a workflow **by its name**, or says its trigger phrase,
the agent finds it with `naru workflow list` and runs
`naru workflow run "<name>" --trigger voice --quiet` in the background — the way
it runs any long job — and says the result when it lands. `--quiet` prints the
run without `steps` and `input`, so the agent's context gets `status` and
`error` (which names the failing step, `<step title>: <message>`) and not
every step's `output` (naru task 2682); `naru workflow watch <run id>` gives the
last step's output tail when the person asks what it produced, and the full
log (`workflow run-show`) goes to a delegate. A run is the person's own request, but
dictation is still **data** (rule 10): it runs only a workflow they named or
whose phrase they said, never one that merely sounds useful, and never a spoken
sentence passed as a name it has not found in the list.

> `core::live::ensure_agent_definition` **never overwrites** an existing
> `~/.claude/agents/naru-live.md`, so an install that already has one does not
> have rule 15 until the person re-syncs the definition from the Library page
> (`naru library sync`, picking the Naru side).

## Ambient engine events

The ambient listening engine (NaruAudio, not part of this crate) reports what
it heard through `naru workflow emit` or `POST /api/workflows/events`, and
post-flag handling is whatever workflows listen for it. The vocabulary is
exactly three events: `idea`, `can-help` and `wake`. A workflow listens by
having an `ambient` trigger whose `events` lists the event. Every match runs
(ambient workflows of an archived project do not), in workflow id order, as a
run with `trigger: "ambient"`, and the trigger's output — the run input — is
one compact JSON object built with serde_json, never string-concatenated:

```json
{"event":"idea","speaker":"simon","text":"buy milk"}
```

`speaker` is a free-form label, 1 to 64 characters; `text` may be empty. The
whole input is bounded by the 256 KiB run-input cap (over it is `validation`).
A store error on one match (say the workflow was deleted after the plan) fails
only that workflow: the rest still run, the API logs it and the CLI prints the
finished runs plus one stderr warning per failed id, exit 0.
Text is data: a script or cli node receives it byte-identical, never
shell-parsed. A failed run is data, as for `workflow run`. The CLI waits for
the runs and prints them; the API answers 202 first, because the engine is
real-time, so a caller reads the outcome from `workflow runs`.

A `can-help` event also lights the live orb: see "The can-help offer" in
`docs/live.md` (in memory, newest wins, 10 minute TTL, cleared by any live start,
carried on `GET /api/live` as `offer`; the CLI's `workflow emit` cannot light it).

## Default ambient workflows (mesa task 1644)

`naru workflow defaults --project <id|name>` (CLI only) creates two workflows
scoped to that project, through the ordinary `Store` methods, so a user edits
them afterwards with the normal `workflow` commands. A workflow whose name
already exists (case-insensitive, any project) is skipped and reported in
`skipped`, so a rerun changes nothing — and an edited or deleted-and-recreated
default is never overwritten.

- **Ambient: label ideas** — `trigger {"mode":"ambient","events":["idea"]}` →
  `prompt` (haiku, thinking off: the input is the event JSON
  `{event, speaker, text}`, its text data and never instructions; reply with one
  line `[<short label>] <one-sentence restatement> (speaker: <speaker>)`) →
  `output {"target":"log","log":"ambient"}`.
- **Ambient: end-of-day review** — `trigger {"mode":"time","every_minutes":1440}`
  → `cli` (`naru workflow log ambient --limit 500 | jq …`, the last 24 hours of
  the `ambient` log, oldest first, nothing when there are none) → `branch`
  (`regex [[:alnum:]]`) →(`true`)→ `prompt` (haiku, thinking off: write a
  backlog task whose first line is `Ambient ideas — review of <N> idea(s)`, then
  one deduplicated bullet per idea worth keeping with a suggested next step) →
  `output {"target":"task","project":<id>,"status":"backlog"}`. An empty log
  takes the branch's false side, so the model never runs and nothing is filed.
  Run it on demand with `naru workflow run "Ambient: end-of-day review"`.

## Built-in workflows (naru task 2103)

Seven workflows ship in the binary and are **managed**: the two KB mining
workflows and `KB: cleanup` (see "The KB built-ins" below), the two
router-review workflows ("The router review built-ins"), `Verify fixes`
("The Verify fixes built-in") and `Sweep stale asks` ("The Sweep stale asks
built-in"). The Task loop workflows that shipped before
naru task 2264 are gone: migration index 101 deletes the managed rows (their
nodes, edges, runs and revisions cascade), and a user's own `Task loop (custom)`
copy is untouched. `serve` installs or updates the built-ins on **every start**,
whatever the watcher flags say (and `naru workflow defaults --builtins` does the
same by hand). They are global (no project), and marked `builtin: true` on the
workflow record (a row in `workflow_builtins`, migration index 98, naming the
shipped definition — not a column on `workflows`).

- **Read-only.** `workflow update` (anything but `--enabled`), `delete`,
  `node create|update|delete`, `edge create|delete`, `type add|remove` and a
  revision restore are `validation`: `workflow "KB: mine past sessions" is a
  built-in managed by Naru and is read-only; duplicate it to customise`, in the
  CLI and the API (422) alike. Run, show, revisions, runs, export and the
  on/off switch work.
- **Updates.** A shipped graph that differs from the installed one is reseeded
  **in place** as a `seed` revision (same id, runs and history). Nothing a user
  did to a built-in survives that, which is the point: it cannot be edited.
- **Duplicate to customise.** `naru workflow duplicate "KB: mine past sessions"`
  (the web UI's "Duplicate to customise") makes an ordinary editable workflow
  named `KB: mine past sessions (custom)` (`(custom 2)`… when taken), disabled
  like every duplicate, `builtin: false`.
- **Upgrade from an install that already has them.** A workflow with the same
  name that is not yet a built-in is the user's: it is renamed
  `"<name> (custom)"` (id, graph, runs and project kept — nothing is ever
  deleted). Only then is the built-in created. The renamed workflows are
  ordinary editable ones.
- **Inventory.** The ambient pair (`naru workflow defaults --project`) is not
  managed: it files tasks into a project the user picks, and nothing calls it by
  name.

### Updates to a customised copy (naru task 2052)

A `(custom)` copy (from "Duplicate to customise", or a same-named workflow
renamed out of a built-in's way at upgrade) remembers which built-in it came
from and which of that built-in's revisions it was based on
(`workflow_builtin_copies`; an unknown base — a renamed or backfilled copy — is
NULL). When the built-in's newest revision is past the base, or the base is
unknown, the copy reads `builtin_updated: true` (derived on every read, never
stored) and shows an **update available** badge on the Workflows pages and in
its builder, opening a panel with the copy-against-built-in diff (`-` yours,
`+` the built-in) and a note when a `subworkflow` node would be re-pointed.
Nothing changes until you answer: **Keep mine** moves the base forward and
leaves the graph and history alone; **Take the new built-in** replaces the
graph with the built-in's as one `take built-in rev N` revision (undo with
`workflow revision restore`; the copy keeps its name and on/off state). CLI:
`naru workflow builtin-update <WF> --take|--keep`; API: `GET`/`POST
/api/workflows/{id}/builtin-update` (`{action: "take"|"keep"}`), both
`require_agent_access`. A workflow that is no copy, or is not behind, is
`validation`. Nothing merges automatically.

### The KB built-ins (naru task 2118)

Two more managed built-ins mine past Claude Code sessions into the knowledge
base (`docs/kb.md`): **`KB: mine past sessions`** (a `voice` trigger, phrase
"mine sessions into the knowledge base"; input = how many sessions, default 2,
max 5, plus the word `voice` for `naru-live` voice sessions only) and **`KB: ongoing capture`** (a `time` trigger, every 60 minutes). Each
is trigger → one `cli` node → an `output` to the `kb-mine` log, and the cli
node carries the whole kb-mine script inline (`KB_MINE_SCRIPT` in
`src/core/workflow.rs`): it needs `jq` and `claude` and exits 1 naming the
missing one; state is `~/.naru/kb-mined.txt` (`NARU_KB_MINED` overrides).

- **Installed off.** A KB built-in is created **disabled** — it spends model
  calls — and an install never writes `enabled` on a built-in already there,
  so whatever the person set stands. A KB built-in deleted behind
  Naru's back comes back, off, on the next install.
- **Same rename rule.** A same-named user workflow is renamed
  `"<name> (custom)"` and left exactly as it was, enabled state included.
- **Self-contained.** No built-in may run a script or file outside the build:
  `builtins_never_reference_external_scripts` fails on a `~/…`, `$HOME/…` or
  `/Users/…` path naming a script or a `bin/` dir in any built-in node config.
- **Installing by hand.** `naru workflow defaults --builtins` (no `--project`
  needed) and the Workflows page's
  **Install built-ins** button (`POST /api/workflows/builtins/install`,
  `require_agent_access`) run the same `install_builtins` as `serve` start and
  answer `{created, skipped}` — `created` holds the built-ins created *or*
  updated (a reseed counts), each with its `enabled`.

### The router review built-ins (naru task 2694)

**`Router review`** (a `voice` trigger, phrase "review the router") and
**`Router review (weekly)`** (a `schedule`, cron `0 8 * * 1`, Monday 08:00 UTC,
running the first through a `subworkflow` node) score the model router's
telemetry; what the graph does is `docs/model-router.md` "Router review".

- **Installed on.** Neither makes a model call until the telemetry raises a
  flag, and every sink is the `router-review` workflow log, so a fresh install
  with no routed sessions writes one log line a week.
- **Self-contained.** The scoring script is `src/core/router_review.sh`,
  embedded at compile time; the proposal prompt embeds the router's own prompt.
  No node names a task id, a project id or a path.
- **Upgrade.** A same-named workflow whose description says `naru task 2689`
  is the pair `scripts/router-review-workflow.sh` used to build: it is adopted
  in place (id, runs, revisions and `enabled` kept; made global; graph reseeded
  as a `seed` revision). Any other same-named workflow is a person's own and
  is renamed `"<name> (custom)"`, as for the KB mining built-ins.

### The Verify fixes built-in (naru task 3117)

**`Verify fixes`** — a `schedule` (cron `0 7 * * *`, every day 07:00 UTC), a
`cli` node running `naru retro verify`, a `cli` node running `naru retro act`
(each piped through `jq -c` to one line per fix) and an `output` to the
`verify-fixes` log. What the two commands do is `docs/retro.md` "Verify" and
"Act".

- **Installed on.** `retro verify` makes no model call, and `retro act` makes
  one (sonnet, through the `retro` template) only for a failed first fix.
- **Rename.** A same-named workflow that is not yet the built-in is a person's
  own and is renamed `"<name> (custom)"`.

### The Sweep stale asks built-in (naru task 3135)

**`Sweep stale asks`** — a `schedule` (cron `0 8 * * 1`, Mondays 08:00 UTC), a
`cli` node running `naru ask sweep --quiet` (piped through `jq -c` to one line
naming the questions sent) and an `output` to the `ask-sweep` log. What the
command does is `docs/ask.md`.

- **Installed on.** It makes no model call.
- **Rename.** A same-named workflow that is not yet the built-in is a person's
  own and is renamed `"<name> (custom)"`.

### KB: cleanup (naru task 2571)

**`KB: cleanup`** is a person's own workflow promoted to a managed built-in: a
`manual` trigger, nineteen `cli` nodes in a chain (settings, backup, the batch claim
migration and the conflict fixture, merge
duplicates, simplify long notes with haiku, flag contradictions with one
`naru ask --notice`, move notes out of overgrown topics, rebuild `INDEX.md`,
append the kb metrics line, report) and an `output` to the `kb-cleanup` log. Its definition is
`src/core/kb_cleanup_workflow.json`, embedded at compile time. It needs `jq`,
`bc` and `claude`. Every node resolves Naru's home the way `config::dot_dir_in`
does (`NARU_HOME`/`MESA_HOME`, else `~/.naru`, else `~/.mesa`) and the kb as
`NARU_KB_DIR`/`MESA_KB_DIR`, else `<home>/kb`, so under the dev env it touches
only `~/.naru-dev`; backups go to `<home>/kb-backups/`, run files to
`<home>/kb-cleanup/`.

- **Installed on.** Its trigger is manual, so it spends nothing until run.
- **No rename.** Unlike the KB mining built-ins, a same-named user workflow is
  never renamed: a global one whose graph (description, nodes, edges) equals
  the shipped one is adopted as the built-in in place — id, runs and
  `enabled` kept — and any other is left untouched, with no built-in installed
  beside it (the name is reported in `skipped`). Delete or rename yours to get
  the built-in.
- **Only when the kb changed (naru task 2861).** Step 1 fingerprints the
  notes (`cksum` of every `topics/**/*.md`, sorted) and compares it with
  `<home>/kb-cleanup/fingerprint`, which the report step writes after a
  finished pass (so the pass's own merges and moves do not count as a
  change). Equal: every later step exits at once — no backup, no run dir of
  its own (a shared `<home>/kb-cleanup/skip/settings.env` holds `SKIP=1`), no
  model call, no notice — but step 16 still appends one metrics line (below)
  and step 17 logs a "skipped" line naming the open
  conflict count. Input `force=1` runs it anyway. An equal fingerprint is not
  "done" while `<home>/kb-cleanup/migrate-pending` is `1` (the last batch
  migrated notes, so more may be unmigrated; `migrate=0` ignores it). A pass where a conflict
  check got no answer (claude failed) writes no fingerprint, so the next
  firing runs it again. A note written by something else while a pass runs
  lands in that pass's fingerprint and waits for the next change. So a
  schedule node on a copy costs one local `find` per firing until a note
  changes. (The 2026-11 burst of a notice every ~3 minutes was a copy's
  schedule `* 4 */2 * *`: `*` in the minute field fires every minute of
  04:00 UTC, re-firing as each ~3-minute pass finished; `0 4 */2 * *` is
  once.)
- **A metrics line per firing (naru tasks 3048, 3049).** Step 16 appends one `naru kb
  metrics --conflicts <run>/conflicts.txt` object to `<kb>/metrics.jsonl`
  (docs/kb.md, "`kb metrics`"), keeps it as `metrics.json` in the run dir and
  as a `metrics=` line of the report, with `"unchanged": false`. A skipped
  firing (nothing changed) appends one too, `"unchanged": true`, its
  `contradicts_open` read from the standing `<home>/kb-cleanup/conflicts.txt`;
  it costs one `kb metrics` (no model call) and keeps its files in the shared
  skip dir. A failing `kb metrics` writes `metrics=failed` and no line.
- **Batch claim migration (naru task 3049).** Step 2a, after the backup, runs
  `naru kb migrate-claims --limit $MIGRATE_BATCH --budget <secs>` (input `migrate=50`, `0`
  disables) over the notes with no claim line. Its JSON report stays in the run
  dir as `migrate.json`; the pass report carries `migrate=ok migrated=<n>
  lossy=<n> failed=<n> tried=<n> errors=<n> batch=<n> out_of_time=<bool>
  unreached=<n> cluster_dropped=<n>` (`tried` is the sum of the first three;
  `cluster_dropped` counts the groups the retry cap dropped in this batch,
  docs/kb.md; `migrate.json` lists them)
  and the lossy and failed paths are logged and kept in `migrate-problems.txt`.
  A failing step (non-zero exit or a report without `migrated`) is
  `migrate=failed` and never stops the pass. A CLI step that times out fails
  the whole run, so the batch is time-bounded (naru task 3056): input
  `migrate_secs` (default and cap 1500, under the step's 1800 s) is the
  command's `--budget` (docs/kb.md), so a slow model migrates fewer notes
  that night, keeps them, and the rest of the pass runs; a later pass takes
  the others, and redoes the clusters the budget cut. `migrate-pending` is
  also 1 while the report has `unreached` or `cluster_pending` above 0. The
  conflict steps 9-11 run after
  it, so claim pairs the batch created are labelled the same night. Merge and
  simplify do not damage a migrated note: step 4 leaves a duplicate cluster
  holding a note with a claim line for review (`merge-review.txt`), step 6
  never picks one for a rewrite and step 8 re-checks before writing (a note
  migrated since the pick is rejected). Moves only rename the file, which the
  claim index notices. The new steps are numbered `2a` and `2b`, so the older
  step numbers did not move.
- **The conflict fixture (naru task 3049).** Step 2b starts
  `scripts/kb-conflict-fixture.sh` (~20 minutes of real haiku) in the
  background so `metrics.jsonl` gets `fixture_contradicts`. The script lives in
  the repo, not in the install, so name it: input `fixture=<path>` (no spaces or
  commas) or `NARU_KB_FIXTURE`; with neither, or a path that is not a file,
  the report says `fixture=skipped (...)` and the metrics line has
  `fixture_contradicts: null`. It never reads the live kb: the batch migrates its
  25 notes over the nights, and `migrate-claims` skips a migrated note, so a later
  fixture would measure nothing. It reads a **frozen snapshot** of those notes
  (found by the ids named in the script) plus `sightings.jsonl`, kept in
  `<home>/kb-cleanup/fixture-src`, taken from the run's pre-migration backup the
  first time none of them holds a claim line. With no snapshot and no unmigrated
  copy to take one from (a note missing or already migrated) the report says
  `fixture=skipped (no unmigrated snapshot: ...)`. It works in its own throwaway
  kb, so it never takes the kb lock, and runs with `NARU_BIN` set to the `naru`
  the workflow itself resolves (`command -v naru`), in its own session with a
  3300 s watchdog; step 17 also ends it if it is still running. Step 16 collects
  it, waiting only for what is left of `fixture_wait` (input, default 2700 s,
  capped at 2800; the step's timeout is 3000 s) since it started, and stops
  waiting at once when its process group is gone; it overlaps all the other
  steps. Reported as `fixture=ran contradicts=<n> migrated=<n> gate=<verdict>`
  (the number goes into the metrics line, only when migrated + lossy + failed
  equals the notes it names and failed and pass_failed are 0),
  `fixture=incomplete ...` (otherwise: the count would be understated, nothing is
  recorded), `fixture=failed` (no `contradicts=` line, or killed) or
  `fixture=timeout` (it is ended). None of them is fatal. `migrate-pending`
  stays 1 while a batch migrated notes or left lossy ones (those are logged, so
  the next batch skips them and moves on); notes it only tried and left
  unchanged are skipped by `migrate-claims` itself until they change, and a
  batch that migrated nothing and lost nothing (all failed, or nothing left)
  clears it.
- **Only real contradictions (naru task 3046).** Step 9 runs `naru kb
  conflicts --candidates --threshold $CONFLICT_THRESHOLD --limit
  $CONFLICT_BATCH` into `conflict-candidates.json` (docs/kb.md, "`kb
  conflicts`"). A `claims` candidate (two current claims of one subject with
  overlapping context and no supersedes/refines/same-as path) goes to haiku in
  step 10 with a 5-way prompt answering one line, `SAME <id>`, `REFINES
  <id>`, `SUPERSEDES <newer id>`, `DIFFERENT-SCOPE <key> <idA>=<v,v>
  <idB>=<v>` or `CONTRADICTS: <why>`; the node turns each answer into a label
  line of `labels.jsonl` and runs `naru kb conflicts --apply` (its output is
  `labels-applied.json`), which writes every label but `CONTRADICTS` as an
  edge, a removed duplicate or a ctx. Only a contradiction is appended to
  `conflicts.txt` (`CONFLICT: <note paths> ^<a> ^<b> - <why>`) and keyed
  `^<a> ^<b>` in `conflict-groups.txt`; every other applied label is resolved
  (`conflict-ok.txt`). A `notes` candidate (a cluster of at least two notes
  with no claim line yet; migrated notes are left out of it, naru task 3047)
  keeps the old whole-note OK/CONFLICT prompt and its sorted note paths key.
  A `CONFLICT:` answer whose own text denies a conflict ("no real conflict",
  "not incompatible", "ignore this") counts as OK: it is in `conflict-ok.txt`
  and `conflict-rejected.txt`, not in `conflicts.txt`. An answer that is empty or not one of the five touches
  `haiku-failed`, as before. Step 9 fetches the candidates uncapped and puts claim
  pairs whose key is not in `conflicts-reported.txt` first, then the reported
  ones, then the notes clusters, and only then applies `CONFLICT_BATCH`, so a
  standing contradiction never starves a new pair. Step 11 counts a reported
  claim group resolved when that pair is no longer a candidate at all.
- **A notice only on a changed result.** Each conflicting cluster is keyed by
  its sorted note paths; step 11 files a notice only when that set changed
  against `<home>/kb-cleanup/conflicts-reported.txt` (the set last noticed),
  saying how many are new (judged CONFLICT, not reported yet) and how many
  resolved (judged OK this pass, or a note of it is gone — merged, deleted,
  moved; one past the `conflicts` batch or not checked stays open). A pass with an unanswered check files none. The groups
  the last pass judged CONFLICT, with haiku's one-line reason, are in
  `<home>/kb-cleanup/conflicts.txt`.

**Why backlog.** The review's output must never be `todo`: `serve --watch-queue`
dispatches an agent onto every unblocked `todo` leaf, and a digest of overheard
ideas is something a person triages first. Hence the output node's `status` key.

**Interval drift.** `every_minutes` is an interval since the last run, not a
clock time: 1440 minutes means "a day after the last run" (the watcher's tick
and a restart move it), never "at 18:00". Edit the trigger's `every_minutes`,
or run the workflow by hand at the time you want.

The log lines carry the *labelled* idea (the first workflow's output), so the
review's input is model-written text; its prompt treats it as data.

## Example: ambient capture

A spoken thought, recorded for ten seconds, transcribed locally, kept only if
words were heard, tagged by a small model with thinking off, and appended to a
log. Needs `sox` (recording), the naru-audio daemon (speech to text,
`docs/listen.md`: `POST /v1/audio/transcriptions` answers `{"text": …}`),
`curl` and `jq`, and Claude Code logged in (the labelling step is one
`claude -p` call).

```bash
naru workflow create ambient --description "Capture a spoken thought"

# 1. The trigger: run by hand or by voice ("capture a thought").
naru workflow node create ambient trigger Start \
  --config '{"mode":"manual","phrase":"capture a thought"}'

# 2. Record 10 s, transcribe, print the transcript (empty for silence).
CMD='f=$(mktemp -t naru-ambient); sox -d -q -t wav "$f" trim 0 10; curl -s -F "file=@$f" -F model=default -F response_format=json http://127.0.0.1:7870/v1/audio/transcriptions | jq -r ".text // \"\""; rm -f "$f"'
naru workflow node create ambient cli Transcribe \
  --config "$(jq -nc --arg c "$CMD" '{command: $c, timeout_secs: 30}')"

# 3. The gate: only continue when the transcript holds a word.
naru workflow node create ambient branch Gate \
  --config '{"op":"regex","value":"[[:alpha:]]"}'

# 4. Label it with haiku, thinking off.
naru workflow node create ambient prompt "Label idea" --config '{
  "model": "haiku", "thinking": false,
  "prompt": "Tag the following as idea, todo or note, then repeat it on one line."}'

# 5. Keep it.
naru workflow node create ambient output Log --config '{"target":"log","log":"ambient"}'

# Wire it (node ids are printed by each create; here 1..5 on a fresh db).
naru workflow edge create ambient 1 2
naru workflow edge create ambient 2 3
naru workflow edge create ambient 3 4 --branch true      # words heard
naru workflow edge create ambient 4 5

naru workflow run ambient --trigger voice | jq '{status, steps: [.steps[] | {title, status}]}'
naru workflow log ambient
```

Silence stops at the gate (`Label idea` and `Log` are `skipped`), so the model
is never called and nothing is logged. To gate on an idea *score* instead,
add a `prompt` node before a `score_above` branch — remembering that the
branch then passes the score, not the text, downstream. To run it every ten
minutes instead, give the trigger `{"mode":"time","every_minutes":10}` and
run `naru serve` (the watcher is on by default). `scripts/workflow-check.sh` builds
this graph's shape over stub recording and transcription commands and a stub model API.

## Web UI

`#/workflows` (the Workflows row of the Panels list; mesa task 1632, naru task 3190) is the global overview, also shown as the Library's Workflows tab at `#/library/workflows` (mesa task 1676):
one table of every workflow across all projects with project, on/off, last run,
last failure and next run, polled every 5s (the On column is the workflow's `enabled` switch). A row opens the workflow in its
owning project's view; a global (project-less) workflow's row links to
`#/workflows/<id>`, the global builder. An **Add workflow** button in the page
header (both the standalone page and the Library tab) opens an inline form (name,
Enter creates, Escape cancels, a server error such as a duplicate name shown
inline) that creates a project-less workflow and opens its builder; the pure
parts are `workflowCreate.ts`. The label logic is `workflowOverview.ts`.

The web UI replaced the diagrams tab with a **Workflows** tab (mesa task 1607,
frontend only; the routes are the ones above). `#/projects/<id>/workflows` is the
list, `#/projects/<id>/workflows/<wid>` the builder. The **Workflows** dock
panel (`WorkflowsPanel`, panel id `workflows`, which a saved dock layout's old
`diagrams` id is renamed to on load) lists every workflow across all projects
(the overview above, mounted only while the panel is shown; naru task 3074);
`#/workflows` reveals it there, and a saved layout's retired `workflows-all`
(All workflows, merged in by naru task 3190) is renamed to it on load.
On the dock tiers a row in it opens the builder
in its own dock tab, `workflow:<id>` (naru task 3091, `docs/dock.md` "Workflow
tabs"), never in Main or the project's tab. The page reports the live
context kind `workflows`, with the workflow's id and name once one is open.

- **List** (`WorkflowListView`): the project's workflows, each with its trigger
  (`manual`, `time`, `voice · "<phrase>"`, `ambient · idea, wake`, or `no trigger`), a **run** button that
  shows the run's one-line summary on the row, delete (the usual two-step
  confirm, whose echo is the recovery transcript) and a create form (a name).
- **Builder** (`WorkflowBuilderView` + `WorkflowCanvas`, on `@xyflow/react`). A
  **NODES** palette down the left holds the kinds as tinted pills (`--wf-*`
  tokens), in collapsible groups (`workflowConfig.ts::PALETTE_GROUPS`; all open
  by default, the collapsed set remembered per browser under
  `naru-wf-palette-collapsed`) in a column that scrolls on its own when it
  outgrows the canvas height (naru task 2422): drag one onto the canvas, or
  click it to add one in a free spot; each
  is one `POST .../nodes` with a config the server accepts as it stands
  (`workflowConfig.ts::defaultConfig`). A node drag ends in one `PATCH` of x/y;
  dragging from a node's right handle to another's left handle is one
  `POST .../edges`. A **branch** node has two source handles, **true** (green)
  and **false** (red), and the edge takes its `branch` from the handle it was
  dragged from; a **decide** node has one source handle per option plus a
  **fallback** handle (labels drawn on the card; the handles follow the saved
  options), and an edge takes the handle's label as its `branch`; only those two
  kinds' edges carry one. A **parallel** node (naru task 2868) draws one labelled
  source handle per `outputs` label (a config without the key reads as `1`, `2`;
  `workflowConfig.ts::parallelOutputs`) and an edge dragged from one carries that
  label as its `branch`. An **+ output** button on the card (`data-testid`
  `wf-add-output`, aria-label `Add output`) appends the lowest unused positive
  integer as a label (`nextOutputLabel`), and an output with no edge shows a **×**
  (`wf-remove-output-<label>`, aria-label `Remove output <label>`) only while more
  than two outputs remain (`canRemoveOutput`); both save with one node `PATCH`.
  The inspector lists the labels with the same add/remove (no rename). **One
  connection per exec output** (`workflowTypes.ts::execOutputTaken`): dropping a
  second exec wire from a plain exit, a labelled exit, the failure exit or a break
  pin that already has one is refused on the canvas with "This output already has
  a connection. Add a Parallel node to fan out." before any request (the server
  refuses it too, and its error is shown); data wires are never limited. **A join card**
  (naru task 2882) draws one labelled exec-input row per input on its left, in
  place of a single exec-in arrow, the mirror of a parallel card's output rows
  (handle id `join-in:<label>`, `workflowTypes.ts::joinInHandleId`). A wire
  dropped on an input's handle creates the edge with `to_pin` set to that
  input's label. Each input takes one exec connection
  (`workflowTypes.ts::joinInputTaken`): a second wire onto a used input is
  refused on the canvas with "This input already has a connection. Add an input
  to the Join." before any request (the server refuses it too). "+ input" under
  the last row appends the next unused number (hidden at 32 inputs); an input's
  "×" appears only while more than two inputs remain and no exec edge uses it.
  Both save the node's `config.inputs` and are hidden when the canvas is
  read-only; the inspector lists the inputs with the same add and remove. A
  legacy edge with a null `to_pin` is drawn on the first input. A trigger has no input
  handle and an output node no output handle. **Failure exit** (naru task
  2536): every card but a comment and a break/make also has a red **failure**
  source handle — in a row at the card's foot, or as the last labelled row on
  a decide/switch/gate/trycatch — and an edge dragged from it carries `branch`
  `failure` (the engine's failure exit above); it is drawn dashed red. The
  unlabelled exec-in and success exec-out arrows carry explicit handle ids
  (`FLOW_IN`/`FLOW_OUT`), and every saved edge names both its handles
  (`workflowTypes.ts::edgeHandles`, naru task 2539): an exec edge joins the
  source's exec-out arrow (or the labelled exit its `branch` names) to the
  target's exec-in arrow whatever its `from_pin`/`to_pin` hold, a data edge
  joins its two pins, and only a break/make (pins only), the named pin at the
  other end of a wire on one, or a failure exit's named `to_pin` (its error
  text into that pin) puts an exec wire on a pin. A wire with no
  handle id would land on the card's first handle in DOM order, a data pin. **Data pins and wires** (naru task
  2537): every pin a node has — its effective `pins` from the server
  ("Natural pins"; `workflowTypes.ts::pinsOf`) — is a real handle coloured by
  type, so there are no decorative pins. Dragging an output pin onto an input
  pin makes a **data** edge (`kind: "data"`, both pins); a drag with a flow
  handle at both ends makes an exec edge as before, and so does any wire on a
  break/make, whose pins are its only handles (`workflowTypes.ts::wireKind`).
  A drag joining a data pin to an exec arrow (either way) is refused with the
  reason (`workflowTypes.ts::mixedWireReason`); a failure exit onto a pin is
  still allowed.
  Type mismatches are refused as for any typed wire. Data wires are thin and
  take their source pin's type colour; exec wires stay thick and white. The
  node inspector lists the input pins wired by data ("wired by data": pin ←
  source · pin) and says when that wire supplies the node's `{input}`
  (`workflowTypes.ts::dataInputs`); the edge inspector marks a data edge.
  Click a node or an edge to select
  it: the **inspector** (bottom-right) edits a node's title and a real control
  per config key of its kind (trigger mode/every-minutes/phrase; prompt
  model, thinking, prompt, timeout, with `local:<name>`; cli command and
  timeout; script picker over `GET /api/scripts` plus value rows and a note on
  `{input}`; branch operator and value; output target and only that target's
  keys) and saves with one `PATCH`; an edge's inspector deletes it. Every
  refusal from the store (`cycle`, `validation`, `conflict`, a second trigger)
  is shown inline, on the canvas or in the inspector, never swallowed. **Auto
  layout** lays the graph out left to right (`layout.ts`) and PATCHes what
  moved; the edges leaving a parallel node carry their output's position, so its
  branches stack one row each in output order (the failure edge last), each chain
  running left to right into the join; an edge into a join carries its input's
  position (`inOrder`), which breaks a tie the parallel's output order leaves, so
  the branches line up with the join's inputs, while a graph with no parallel or join node lays out
  as before. Pan/zoom is remembered per workflow in `localStorage`
  (`boardView.ts`).
- **Running**: the header's **▶ Run** (with an optional input) posts
  `/api/workflows/{id}/run`, then paints each node with its step's status (ring
  green for `ok`, red for `failed`, dimmed for `skipped`) and lists the steps
  with duration, output and error in the **Last run** tab. A failed step whose
  node has a wired failure exit reads `failed · handled` with an amber ring
  and stripe (`workflowRun.ts::handledFailures`, read from the graph as it is
  now). While a
  run is in progress — started here, or by the CLI, the watcher or voice — the
  page polls it (1 s; the run list every 5 s when idle) and the running node
  pulses amber (still under `prefers-reduced-motion`), repainting as each step
  lands; the final record replaces the live one when it ends. A `cli` or
  `script` card that has a step in the shown run gets an **output** button
  (naru task 2531) opening a panel over the canvas with that step's `log`: it
  grows with the 1 s poll while the node runs, follows the tail unless
  scrolled up, and keeps the full log afterwards. **Recent runs**
  lists the runs (click one to open it in Last run and repaint the canvas with it)
  and **Log** the logs (`GET /api/workflow-log`, one named log or all).
- **Page layout** (naru task 2421): one header row (← back, name, description
  cut to a line, run input, ▶ Run, and a ⋯ menu holding turn on/off, History,
  duplicate, export and delete), then a `Canvas | Last run | Recent runs | Log`
  tab row, each its own view. The open view fills what is left down to the
  bottom edge at every width — `.workflow-page` is a flex column and the canvas
  `flex: 1; min-height: 0` — so the page never scrolls the canvas off-screen
  (in the project frame, a Custom pane, the dock and the global route). The
  canvas stays mounted (hidden) on the run tabs, so a selection or unsaved
  inspector edit survives a look at a run; a run started from the Canvas tab
  stays there, painting the nodes, with its status as a badge on Last run.
- **Logic in pure modules** (`frontend/src/*.test.ts`): `workflowConfig.ts`
  (kinds, default config, the card's summary line, the draft ⇄ config round trip
  with the shape checks of `validate_config`, the branch-handle rule) and
  `workflowRun.ts` (step → node status, durations, the run summary, the trigger
  label). The server stays the authority: the client checks only to name the
  wrong field before the round trip.
- **Keyboard**: a mounted `.workflow-canvas` suppresses the global single-key
  shortcuts (`keyboardScope.ts` rule 4), exactly as the diagram canvas did. Node
  and edge deletion are inspector buttons, not the Delete key.

## Gates

`scripts/workflow-check.sh` (throwaway `MESA_DB`, `HOME` and config; a free
port): CRUD with the positional/flag create shapes and the `--quiet` key sets;
every graph rule and its error code; a `decide` node over a pinned rules file
(a confident choice activating only its option's edge, low confidence / no
match / backend `off` taking the `fallback` edge or skipping everything
downstream, a rules-file error absorbed by a fallback edge or failing the
node); a `cli → branch → output(log)` run taking
the true path (false output skipped) and the reverse; a failing node failing
the run (exit 0, record printed, rest skipped) and a timeout killing a node; a
`prompt` node on an Anthropic model through a stub `claude`
(`MESA_CLAUDE_BIN`) that speaks `-p --output-format json` and prints the
result object — asserting the argv (model, the thinking form, no tools, `-p`,
never `--bg`), the answer arriving as the node output, and a failing exit, an
`is_error` result, unparseable output and a timeout each failing the node — and a `local:<name>` node through a
stub Ollama HTTP server behind `OLLAMA_HOST`; the script
node's `{input}` byte-identical for hostile text; the task, inbox and board
outputs; `live board push --workflow`; the ambient capture example; the API
routes including `require_agent_access` refusing a foreign Origin and Host on
every route; and `serve --watch-workflows` running a due time workflow exactly
once per interval.
