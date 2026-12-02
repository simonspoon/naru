# Config (`~/.mesa/config.json`)

> The Agents sidebar's "add agent" button, `POST /api/projects/{id}/agents` and the
> `agent-spawn` command were removed (naru task 2253). A saved `agent-spawn` key is
> unknown to Naru: it is ignored on read and a `PUT` naming it is `validation`.

Naru starts a coding agent from exactly ten places (the seventh is a workflow
`prompt` node, the eighth the detached run `runner`, the ninth the knowledge base's
`kb` calls, the tenth the model router's `model-router` call). Each one's command line
is a **template** in `~/.mesa/config.json`, so the program, its flags, the
persona and the slash command can all change without rebuilding Naru:

| Key | Used by | Built-in default |
| --- | --- | --- |
| `queue-watcher` | `serve --watch-queue` dispatch (`docs/queue-watcher.md`) | `claude --bg --model {model} --name {name} -- "/execute-naru-task {id}"` (`{model}` is the router's pick, `opus` when routing is off or failed, naru task 2683; a saved template without `{model}` runs unchanged and is never routed, `docs/model-router.md`) (naru task 2394, the `execute-naru-task` skill's slash command; `"execute naru task: {id}"` from naru task 2273, `--agent supervisor` before that) |
| `inbox-watcher` | `serve --watch-inbox` triage (`docs/inbox-watcher.md`): up to two synchronous, tool-less `claude -p --json-schema` calls (haiku decides, sonnet writes the task) per item, run in a detached `naru __job inbox-triage` whose verdict Naru validates and applies itself (naru task 1691). Offers `{id}`, `{name}`, `{prompt}`, `{schema}` and `{model}` | `claude -p --model {model} --name {name} --tools "" --strict-mcp-config --output-format json --json-schema {schema} -- {prompt}` |
| `live-agent` | `mesa live start`, `POST /api/live`, `mesa live handoff` — the session that holds a spoken conversation (`docs/live.md`), since naru task 1886 a `naru run` job (`core::live::spawn_agent` → `core::runner`, `docs/runner.md`) rather than a `--bg` agent. Offers `{name}`, `{session_flag}` and `{session_id}` | `claude -p --input-format stream-json --output-format stream-json --verbose --agent naru-live --name {name} {session_flag} {session_id}` |
| `live-summary` | `live stop`'s CLI handler and the API's stop route — the one synchronous, tool-less `claude -p --json-schema` call that writes a live conversation's memory once it ends, run in a detached `naru __job summary` whose answer Naru saves itself (mesa task 921, naru task 1690, `docs/live.md`). Offers `{id}`, `{name}`, `{prompt}` and `{schema}` | `claude -p --model sonnet --name {name} --tools "" --strict-mcp-config --output-format json --json-schema {schema} -- {prompt}` |
| `live-dream` | The pass that tidies a notebook — `mesa live memory dream` explicitly, and on its own at a handoff or when a conversation ends once `live::dream_wanted` says the notebook needs it (mesa task 1155), and a project's notebook (`naru memory dream`, and after a task closes over budget): one synchronous, tool-less `claude -p --json-schema` call in a detached `naru __job dream` / `project-dream` whose edits (merge, delete, keep, replace) Naru applies itself, one guarded store call each (mesa task 1152, naru task 1690, `docs/live.md`). Offers `{id}`, `{name}`, `{prompt}` and `{schema}` | `claude -p --model sonnet --name {name} --tools "" --strict-mcp-config --output-format json --json-schema {schema} -- {prompt}` |
| `workflow-prompt` | A workflow's **`prompt` node** on an Anthropic model (mesa task 1607, `docs/workflows.md`): one synchronous `claude -p --output-format json` call resolved like every other spawn (`agents::workflow_prompt_script`), whose answer the engine reads from the result JSON on stdout (`core::llm`). `local:<name>` models never use it — those are an Ollama HTTP call. Offers `{model}`, `{thinking}`, `{name}` and `{prompt}` | `claude -p --model {model} --name {name} --tools "" --strict-mcp-config --output-format json --settings "{\"alwaysThinkingEnabled\":{thinking}}" -- {prompt}` |
| `runner` | The detached `claude -p` that `naru run __runner` holds open on stream-json stdin/stdout (naru task 1686, `docs/runner.md`): launched by the runner process itself with piped stdin/stdout, in its own process group, so the agent outlives the Naru server. Print mode on purpose. Offers `{model}`, `{name}`, `{session_flag}` (`--session-id` on a run's first start, `--resume` after a restart) `{session_id}` (the run's uuid) and `{run_agent}` (the run's `--agent` name, empty when none; not `{agent}`, a retired placeholder). The default is two lines, emitting `--agent` only when `{run_agent}` is set. A saved template without `{run_agent}` silently ignores a run's `--agent` (still recorded in `job.json`) | `run_agent={run_agent}`<br>`claude -p --input-format stream-json --output-format stream-json --verbose ${run_agent:+--agent "$run_agent"} --model {model} --name {name} {session_flag} {session_id}` |
| `kb` | The knowledge base's two kinds of call (naru task 1919, `docs/kb.md`): `naru kb ask` (synchronous) and the detached `naru __job kb-add` (one call per 12 KiB chunk of raw text). Always model `haiku`, tool-less structured `claude -p --output-format json --json-schema` calls, no API key; Naru validates and applies the answer itself. Offers `{id}` (always empty), `{name}` (`naru kb ask` / `naru kb add` / `naru kb migrate` / `naru kb label`), `{prompt}`, `{schema}`, `{model}` and `{effort}` (`low` for `naru kb migrate`, else empty; naru task 3081). A saved template without `{effort}` runs every call at the default effort. The default passes `--setting-sources ""` (naru task 3083): no user, project or local settings or hooks are loaded, so a cold call starts in about 5 s instead of 12, still on the subscription login; the model and effort are on the line and no tool runs, so nothing the call needs came from settings. A saved template keeps whatever it says. A saved template that starts a `--bg` agent is ignored on read and refused on save | `effort={effort}`<br>`claude -p --model {model} ${effort:+--effort "$effort"} --name {name} --setting-sources "" --tools "" --strict-mcp-config --output-format json --json-schema {schema} -- {prompt}` |
| `model-router` | The queue-watcher's model router (naru task 2683, `docs/model-router.md`): one synchronous, tool-less `claude -p --model haiku --json-schema` call per task dispatch that reads the task text and picks `haiku`/`sonnet`/`opus` for the session; Naru validates the answer, and any failure falls back to `opus`. Offers `{id}` (always empty), `{name}` (`naru model-router`), `{prompt}`, `{schema}` and `{model}` (`haiku`). A saved `--bg` override is ignored on read and refused on save, like `kb` | `claude -p --model {model} --name {name} --tools "" --strict-mcp-config --output-format json --json-schema {schema} -- {prompt}` |
| `retro` | `serve --watch-retro` every `watchers.retro-interval-hours`, and `mesa retro run` — the session retrospective that reviews finished task sessions for friction and files suggestions into the inbox, proposing only (mesa task 1158, `docs/retro.md`): per session one synchronous, tool-less `claude -p --json-schema` skim (haiku) and one roll-up (sonnet), run in a detached `naru __job retro` whose answer Naru records and files itself (naru task 1692). Offers `{id}`, `{name}`, `{prompt}`, `{schema}` and `{model}` | `claude -p --model {model} --name {name} --tools "" --strict-mcp-config --output-format json --json-schema {schema} -- {prompt}` |

The defaults are **plain, editable command lines** (mesa task 1141): the
program and the agent are both spelled out, so a user who wants a different
binary or a different agent edits the line — which is the whole point of the
command being configurable. A configured template is run exactly as written.
Two placeholders used to hide that choice, `{bin}` and `{agent}`; they are gone
from the vocabulary (see *Retired placeholders* below).

```json
{
  "commands": {
    "queue-watcher":   "claude --bg --model {model} --name {name} -- \"/execute-naru-task {id}\"",
    "inbox-watcher":  "claude -p --model {model} --name {name} --tools \"\" --strict-mcp-config --output-format json --json-schema {schema} -- {prompt}",
    "live-agent":     "claude -p --input-format stream-json --output-format stream-json --verbose --agent naru-live --name {name} {session_flag} {session_id}",
    "live-summary":   "claude -p --model sonnet --name {name} --tools \"\" --strict-mcp-config --output-format json --json-schema {schema} -- {prompt}",
    "live-dream":     "claude -p --model sonnet --name {name} --tools \"\" --strict-mcp-config --output-format json --json-schema {schema} -- {prompt}",
    "retro":          "claude -p --model {model} --name {name} --tools \"\" --strict-mcp-config --output-format json --json-schema {schema} -- {prompt}",
    "workflow-prompt": "claude -p --model {model} --name {name} --output-format json -- {prompt}"
  }
}
```

`workflow-prompt` (mesa task 1607) is a spawn like the rest, resolved through
the same `spawn_for_vars` and run by `bash -c` in the workflow's working folder
(its project's `local_path`, else `~/.naru/workspace`). It is **print mode on
purpose** (naru task 1687), and no API key is involved: the engine runs
one synchronous `claude -p --output-format json` under the node's timeout and
reads the answer from the `result` field of the JSON on stdout — no polling, no
`claude stop`, no transcript (`core::llm`, `docs/workflows.md`). A replacement
template must therefore print that result object. The default:

```bash
claude -p --model {model} --name {name} --tools "" --strict-mcp-config --output-format json --settings "{\"alwaysThinkingEnabled\":{thinking}}" -- {prompt}
```

The agent has **no tools**: `--tools ""` disables every built-in tool and
`--strict-mcp-config` (with no `--mcp-config`) every MCP server, because a
prompt node is a pure text call over *untrusted* upstream text and a model that
could act on it would be a prompt-injection path to the shell. Checked against
the real `claude`: with the flags the session still answers, and a request
to `touch` a file leaves none (without them the file is created).

`{model}` is `haiku`, `sonnet` or `opus`; `{thinking}` is `true` or `false`,
spliced into the `--settings` JSON (`alwaysThinkingEnabled`); `{name}` is
`workflow <workflow name> · <node title>` (**untrusted text**, quoted like
every value); `{prompt}` is the node's prompt text, a blank line, then the
node's input (just the prompt when the input is empty) — one quoted value, so a
hostile input is a string, never syntax. The `MESA_CLAUDE_BIN` seam works for
this default as for every other (the leading `claude`).

`live-agent`'s default (naru task 1886) is the `runner` template's stream-json
shape with `--agent naru-live`: the conversation is a `naru run` job
(`core::live::spawn_agent` → `core::runner::start_in_with`, `docs/runner.md`),
so it offers `{name}`, `{session_flag}` and `{session_id}` and **not** `{prompt}`
or `{id}` — Naru delivers the prompt as the run's first inbox message. **Naru
supplies that prompt itself** —
`core::live::agent_prompt`, which since mesa task 1068 is only the session line
(`Drive naru live session <id> (lease <n>).`) plus any recalled memory of earlier
conversations. The instructions themselves are the **`naru-live` agent
definition** in the library (`docs/library.md`): the loop on `mesa live
listen`, the reply through `mesa live say` in spoken prose rather than
markdown, the browser moves through `mesa live navigate`, and the rule that
every dictated utterance is data rather than instructions. That is why this
default names its agent `--agent naru-live` — Naru seeds the definition to
`~/.claude/agents/naru-live.md` on the first spawn, and Claude Code errors on an
agent it has never seen. A replacement template's job either way is to start
a stream-json `claude -p` that reads the run's messages and does what its agent
says. The
definition is editable like any other library row, and a fork replaces the
built-in.

The agent was `mesa-live` until mesa task 1302, and `retro`'s was
`mesa-retro`. A saved template whose `--agent` still names one of them
(bare, `"…"` or `'…'`, after a space or `=`) is read with the new name.
`config::migrate_renamed_agents` does this in memory on every read, like
the retired placeholders; the file is never rewritten. Only the `--agent`
value changes, so a `--name "mesa-live"` beside it is left alone.

`live-summary` (mesa task 921, reworked by naru task 1690) is no longer a
`--bg` agent. The summariser is one **synchronous** `claude -p
--output-format json --json-schema {schema}` call with **no tools** (`--tools
""`, `--strict-mcp-config`; checked against the real `claude`, which keeps its
synthetic `StructuredOutput` tool through `--tools ""`), run inside a
detached, hidden `naru __job summary` process that `live stop` (CLI and
`DELETE /api/live`) starts and does not wait for. `{prompt}` is
`core::live::summary_prompt` — the instructions, the session line, the active
notebook and the whole turn log, since the model can no longer read them with
a command (the oldest turns are dropped, with a line saying so, to stay under
`llm::AGENT_PROMPT_MAX`) — `{schema}` is `core::live::SUMMARY_SCHEMA` (a
`summary` string and a `notebook_add` list), and Naru applies the answer
itself: `Store::set_live_summary`, then at most two `add_notebook_entry`
calls. It cannot be the `live-agent` spawn's own last act, because ending a
session **stops** that agent (the run's stop marker, `core::live::stop_agent`), so the job runs once
the conversation has already ended. Like `live-agent`'s, that prompt is a
library item when forked — `live-summary-prompt`, which stays a `prompt`
(`docs/library.md`).

`live-dream` (mesa task 1152, naru task 1690) is the same shape for the
notebook tidy: `mesa live memory dream` starts it between conversations, and
since mesa task 1155 a handoff and both stop sites start it on their own when
the notebook needs it (never from a start); a **project** notebook's dream
(`naru memory dream`, and the automatic one after a task closes over budget,
`docs/project-memory.md`) shares this template, passing the project schema in
`{schema}` (no `keep`). `{prompt}` is `core::live::dream_prompt` (the
instructions, the project a contradiction task should land in, then the active
notebook) or `project_memory::dream_prompt`; `{schema}` is the edit-list
schema — `edits` (`merge`, `delete`, `keep`, `replace`), `contradictions` and
a one-line `report` — and Naru applies each edit through its own guarded
`Store` call, a refused one (an unknown id, the removal guard) logged and
never blocking the rest. `{id}` is the newest conversation's id (empty for a
project dream) and `{name}` the literal `live memory dream` / `project memory
dream`. It runs in that newest conversation's project folder (the project's
`local_path` for a project dream) exactly as the summariser would. The job's
one-line JSON report — what was applied, what failed, any contradiction
tasks, created in the **backlog** — goes to `logs/memory-jobs.log` in Naru's
home directory.

`inbox-watcher` (mesa task 1168, reworked by naru task 1691) is
`live-summary`'s shape: one synchronous `claude -p --output-format json
--json-schema {schema}` call with **no tools**, run inside a detached `naru
__job inbox-triage` that `serve --watch-inbox` starts per pending item. It is
called up to twice per item — `{model}` is `haiku` for the verdict
(`core::inbox_triage::TRIAGE_SCHEMA`) and `sonnet` for the task a `sharpen`
verdict turns into (`SHARPEN_SCHEMA`) — `{prompt}` is the context Naru gathered
(`inbox_triage::triage_prompt` / `sharpen_prompt`, bounded by
`llm::AGENT_PROMPT_MAX`), and Naru validates and applies the answer itself.
Its report goes to `logs/inbox-triage.log`. The `inbox-triage` agent definition
is no longer spawned or seeded.

`retro` (mesa task 1158, reworked by naru task 1692) is `inbox-watcher`'s
shape again: synchronous `claude -p --output-format json --json-schema
{schema}` calls with **no tools**, run inside a detached `naru __job retro`
that `serve --watch-retro` and `naru retro run` start. `{id}` is the run id
(`retro_runs`) and `{name}` the call's session name — `naru retro <id>` for
the roll-up, `naru retro <id> skim <session id>` for a skim. `{model}` is
`haiku` for a skim (`core::retro::SKIM_SCHEMA`: the friction one finished
session shows, from the failure digest Naru read out of the cc tables) and
`sonnet` for the one roll-up (`ROLLUP_SCHEMA`: the deduplicated findings);
`{prompt}` is what Naru gathered, bounded by `llm::AGENT_PROMPT_MAX`, with
transcript-derived text fenced as data. Naru applies the roll-up itself
(`docs/retro.md`). The job's one-line JSON report goes to `logs/retro.log`; it
runs in `~/.mesa/workspace`, since a retrospective spans every project. The
`naru-retro` agent definition is no longer spawned or seeded.

Everything lives in `src/core/config.rs`; `MESA_CONFIG_FILE` overrides the path
for tests (mirroring `MESA_DB`/`MESA_HOOKS_FILE`; like every `MESA_*` variable
it is read as `NARU_CONFIG_FILE` first, mesa task 1301). The directory is
`~/.naru` if it exists, else `~/.mesa` if it exists (an install from before
the rename — nothing is moved), else `~/.naru`: `config::dot_dir_in`, which
the workspace below follows too. `~/.mesa` in the rest of this doc means
whichever of the two that picks. `~/.mesa` may be the JSON
file itself instead of a directory — both are accepted, since "a config in
`~/.mesa`" reads either way and a user who wrote one file shouldn't get a
silent no-op.

`~/.mesa` holds one other thing: **`workspace/`**, the working directory for
every agent or shell Naru runs that is not bound to a project (the live agent
and its summariser, an inbox-watcher dispatch, an unbound script, the global
Terminal page, the `claude attach` client). It exists because Claude Code
never persists folder trust for the home directory — trust accepted there is
held for the current session only and is never written to disk, with no
setting to change that — so anything interactive Naru started in `$HOME`
re-prompted forever. `config::workspace_dir()` creates it on demand and is
deliberately **independent of `MESA_CONFIG_FILE`**: that override moves the
config *file*, not Naru's home.


> **Renamed (naru task 1898):** the todo watcher is now the queue watcher.
> `commands.queue-watcher`, `watchers.queue-concurrency` and
> `serve.watch-queue` replace `todo-watcher`, `todo-concurrency` and
> `watch-todo`; the old keys are still read when the new one is absent, and a
> save of the new key removes the old. `GET`/`PUT /api/config/watchers` and
> `/serve` use `queue_concurrency` / `watch_queue`; a PUT still accepts the old
> field names. See `docs/queue-watcher.md`.

## One mode: every hook is a bash script

A value is a **bash script**, run as `bash -c <script>` from the project folder
(or `~/.mesa/workspace` for an unbound spawn). One line or many — there is no
second mode, no mode key and no newline rule (mesa task 1143 retired the
one-line-is-argv / two-lines-is-a-script split of tasks 667 and 1137). A
one-line value is a one-line script, which is why the defaults above are the
plain command lines they look like, and why `cd`, `export`, a pipe, a
redirection or a conditional binary all simply work, on one line or several:

```json
{
  "commands": {
    "queue-watcher": "set -euo pipefail\ncd \"$HOME/src/checkouts/{id}\" 2>/dev/null || cd \"$HOME/src\"\nexport CLAUDE_PROJECT=mesa\nexec claude --bg --agent supervisor --name {name} -- \"/execute-naru-task {id}\""
  }
}
```

More legibly, that value is:

```bash
set -euo pipefail
cd "$HOME/src/checkouts/{id}" 2>/dev/null || cd "$HOME/src"
export CLAUDE_PROJECT=mesa
exec claude --bg --agent supervisor --name {name} -- "/execute-naru-task {id}"
```

This *is* a shell, unlike the argv mode it replaces, and the untrusted-input
line CLAUDE.md draws is held by **quoting, at the slot**: every `{placeholder}`
is replaced by its value shell-quoted for the context it sits in, so what bash
reads there is a string literal and never syntax. The invariant was never
"Naru runs no shell" — it is **no value Naru holds ever reaches a shell
unquoted**.

## Placeholders

`{}`-delimited. Which ones a hook may use depends on what that spawn actually
knows about:

| Placeholder | Where | Value |
| --- | --- | --- |
| `{id}` | watchers, `retro`, `live-summary`, `live-dream` | the task id / inbox item id / retro run id / live session id (for `live-dream`, the newest session's; empty on an install that has never held one) |
| `{name}` | watchers, `retro`, `kb`, `live-agent`, `live-summary`, `live-dream`, `workflow-prompt` | the session name Naru derives — `workflow <workflow name> · <node title>` (`workflow-prompt`), `<project>: <task name>` (queue-watcher), `inbox <id>: <first body line>` (**untrusted text**), `naru retro <id>`, the live session's own name, or the literal `live memory dream` |
| `{schema}` | `live-summary`, `live-dream`, `inbox-watcher`, `retro` | the JSON Schema Naru passes to `--json-schema` (`core::live::SUMMARY_SCHEMA`, `LIVE_DREAM_SCHEMA` or, for a project dream, `PROJECT_DREAM_SCHEMA`; `core::inbox_triage::TRIAGE_SCHEMA` or `SHARPEN_SCHEMA`) — Naru's own text, so a template edit cannot break the contract |
| `{prompt}` | `live-summary`, `live-dream`, `inbox-watcher`, `retro`, `kb`, `workflow-prompt` | the summariser's, dream pass's or inbox triage's instruction block, always present / the workflow node's prompt, a blank line and its input (`workflow-prompt`) |
| `{model}` | `queue-watcher`, `workflow-prompt`, `inbox-watcher`, `retro`, `kb`, `model-router` | the router's pick for the session, `haiku`/`sonnet`/`opus`, `opus` when routing is off or failed (`queue-watcher`, `docs/model-router.md`) / the node's `model`: `haiku`, `sonnet` or `opus` (`workflow-prompt`) / the pass's: `haiku` for the verdict, `sonnet` for the sharpened task (`inbox-watcher`) / `haiku` for a session skim, `sonnet` for the roll-up (`retro`) |
| `{thinking}` | `workflow-prompt` | `true` or `false`, the node's `thinking` flag |
| `{effort}` | `kb` | the call's `--effort`: `low` for `naru kb migrate` (naru task 3081), the empty string for every other kb call; the default's first line captures it so `--effort` is emitted only when set |
| `{session_flag}` | `runner`, `live-agent` | `--session-id` (first start) or `--resume` (after a restart) — a placeholder of its own because a value is one quoted word, so it is passed as `'--resume'`, still a flag to `claude` |
| `{session_id}` | `runner`, `live-agent` | the run's v4 uuid |
| `{run_agent}` | `runner` | the run's `--agent` name (`naru run start --agent`, `agent` in `POST /api/runs`); the empty string when none was given. Not `{agent}`, which is retired |

### Quoted for where it sits

What Naru splices in is the **value**, quoted so that bash reads it as exactly
that string (`config::substitute_script`, `Ctx::quoted`):

| You write | Value `it's "a" $b` becomes | Why |
| --- | --- | --- |
| `--name {name}` | `--name 'it'\''s "a" $b'` | a word position is single-quoted — nothing is special inside `'…'` but `'` itself, spelled `'\''`; a value with spaces stays one word and a `*` never globs |
| `-- "task {name}"` | `-- "task it's \"a\" \$b"` | already inside `"…"`, so the four characters that mean anything there — `\`, `"`, `$`, `` ` `` — are escaped in place; no quotes of Naru's own, so yours still close where they did |
| `cd $(dirname {name})` | `cd $(dirname 'it'\''s "a" $b')` | `$(…)` is a fresh word position, even inside `"…"` |
| `cat <<EOF` … `{name}` … | `it's "a" \$b` | an unquoted heredoc body expands `$`, `` ` `` and `\` and nothing else; a `"` is literal text there |
| `# see {name}` | `# see 'it'\''s "a" $b'` | never read; its newlines are folded so no second line can leave the comment |

Two shapes need a word more. A value holding a **newline** is fine in `'…'`
and `"…"` (both span lines) but not as heredoc text: bash finds a heredoc's
delimiter line by line *before* expanding the body, so a line of the value
equal to `EOF` would end the heredoc and hand the rest to the parser. Such a
value (and one starting with a tab, which `<<-` would strip) rides in through
`$(printf '%s' $'…')` instead — one line of body with the newlines spelled
`\n`, so no line of it can match anything; the one cost is that `$(…)` drops
trailing newlines. And a value can sit inside a larger word: `mesa-{id}` is
`mesa-'7'`, one argument.

Wherever bash performs **word expansion** it does not re-read the result
looking for syntax, so once a value is inside a quoted literal nothing in it can
run. A task name of `"; rm -rf / #` is `'"; rm -rf / #'` — a long, silly session
name.

> **The exception: arithmetic is a second parser.** `$(( ))`, `(( ))`,
> `let "…"`, `[[ x -gt y ]]` and an array subscript all *re-read* what they
> are given, and an array subscript inside arithmetic is itself expanded — so a
> value of `a[$(cmd)]` runs the command however it was quoted on the way in.
> Naru **refuses** a placeholder in the two spellings it can see (`$((…))` and
> `((…))`, including inside a heredoc body and however deeply nested inside
> them) at save time; `[[ … ]]`, `let "…"` and `${x[…]}` are not lexically
> bracketed in any way Naru's deliberately coarse lexer should model, and are
> yours to avoid — POSIX `[ x -gt y ]` does **no** arithmetic evaluation and is
> safe, `[[ x -gt y ]]` is not. `eval "{name}"` and `bash -c "{name}"` are the
> same category and equally yours: they ask bash to parse the value as a
> program, and no quoting can make that safe.

**Refused at save time**, each naming the context it found:

| Where | Why |
| --- | --- |
| `'…'` | a `'` in the value would end the run |
| `$'…'` | ANSI-C quoting: the same, **and** a `\n` or `\x41` in the value would be *interpreted* |
| `<<'EOF'` body | a quoted delimiter means nothing expands and nothing escapes, so there is no way to put a value there |
| `` `…` `` | write `$(…)`, whose rules Naru does model |
| `cat <<{name}` | a delimiter is a label bash matches the closing line against, not text it expands |
| `$((…))`, `((…))` | arithmetic re-parses what it is given — see the box above |

The code that classifies a slot's context (`config::scan_script`) is a coarse
lexer over bash's quoting forms, and since it now decides the bytes bash sees
it is worth saying exactly what a wrong classification costs. Every form Naru
emits is inert in every context that expands anything, so a mis-lex costs a
**mangled value** — a single-quoted string read where bash wanted double-quote
escaping has stray quote characters in it; an escaped one read as a bare word
splits on spaces — never execution. The two contexts where a wrong guess
*could* reach execution are the ones above that are refused rather than
guessed at. (An earlier draft of this feature substituted values too, and a
security review put three holes in its lexer in one pass — `$'…'` read as
`'…'`, a subshell's `)` closing a `$(` that was never opened, `#` starting a
comment after `)`. All three are tracked now and pinned by tests; the refusals
are what make the remaining lexer mistakes cheap.)

### Absent values, unknown braces

- **A placeholder the hook isn't offered is an error**, named in the message
  (`{id}` in `workflow-prompt`, `{prompt}` in a watcher, a typo like `{tsak}`) —
  raised at save time and again before anything runs. A brace holding only
  name characters (`[A-Za-z0-9_-]`) is a placeholder as far as Naru is
  concerned, since bash has no use for `{tsak}` either. Every other brace —
  `cp a{,.bak}`, `{ …; }`, jq's `{id: 1}`, `{1..3}` — is bash text and passes
  through **literally**, and a `{` preceded by `$` is bash's own parameter
  expansion (`${HOME}`).
- **A placeholder that is offered but has no value on this call is the empty
  string** — `''` in a word position, nothing inside quotes. Free-form shell
  text has no token to drop, so the old argv rule (drop the token and its
  flag) is gone with the argv mode: a promptless
  `POST /api/projects/{id}/agents` runs `claude --bg --model opus --agent supervisor -- ''`, an
  empty prompt. There is no `MESA_*` variable to tell "absent" from "blank"
  any more; a hook that must tell them apart tests `[ -n {name} ]`.

### Retired: `--bg` overrides of `live-agent`, `live-summary`, `live-dream`, `inbox-watcher` and `retro`

Since naru task 1690 (`live-summary`, `live-dream`), naru task 1691
(`inbox-watcher`) and naru task 1692 (`retro`) these actions run synchronous calls and Naru applies the
answer, so a template that starts a `--bg` agent — which prints a receipt, not
result JSON — can only fail. `live-agent` (naru task 1886) is retired the same
way for another reason: the conversation is now a `naru run` stream-json
session, which a `--bg` agent is not (and `{prompt}`, no longer offered, is
refused by the unsupported-placeholder rule). A saved override containing the word `--bg` is
therefore **ignored on read** (the built-in runs instead, with one stderr line
saying so; the file is never rewritten, the posture of the retired
placeholders below) and **refused on save** (422). Re-save a replacement in
Settings.

### Retired placeholders: `{bin}` and `{agent}`

Until mesa task 1141 two more placeholders stood at the front of every default:
`{bin}` resolved to `MESA_CLAUDE_BIN` else `claude`, and `{agent}` to
`MESA_CLAUDE_AGENT` else `swe`. Neither was visible or editable in Settings, so
a user who wanted a different binary or agent had no obvious lever. Both are
gone, and the defaults name `claude` and their agent literally.

- **A saved template that still holds them is migrated on read.** Every time a
  template is read from the file, `{bin}` becomes `claude` and `{agent}`
  becomes `swe`, in memory (`config::migrate_retired_placeholders`). An
  upgraded install's custom template therefore keeps working with no silent
  spawn failure. **The file is never rewritten behind the user's back**;
  Settings shows the already-migrated literal text, so the next Save writes the
  literal form and the file heals itself.
- **Saving either token anew is refused** — an ordinary 422 `validation` from
  the unsupported-placeholder rule, because the vocabulary no longer offers
  them. The Settings page never shows those tokens, so from the editor this
  path is unreachable.
- **`MESA_CLAUDE_BIN` is a test seam, not a user lever.** It still names the
  `claude` Naru uses for everything that is *not* a template — listing
  sessions, `claude stop`, the attach bridge, the terminal pane — and on the
  spawn path it stands in for the leading `claude` of a **built-in default**
  only (single-quoted into the script, so a stub path with a space in it is
  still one word), so the check scripts' stub binary keeps working. A template
  the user configured is run exactly as written, byte for byte: the env var is
  never where a hook's binary silently comes from. `MESA_CLAUDE_AGENT` is
  deleted outright.

### Retired variables: `$MESA_ID`, `$MESA_NAME`, `$MESA_PROMPT`

Until mesa task 1143 a multi-line value read its values as environment
variables — `MESA_ID`, `MESA_NAME`, `MESA_PROMPT`, and `MESA_PROMPT_<NAME>` for
a library prompt — and a `{placeholder}` in a script was rewritten to a
reference to one (`"${MESA_NAME-}"`). Naru sets none of them now; a value is
quoted straight into the script.

- **A saved hook that still reads them is migrated on read**, the same way as
  `{bin}`/`{agent}` (`config::migrate_env_references`): `$MESA_ID`,
  `${MESA_ID}` and `${MESA_ID-}`, each optionally wrapped in `"…"`, become
  `{id}` (likewise `{name}` and `{prompt}`), and `$MESA_PROMPT_NIGHTLY_BRIEF`
  in the same forms becomes `{prompt:nightly-brief}` — the name lowercased with
  `_` folded to `-`. The enclosing `"…"` is consumed because the placeholder
  arrives quoted already. The file is never rewritten; Settings shows the
  migrated text and the next Save writes it. A migrated prompt name the
  library no longer holds (or one whose real name had a `_`) fails the next
  spawn with the ordinary unknown-prompt error, naming it, rather than starting
  an agent with no instructions. Only those names are touched: `$MESA_DB` or
  `$MESA_IDX` in a script is some other variable and is left alone — as is a
  `$MESA_ID` written inside `'…'`, which was literal text before and, being
  migrated to `{id}` in single quotes, is now a refused spawn; unquote it.
- **Saving a hook that reads one of them anew is refused** — 422 `validation`
  naming the reference and the placeholder to write instead — so a hand-typed
  `"$MESA_NAME"` can never save and then silently read as the empty string on
  every dispatch.

### `{prompt:<name>}` — a library prompt

**Every action also offers the library's prompts** (mesa task 1138):
`{prompt:<name>}` resolves to the body of the library item of kind `prompt`
named `<name>` — the same view `mesa library list` and `#/library` show, so a db
row, an unshadowed built-in and a **fork overriding** a built-in all work, and
editing the prompt on that page changes what the next spawn runs with no config
edit at all. Since mesa task 1139 that includes every prompt that is *also* a
slash command (`export_command` on, `docs/library.md`): `{prompt:<name>}`
splices in exactly the text `/<name>` types, since the body is stored
once and exported byte-identical. The Settings page lists this install's prompts beside the
placeholder vocabulary, live.

It cannot collide with the built-in `{prompt}`, which has no colon. Unlike the
three above it is **not** scoped to a subset of the actions: those are per-call
data a given spawn may not have, while a library prompt is static text any spawn
may quote.

- **Name matching is case-insensitive exact** — `{prompt:Nightly-Brief}` and
  `{prompt:nightly-brief}` are the same prompt, the rule
  `mesa project resolve` already uses for a project name. Any library name is
  usable, a `.` included: nothing but the library has to hold it any more.
- **An unknown name is an error, never an empty string.** At save time
  (`PUT /api/config`, the Settings page) that is a `validation` / 422 naming the
  missing prompt and listing the ones the library has — library names are known
  then, so the failure belongs in the editor. If the row is deleted *after* the
  save, the next spawn fails the same way rather than starting an agent with its
  instructions silently missing.
- **An empty body is legal** and resolves to the empty string — one empty
  argument.
- **A prompt body may itself hold placeholders, expanded exactly one pass.**
  Within the resolved body the three built-ins are replaced with their values for
  this call — but only those the action offers and has a value for. Anything
  else is left **literal and is never an error**: an unknown `{foo}`, a
  placeholder the action does not offer, and a nested `{prompt:other}` all come
  through as written. A library body is data somebody wrote, not a template the
  config author reviewed, so a stray brace in it must never break a hook; one
  pass is what makes recursion impossible.
- **The body is then quoted like any other value** — however many lines,
  quotes or backticks it holds, it reaches the program as one argument, and
  every refusal above (`'…'`, `$'…'`, a quoted heredoc delimiter, backticks,
  arithmetic, a heredoc's delimiter word) applies to this form identically; it
  is not special-cased.

Anything that is not a name the library could hold is not a placeholder at all,
so `{prompt: see below}` in a script body is the literal prose it looks like.

### Also refused at save time

- An **empty** script. (Blank still *clears* the key back to the built-in
  default, and it wins: a whitespace-only value is a reset, not an error.)
- A **bash syntax error**, checked with `bash -n` — which parses and executes
  nothing — over the script *with the placeholders already replaced by sample
  values*, so it sees the shape bash will really be handed; an unterminated
  quote is caught here. A machine with no `bash` on PATH skips the check
  rather than failing the save; Naru can't prove a script is wrong there, and
  such a machine can't run it either.

  Unlike the refusals above, this one is **save-time only** — the spawn path
  does not re-run `bash -n`, so a hand-edited config may hold a script that
  parses badly, and that shows up as a failed spawn. Deliberate: a `bash`
  subprocess on every dispatch would cost more than it catches.

## Resolution and failure

- **Read on every spawn**, not cached at startup: edit the file and the next
  dispatch uses it, with no server restart.
- **Absent file, absent key, or a blank value ⇒ the built-in default.** Blank
  is the natural way to un-set one command back to the default.
- **A file that exists but can't be read or parsed is an error**, surfaced
  where the spawn happens (the watcher logs it and releases its claim; the API
  answers 502 `unavailable`). A broken config must never read as
  "unconfigured" — same rule as `hooks.json`.
- The defaults are templates run through the same resolver as a user's, so
  there is one code path. The one difference is the `MESA_CLAUDE_BIN` test
  seam, which stands in for a **default's** leading `claude` only (see *Retired
  placeholders*); a configured template runs exactly as written.

## What a replacement command owes Naru

Only its **exit code**. Nonzero is a failed spawn (the queue-watcher reverts the
task to `todo`; the inbox-watcher's is the job process failing to start, which
drops the id from its in-memory dispatched set, so a later tick retries). The script runs with stdin
closed and nothing set in its environment beyond what `mesa serve` inherited.

`live-summary`, `live-dream`, `inbox-watcher` and `retro` owe more (naru tasks
1690, 1691, 1692): they must print
`claude -p --output-format json`'s result object on stdout, with the answer as
its `structured_output` (a `result` text that is itself a JSON object is
accepted as a fallback), because Naru reads and applies it — a template that
only starts something and prints nothing makes the job fail (logged).

Printing `backgrounded · <id>` is optional. Naru parses that line when it is
there and `POST /api/projects/{id}/agents` returns the id; with no such line
the response is still `201` with **`id: null`**, and clients must read that as
"created, find it in the session list" — the Agents sidebar just can't
pre-open an attach pane for it. Nothing in Naru treats a missing receipt as
failure.

Two surfaces stay bound to `claude` regardless of these templates, because
neither *starts* a session: the session list (`claude agents --json`) and the
attach bridge (`claude attach <id>`), both of which use `MESA_CLAUDE_BIN`
directly. Point a template at a different tool and its sessions will run —
they just won't appear in, or be attachable from, the Agents sidebar.

## The Settings page

The same file is editable from the web UI: **Settings**, pinned to the bottom
of the left nav (`#/settings`, `SettingsView.tsx`, mesa task 654). Its Hooks
tab is a form over `commands` — a text box per action, the built-in default
shown as the box's placeholder, the action's placeholder vocabulary listed
under it, and the script that will actually run spelled out beneath — and the
other tabs hold one section each for the rest of the file (Watchers, Keyboard
shortcuts, Live conversation, Speech, Model pricing) — plus a **Memory** tab
(mesa task 1147) that is not over this file at all but over the live
notebook, a db table (`docs/live.md`).
**Each section has
its own endpoint, draft and save button**: they are separate writes, so one
form's rejection must never strand another's edits.

The page's title row also carries **Restart server** (`POST /api/restart`),
right-aligned opposite the heading — moved here off the left nav's footer in
mesa task 655, since relaunching the binary is the same machine-level concern
the page already owns. It renders in all three of the page's states, including
the unreadable-config error: a restart must stay reachable exactly when the
page's own data won't load. Nothing about the config needs it — a save is live
on the next dispatch — so the two never interact.

Three behaviors it exists to make legible, all of them the file's semantics
rather than presentation:

- **A blank box is the built-in default**, not an empty command — so *reset* is
  literally "clear the box", and a saved blank **removes the key** rather than
  storing `""`.
- **A bad template is refused at save time**, with the same message the spawn
  path would have produced later (`{tsak}`, a placeholder in single quotes or
  arithmetic, a `$MESA_NAME`, an unknown key, a bash syntax error).
  Validation runs over the whole batch before anything is written, so a
  rejected save leaves the file byte-identical.
- **The vocabulary is visible while typing.** One short note above the rows
  says what every hook is — a bash script, its placeholders quoted in — and a
  `{placeholder}` the action does not offer is named inline
  (`settingsDraft.ts::placeholderError`), before the save. The other refusals
  need a shell lexer and are the PUT's, which names the context it found.

Behind it, `GET /api/config` and `PUT /api/config` (`core::config::settings` /
`save_commands`):

- `GET` returns one row per action —
  `{action, value, default, placeholders}`, where `value` is `null` when the
  action is falling back (already migrated: a stored `{bin}` or `$MESA_NAME`
  reads back as its placeholder). A file that exists
  but can't be parsed is **502 `unavailable`** here exactly as it is on a spawn:
  the page says the config is broken rather than rendering an empty editor a
  save would then write over the wreckage.
- `PUT` takes `{"commands": {<action>: <template>}}` and touches **only** the
  keys present; other keys, and any other top-level section of the file, are
  preserved verbatim (this file is meant to grow sections Naru doesn't know
  about). It echoes the settings re-read from disk. A rejected template is
  **422 `validation`**; an unreadable/unwritable file is **502 `unavailable`**.
  The write is a temp-file rename, since the config is read on every spawn with
  no lock between the two.
- The write is gated by **`require_agent_access`** — the same gate as the read
  beside it (mesa task 1021, the reversal mesa task 1004 already made for the
  library's eleven routes). In **default** mode that is strictly stronger than
  the loopback-only check this route used to carry: loopback peer **plus**
  local Host **plus** local Origin. Under **`--lan`** it *relaxes rather than
  refuses* — a page this server handed a phone may edit Settings, while both
  confused-deputy defenses stay shut (`require_lan_agent_host` for DNS
  rebinding, `require_origin_matches_host` for a cross-site fetch). `--lan` is
  already the opt-in "trust every device on this network" choice that hands
  that network a terminal, a shell and script execution, so refusing it the
  Settings page while granting it the shell was a distinction with no security
  content. As of **mesa task 1022** nothing is loopback-only in both modes any
  more: the scripts' *authoring* routes, the `local_path` write,
  `/api/fs/dirs` and the CC index reset all moved onto this same gate, and
  `require_local_path_write` is gone.

Nothing is cached: a save is live on the next dispatch, with no restart.

## Pricing

A second, independent section prices model families for the CC Dashboard's
estimated cost (`docs/cc-dashboard.md`). It exists so a price change or a whole
new model family is a Settings edit rather than a rebuild — before it, the
table was an `if`-chain in `src/core/cc.rs` and anything unrecognized silently
estimated $0.

```json
{
  "pricing": {
    "claude-opus":        {"input": 5.0, "output": 25.0, "cache_read": 0.5, "cache_write": 6.25, "cache_write_1h": 10.0},
    "claude-opus-5-mini": {"input": 1.0, "output": 5.0,  "cache_read": 0.1, "cache_write": 1.25}
  }
}
```

- Keys are model-family **prefixes**, matched against a transcript's model id
  with `starts_with` — the same rule the hardcoded table used, so a point
  release prices correctly with no edit. Rates are USD per **1M tokens**:
  `input`, `output`, `cache_read` and `cache_write` (a 5-minute-TTL cache
  write) are required; `cache_write_1h` (a 1-hour-TTL write, naru task 2603)
  is optional and reads as `cache_write` when absent, so a four-field row
  prices exactly as before. Naru never derives a cache rate from the input
  rate. The Settings editor shows and saves all five.
- A row may add optional **context-size tiers**, `tiers` — a list of
  `{"above_tokens", "input", "output", "cache_read", "cache_write"}`, plus the
  same optional `cache_write_1h` (naru
  task 1713). A request's prompt is its input + cache read + cache creation
  tokens; the tier with the **largest** `above_tokens` strictly below the
  prompt prices the whole request — all four token kinds, output included —
  and a prompt at or under every threshold pays the row's base rates.
  Thresholds are whole numbers ≥ 1 and must be unique (a duplicate is a 422
  naming it); rates are numbers ≥ 0. Tiers may arrive in any order and are
  stored ascending. With no tiers the key is omitted and the row is flat, so
  existing files and four-field PUT bodies are unchanged. The Settings editor
  lists a row's tiers, adds and removes them, and a row saved without
  touching its tiers keeps them. Example: `claude-haiku-5-5` ships base
  0.10 / 0.50 / 0.01 / 0.125 / 0.20 with one tier above 100000 tokens of
  0.50 / 2.50 / 0.05 / 0.625 / 1.00.
- Naru ships one row **per model** (`config::default_prices`): the official
  API rates for Fable/Mythos 5.1 and 5, Opus 5.5, 5, 4.8–4.5, 4.1 and 4,
  Sonnet 5.5, 5, 4.6, 4.5 and 4, Haiku 5.5 and 4.5, plus the last published
  rates of the retired Claude 3.x models so old transcripts still price
  (naru task 2603). Opus 4 and Sonnet 4 are keyed by their dated id
  (`claude-opus-4-2025…`) and `-0` alias, so no bare `claude-opus-4` row
  catches a future 4.x. An **absent key uses the built-in**; the config only
  ever overlays. An override replaces the whole entry, so overriding a tiered
  built-in without `tiers` makes it flat.
- **A configured prefix beats every built-in one**, then the **longest
  matching prefix wins** within each, so a variant can be priced beside its
  family and a family override (`claude-opus`) still covers every Opus model
  despite the longer built-in rows. A model no prefix matches estimates
  **$0** — no cost rather than a wrong one — and the CC Dashboard names it
  (`overview.unpriced_models`).
- Upgrade note (naru task 2603): a family override written against the old
  family-level built-ins (`claude-opus`, `claude-sonnet`, …) now prices
  *every* model of that family, newer ones included, ahead of the per-model
  built-ins — exactly what it did before. Remove it to get the per-model
  rates.
- Fast mode (Opus 5.5 at 8 / 40, Opus 5 and 4.8 at 10 / 50) is **not**
  expressed: the table has no speed dimension, so a fast-mode message is
  estimated at the standard rate.
- A prefix Naru has never heard of is allowed. That is the point.
- Removing a key (`PUT` value `null`) restores the built-in for a shipped
  family and deletes a user-added prefix outright.
- A malformed config is `unavailable`, never a silent fall back to the
  built-ins — the same rule the spawn path follows.

Validation happens in `core::config` before anything is written, and is
all-or-nothing: a prefix must be non-empty after trimming, whitespace-free and
≤ 64 characters, and every rate must be finite and ≥ 0. A rejected save leaves
the file byte-identical.

`pricing` is a sibling of `commands` (and, below, `watchers`) over one
document: saving one preserves the others (and any section Naru doesn't
know). Nothing is
cached — the table is loaded **once per dashboard request** and a save applies
to the next read, past sessions included, with no restart. Cost is derived on
every read, so there is no stored figure to migrate.

In the Settings editor a row's five boxes show the built-in rate as their
**placeholder**, so a box left blank on a part-filled row means "keep that
rate": Naru fills the untouched boxes from the default before the PUT, which
sends all five numbers (mesa task 1020). A blank box is
only an error on a prefix the user added, which has no default to fall back on;
a row whose boxes are *all* blank is still the reset, not five copies of the
built-in.

The Settings page renders the pricing rows in a **Model pricing** section, and
that section also carries the one non-config control on the page: **Reset CC
index** (`POST /api/cc/reset`, mesa task 698) — a confirmed operator action
that purges the stored `cc_*` telemetry and re-ingests the transcripts on disk,
which is what corrects costs recorded before the usage-dedupe fix. It lives
here because it is the other half of "what the dashboard's cost says", not in
the title row, where Restart is deliberately the one always-reachable control.
See `docs/cc-dashboard.md` for the permanent-loss property.

### Routes

- `GET /api/config/pricing` → `ConfigPrice[]`: the built-in families in
  declaration order, then any user-added prefix, sorted. Each row carries
  `value` (the override, `null` when unset) and `default` (the built-in,
  `null` for a user-added prefix). Gated like `GET /api/config`
  (`require_agent_access`); a malformed config is **502 `unavailable`**.
- `PUT /api/config/pricing`, body `{"pricing": {"<prefix>": {rates} | null}}`
  → echoes the getter. Only the keys present are touched, so two editors can't
  clobber each other. A bad prefix or rate is **422 `validation`**. Gated with
  `require_agent_access` — exactly like `PUT /api/config` (mesa task 1021): it
  is the same file, and which section a write lands in is not the distinction
  that matters.

`/api/config`'s own shape is unchanged — a bare `ConfigCommand[]` and
`{commands: {…}}` — because that is what agents and `config-check.sh` assert.

## Watchers

A third, independent section holds per-watcher tuning knobs — two: the
queue-watcher's per-project concurrency limit (mesa task 777,
`docs/queue-watcher.md`) and the retrospective's cadence (mesa task 1158,
`docs/retro.md`).

```json
{
  "watchers": {
    "queue-concurrency": 3,
    "retro-interval-hours": 72,
    "stall-minutes": 20,
    "model-router": "on"
  }
}
```

- `queue-concurrency` bounds how many `in_progress` **leaf** tasks a single
  project may hold at once. **Absent or `null` ⇒ the built-in default, 1** —
  today's one-agent-per-project behavior, unchanged for anyone who never
  touches this key. The editor (`PUT`) requires an integer in `1..=20`; zero,
  negative, non-integer or over 20 is `422 validation`, writing nothing. The
  upper bound is a sanity cap against a typo, not a policy — there is no
  larger "unlimited" escape hatch. A hand-edited value outside that range
  (found in the file, not written through `PUT`) is **clamped** into it on
  read rather than failing the tick — a stray `0` obviously means "one at a
  time", and refusing to dispatch at all over a typo would be the worse
  answer. Only the write path is strict.
- **Read at the top of every tick, not cached** — the same rule `commands`
  and `pricing` follow: edit the file and the very next tick uses it, no
  restart. A malformed file is `unavailable` here exactly as it is on the
  other two routes — never a silent fall back to the default.
- Lowering the limit never touches work already dispatched: an
  already-`in_progress` leaf stays `in_progress` regardless of what the limit
  now says. It only narrows what the *next* tick is willing to start.
- `retro-interval-hours` is how many hours `serve --watch-retro` waits
  between two retrospectives, and what `mesa retro run` judges its `conflict`
  against. **Absent or `null` ⇒ the built-in default, 72** (three days). The
  editor requires an integer in `1..=8760` — a year, a sanity cap like the
  one above — and is `422 validation` otherwise, writing nothing; a
  hand-edited out-of-range value is clamped on read, exactly as
  `queue-concurrency` is. Read on every tick and on every `retro run`/`status`,
  so an edit lands on the next tick with no restart.
- `stale-claim-minutes` (naru task 2033, hand-edited only, default 30, clamped 1..=1440) is how long a claimed `in_progress` task may sit with no live agent before the reaper puts it back to `todo` (`docs/queue-watcher.md`).
- `stall-minutes` (naru task 1953) is how many minutes an agent session that
  owns a still-`in_progress` task (dispatched or not) may sit silent before
  the stall sentinel acts (`docs/queue-watcher.md`). **Absent or `null` ⇒ 20.** Integer in
  `1..=1440`, else `422 validation` writing nothing; a hand-edited
  out-of-range value is clamped on read; read every reaper pass. Body key
  `stall_minutes`, `ts(skip)`ped (no Settings UI). `MESA_WATCH_TODO_STALL_MS`
  overrides it for gate scripts.
- `model-router` (naru task 2683) switches the queue-watcher's model router
  (`docs/model-router.md`): `"on"` (the default when absent) or `"off"`. Off
  means every task session runs `{model}` = `opus` with no Haiku call. `PUT`
  body key `model_router`, `"on"`/`"off"`/`null` (anything else is `422
  validation`), `ts(skip)`ped (no Settings UI). Read on every dispatch; an
  unreadable file makes the router fall back to `opus`.
- `model-router-explore` (naru task 2688, hand-edited only, no route) is the
  share of routed task sessions sent one model level below the rubric's pick
  as an experiment (`docs/model-router.md`, controlled exploration). **Absent
  or `null` ⇒ 0.1.** A number is clamped into `0.0..=1.0`; `0`, or any
  non-number, disables it. Read on every dispatch.

### Routes

- `GET /api/config/watchers` → `ConfigWatchers`:
  `{queue_concurrency, queue_concurrency_default, retro_interval_hours,
  retro_interval_hours_default}`, where each `*` is the override (`null` when
  unset) and each `*_default` is the built-in (1 and 72). The two retro keys
  are `ts(skip)`ped off the generated TypeScript type — the retrospective has
  no page, so the Settings editor neither shows nor writes them. Gated like
  `GET /api/config`/`GET /api/config/pricing` (`require_agent_access`); a
  malformed config is **502 `unavailable`**.
- `PUT /api/config/watchers`, body `{"queue_concurrency": <1..=20> | null,
  "retro_interval_hours": <1..=8760> | null}` (either key may be absent,
  which leaves it alone) → echoes the getter. `null` removes the key,
  restoring the default. An out-of-range or non-integer value is **422
  `validation`**, writing nothing.
  Gated with `require_agent_access` — the same posture as the other two config
  writes (mesa task 1021): it is the same file, and which section a write lands
  in is not the distinction that matters.

The sections are siblings over one document: saving `watchers` preserves
`commands`, `pricing`, `speech`, `guard`, `keymap` and any section Naru doesn't
know about, and vice versa.

## Serve (mesa task 1621)

Every `naru serve` startup flag is also a key of the `serve` section, so a bare
`naru serve` can run as a service. **A flag given on the command line wins**;
otherwise the key; otherwise the default. Keys are kebab-case:

| Key | Type | Default | Read |
| --- | --- | --- | --- |
| `port` | integer 1..=65535 | 7770 | once, at start |
| `lan` | bool | false | once, at start |
| `allow-host` | list of bare hostnames (trimmed, lowercased; no spaces, `/` or `:`) | `[]` | once, at start |
| `watch-queue`, `watch-inbox`, `watch-cost`, `watch-retro` | bool | false | **every tick** |
| `watch-workflows` | bool | **true** (mesa task 1630) | **every tick** |

Absent or `null` is the default. A bad value on `PUT` is 422 writing nothing; a
hand-edited bad value is ignored for that key alone. On the command line a
bool is `--watch-queue` (true) or `--watch-queue=false` / `--lan=false`, which
turns a config `true` off for that run; `--allow-host`, when given at all,
replaces the config list.

The five watcher loops always run; each tick first asks whether its watcher is
enabled (the flag, else the config read fresh), so toggling one in Settings
takes effect on that watcher's next tick (a minute; the retrospective's is an
hour) with no restart. If the config can't be read a watcher keeps its last
good state, with one stderr line. The todo reaper runs on every tick whatever
the switches say, so a session dispatched before a watcher was turned off is
still stopped. A `--allow-host` that is not a bare hostname is a startup error.
The port, LAN switch and hosts need a restart.
**Restart Server** relaunches with only the flags that were given, so the
config is re-read rather than frozen into argv.

### Routes

- `GET /api/config/serve` → `ConfigServe`: per key `{value, default,
  effective, flag}` (`value` the config's, `null` when unset; `effective` what
  this run uses; `flag` what the command line pinned, `null` if nothing — a
  pinned key's config value is ignored this run), plus `restart_required`:
  the port, LAN switch or hosts the config would now give differ from what
  this process runs with.
- `PUT /api/config/serve`, body keys `port`, `lan`, `allow_host`,
  `watch_queue`, `watch_inbox`, `watch_cost`, `watch_retro`, `watch_workflows`;
  absent leaves the key, `null` removes it. Both verbs carry
  `require_agent_access`, like `watchers`. The Settings page edits all of it
  in a **Server** section on the System tab.

## Speech

A fourth, independent section picks the **voice** the Inbox's play button
reads an item in (mesa task 822, `docs/inbox.md`).

```json
{
  "speech": {
    "voice": "bm_george",
    "model": "kokoro-v1.0"
  }
}
```

`model` (mesa task 1425) is the **text-to-speech model** naru-audio speaks
in, and is modelled exactly on `voice` below; see "The model" after the list.

- **Absent or blank ⇒ no voice is sent.** Naru names no default voice of its
  own: with nothing configured the daemon's own default applies. That is why
  `ConfigSpeech` has no `voice_default` twin to `queue_concurrency_default` —
  there is no Naru-side default to report.
- **The list of voices comes from the daemon**, not from Naru:
  `GET {audio.url}/v1/audio/voices`, the default speech model's voice ids,
  filtered to bounded identifiers and cached with a TTL
  (`core::speech::voices`, mesa task 1388: 10 s for a list, 2 s for an empty
  answer). An **empty list means Naru could not ask** — the daemon is down, or
  answered with something that wasn't a list of names — never "there are no
  voices", so the editor falls back to a plain text box and the save-time
  membership check is skipped. Naru never ships a voice list a model update
  could silently make wrong. A refused name reads "unknown voice …;
  naru-audio offers …".
- **A voice is a bounded identifier** (`core::speech::is_voice_name`: up to 64
  ASCII letters/digits/`_`/`-`, starting with a letter or digit), so a value
  can never be read as an option or reach a shell. The save path refuses
  anything else (`422`), and the *read* path drops it: a hand-edited
  `"--output /tmp/x"` speaks in the default voice rather than reaching the
  daemon. A config file that cannot be *read* is not a
  fallback at all — the speak route answers **503 `unavailable`**, the same
  answer the editor gets, rather than guessing at a setting it couldn't read.
  The Settings page still shows the raw stored value, the same split the
  watcher clamp draws — the editor must be able to see and fix what the file
  says.
- **Read on every press**, like `commands` on every spawn: change the voice
  and the next play uses it, no restart. A malformed config file is
  `unavailable` on the speak route too (503) rather than a guessed default.

### The model (mesa task 1425)

- **Absent or blank ⇒ no model is named**: the request carries naru-audio's
  own `"model": "default"`, the daemon's `NARU_AUDIO_TTS_MODEL` — exactly
  what every speak request sent before this key existed.
- **Only naru-audio sends it.** Every speak path — the inbox play button,
  a live turn, the Settings preview — passes it as the `model` field of
  `POST {audio.url}/v1/audio/speech`.
- **The list of models comes from the daemon**: `GET {audio.url}/v1/models`,
  the entries with `x_kind == "tts"` (pulled or not, like the listen
  section's speech-to-text list), filtered to model names and cached with the
  same TTL (`core::speech::models`). `[]` means Naru could not ask — the
  membership check is then skipped, exactly as for a voice.
- **The voices follow the model.** On naru-audio the voice list is
  `GET {audio.url}/v1/audio/voices?model=<model>` — the configured model's,
  or the daemon default's when none is — so a voice saved alongside a model
  is checked against *that* model's voices (the model in the same save, else
  the stored one).
- **A model is a model name** (`core::listen::is_model_name`: up to 64 ASCII
  letters/digits/`_`/`-`/`.`, starting with a letter or digit), refused
  otherwise at save time (`422`) and dropped on the read path, the voice's
  split exactly: the editor sees the raw stored value, the daemon never does.

### The speed (mesa task 1560)

`speed` is a **JSON number**, 0.75..=1.5 (step 0.05 in the editor), how fast
everything Naru speaks plays — live turns, inbox items, the Settings sample
and the voice-design takes — **without changing the pitch**.

- **Absent or `null` ⇒ 1.** `PUT {"speed": null}` removes the key; a value
  outside the range, a non-finite one or a non-number (`"fast"`, `true`) is
  **422 `validation`**, writing nothing. `GET` always reports a number
  (`ConfigSpeech.speed`): a hand-edited out-of-range or non-numeric value
  reads as 1 (playback never fails on it), and the other speech keys are
  unaffected by it. Saving the voice or model preserves the speed.
- **It is applied by the page, never the engine.** The engine-side `speed`
  request field is honoured only by kokoro: qwen3-tts ignores it and some
  daemon models reject it, so relying on it would make the setting depend on
  the model. The server therefore only stores it and **every engine request
  is byte-identical** with or without it. The page reads it once
  (`speechSpeedStore.ts`, one `GET` per page, 1 until it answers, updated in
  place when Settings saves) and each player scales its own audio: an
  `<audio>` element through `playbackRate` (+ `defaultPlaybackRate`, which a
  new `src` resets to) with `preservesPitch` set, and the decoded Web Audio
  fallback (`speechStream.ts`) through a pitch-preserving WSOLA time-stretch
  of the decoded samples (`timeStretch.ts`, stateful across chunks; at 1 an
  exact passthrough). A speed saved mid-turn applies from the next item.
- The Settings **Speed** slider moves the sample preview and the design takes
  at the drafted value at once; **save** persists it with the rest.

### Per-model capabilities (mesa task 1455)

Different text-to-speech models on naru-audio clone differently — some need
no reference transcript, some can't clone at all, and only some can design a
voice from a description — so the voice dropdown, the clone form, the design
panel and export/import must each follow whichever model is drafted rather
than assume every model behaves like the one Naru happened to default to.
Before this, no layer sent a `model` on add-voice at all, so cloning while
Breeze was drafted silently added the voice to naru-audio's own default
(`qwen3-tts-0.6b-base-mlx`) instead — the voice showed up in the wrong
model's list, or in none the person expected.

- **`GET /api/config/speech` carries a `capabilities` array** alongside
  `models` — one entry per model, `{model, default, clone,
  clone_requires_transcript, design}` (`SpeechModelCaps`), read from the
  same `GET {audio.url}/v1/models` call as `models`: `default` is the
  daemon's own `x_default` (which model a blank `model` setting actually
  speaks in), `clone` and `clone_requires_transcript` are its `x_clone`/
  `x_clone_requires_transcript`, and `design` is its `x_instruct` — whether
  it can make up a voice from a description (mesa task 1426, below). Always
  `[]` wherever `models` is (an older daemon absent
  a flag reads it as `false`, `x_default`'s absence included).
- **The current model is resolved the same way everywhere**
  (`frontend/src/speechDraft.ts::effectiveModel`): the drafted `model` box,
  trimmed, when it names one; otherwise whichever of `capabilities` is
  `default`. This is the same model a blank draft's voice list already
  follows (`?model=` blank asks the daemon's default) — the editor now asks
  the same question, "which model is this really", of the clone form, the
  design panel and export/import too, instead of leaving them to the
  daemon's own fallback.
- **The voice dropdown follows the current model, silently.**
  `speechDraft.ts::options()` no longer appends a drafted voice a
  *non-empty* voice list doesn't have — the Breeze-shows-Qwen-voices half of
  the bug, where a voice left over from the previous model's list rendered
  as if it were an option on this one. An *empty* list ("Naru could not
  ask") still keeps the drafted value, since nothing has proven it wrong.
  `voiceForModel` mirrors this on a model switch: the drafted voice is kept
  only when the new model's list actually contains it, **including** when
  that list is empty — a model switch is a genuinely different voice set,
  so nothing carries over on the strength of "the list happened to be
  empty" alone.
- **The clone form is offered only when the current model's `clone` is
  true**, and its transcript box is shown and required only when
  `clone_requires_transcript` is — otherwise the form is clip-and-name only
  (`frontend/src/voiceClone.ts::cloneReady` takes the flag as a parameter).
  Every add-voice call — the clone form, import and the design panel's save
  — now sends the resolved current model explicitly as `model` in the
  route body, through every layer (`AddVoiceBody.model` in `src/api.rs` →
  `speech::add_voice`'s `model: Option<&str>` → `audio::add_voice`'s
  multipart `model` part); a caller that names none lets naru-audio fall
  back to its own default, unchanged from before this existed.
  `speech::add_voice`'s blank-transcript refusal is conditioned on that
  same model's `clone_requires_transcript` (resolved through
  `core::speech::model_caps`, falling to naru-audio's own `default` model
  when no `model` is named) — a model with no use for a transcript can be
  cloned from the clip alone. The daemon's own `POST /v1/audio/voices` was
  changed to match (`naru-audio` repo, `src/server/speech.rs`): the `text`
  multipart field is required only when the named model's manifest actually
  needs one, checked against the manifest **before** the field-presence
  check fires, so a present-but-blank transcript on a model that does need
  one still gets the daemon's own "the transcript is empty" refusal rather
  than a generic "field is required".
- **The design panel is offered only when the current model has both
  `design` and `clone`** (`frontend/src/voiceDesign.ts::canDesignVoice`) —
  the kept take is saved by cloning it onto that same model, so a model
  that can't clone has nowhere to save one even if it can design. See
  "Designing a voice" below for what changed there.
- **Export lists only the current model's clones** — unchanged, since
  `cloned` in `GET /api/config/speech` was already the listed model's
  voices filtered to `cloned: true`; naming the current model consistently
  everywhere else is what makes that already-correct behavior line up with
  the rest of the tab. **Import** is refused when the file names a
  *different* model than the current one, and a file with no recorded model
  (an export from before mesa task 1455) is always importable, landing on
  the current model — see "Exporting and importing a cloned voice" below.

### Designing a voice (mesa task 1426)

On naru-audio a voice can also be **made up from a description** rather than
cloned from a recording, with a voice-design model — one whose `design`
capability is set (mesa task 1455; the hard-coded
`qwen3-tts-1.7b-voicedesign-mlx` constant this used to always run on is
gone, and design runs on the current model per "Per-model capabilities"
above) — which has no
voices of its own and speaks in whatever voice its `instructions` describe.
Designing is only ever a way to **produce a clone's reference clip**: the
result is saved through the add-voice route below and is from then on an
ordinary cloned voice, spoken by a cloning (Base) model.

- **Three steps, two texts.** An **audition** reads a short Naru line
  (`core::speech::DESIGN_SAMPLE`) in the described voice — as many takes as
  wanted, the description edited between them. **Keep** reads the longer
  reference script (`core::speech::DESIGN_REFERENCE`) in the description the
  last audition used, and can be re-rolled. **Save** posts that clip with the
  reference script, verbatim, as its transcript to
  `POST /api/config/speech/voices`.
- **The text is never the caller's** — the preview route's posture: the
  request names `"sample"` or `"reference"` and the server picks the
  constant, so the description is the only caller-supplied value, and it
  reaches the daemon as one JSON string (`instructions`). It must be
  non-blank and at most 500 characters (`DESIGN_INSTRUCTIONS_MAX`).
- **One whole WAV per take.** The daemon is asked with `"stream": false`, so
  it buffers the render and answers exact sizes; the page plays it from a
  blob URL and keeps the reference take's bytes for the save.
  `audio::speak` — every other speak path — never sends `instructions`, and
  its request is byte-identical to before.
- **Available only when pulled**: `GET /api/config/speech/design?model=<name>`
  (mesa task 1455 — `model` names the current model, no longer always the
  same hard-coded one) checks `GET {audio.url}/v1/models?pulled=true` for it
  and, when it is missing (or the daemon cannot be asked, or no `model` was
  named), says to run `naru-audio pull <name>`.

**Why this reference script.** `DESIGN_REFERENCE` reads: "Good morning! I
checked the schedule, and your first meeting starts at nine, right after
coffee. Would you like me to move the budget review to Thursday instead?" It
began (mesa task 1426) as a four-sentence script, those two sentences
followed by "Honestly, that sounds much better to me. Just let me know, and I
will sort out the details quickly.", which was picked from three candidates.
Each was read by the design model in two voices (a warm low male and a bright
young female), two takes each, and every take was cloned onto
`qwen3-tts-1.7b-base-mlx`. All 12 clones scored 0 WER on two test sentences,
and speaker similarity (the Base model's own encoder, 0.982–0.993) did not
separate the candidates, so the choice rested on the rest:

- **Length.** The four-sentence reads ran 13.8–15.3 s, inside naru-audio's
  5–15 s sweet spot (the daemon accepts 3–30 s); the two pangram-style
  candidates ran 15.6–17.5 s. The current two-sentence script reads in about
  9–11 s (see below).
- **Fewest slips.** The design model departed from its transcript least on
  this script, which matters because cloning aligns the clip to the exact
  text.
- **Register.** It is written in the conversational, assistant register Naru
  speaks in (a greeting, a statement, a question, an exclamation), and a clone
  inherits its reference's style.
- **Coverage bought nothing.** The pangram candidates' extra phonetic coverage
  made no measurable difference.

**Shortened in mesa task 1429.** Kept reference takes drifted in pitch over
the read, so the script was cut to its first two sentences. The measurements
behind that:

- **Pitch tracking.** librosa pyin on the MLX venv, fmin 60 Hz, fmax 700 Hz.
  The metric, "win3", is the semitone span of median F0 over 3 s windows
  stepped every 0.5 s. Per-second max:min was rejected as the metric: it is
  dominated by ordinary intonation and single stray seconds, and kokoro,
  which does not drift, scores 6–7.5 st on it for the long script. The
  tracker reproduces the reported drift on the saved "Airhead" take:
  239–411 Hz per second.
- **Scripts compared.** 3 descriptions × 3 takes each (bubbly young woman,
  deep calm man, neutral woman), measured with naru-audio's decoder-priming
  fix (task 1428) in place:

  | script | take length | win3 mean (range) | takes ≤ 4.0 st |
  |---|---|---|---|
  | the old 4-sentence script | 13.8–20.2 s | 5.6 st (4.0–7.9) | 0/9 |
  | the new 2-sentence script | 8.8–11.1 s | 3.95 st (2.4–8.25) | 6/9 |
  | a 1-sentence ~5 s script | 3.9–6.6 s | 1.75 st | 9/9 (rejected: at or under the bottom of naru-audio's 5–15 s sweet spot, near the daemon's 3 s floor) |

  Kokoro reading the old script scores 2.2 st, as a floor. The drift builds
  over the read: the first 5 s of the old takes scored a mean of 2.0 st.
- **Clones.** One take per script and voice, each speaking 6 lines on
  `qwen3-tts-1.7b-base-mlx`. WER was 0–1/65 words for every script, so a
  shorter reference costs no intelligibility. The spread in pitch between
  lines is 2.4–7 st whatever the reference, against 1.3–1.7 st for kokoro, so
  the line-to-line pitch variation a listener hears comes from the Base
  model's cloning, not the reference take. The shorter script fixes the take,
  not that.
- **No drift check.** No drift check or re-roll prompt was added. A third of
  the new script's takes still exceed 4.0 st, but on this data that did not
  change what the clone sounds like. The user can still re-roll the reference
  take by ear, as before.

"nine" is spelled out and the script has no digits or bracket tags, so the
saved transcript matches what is spoken.

### Exporting and importing a cloned voice (mesa task 1430)

A cloned voice lives in the naru-audio daemon on one machine. To move it —
or keep a copy — Settings exports it as **one file** and imports that file
again, here or on another machine. Machines may run different Naru versions,
so the format is small, versioned and fixed:

```json
{
  "format": "naru-voice",
  "version": 1,
  "name": "amy",
  "text": "Exactly what the clip says.",
  "model": "qwen3-tts-0.6b-base-mlx",
  "wav_base64": "UklGR…"
}
```

- `format` — always the string `"naru-voice"`.
- `version` — the integer `1`. A reader refuses any other version (a newer
  one is named as coming from a newer Naru) rather than guess at it; a change
  that an older reader would misread must bump it.
- `name` — the voice's name where it was exported; import offers it as the
  default name and lets the person change it, so a voice can come back under
  a new name beside the original.
- `text` — the voice's transcript (naru-audio's `ref.txt`). May be empty for
  a voice cloned onto a model that never needed one (mesa task 1455).
- `model` — the text-to-speech model the voice was cloned for (mesa task
  1455), `null`/absent for a file exported before this key existed. A
  version-1-**compatible** addition, not a version bump — the rule right
  above is what lets a version-1 writer add a key like this one.
- `wav_base64` — the clip (naru-audio's `ref.wav`, 24 kHz mono) byte for byte,
  standard padded base64.

Keys a reader does not know are ignored, so a version-1 writer may add one.
The suggested filename is `<name>.naru-voice.json`. Import sends `text`,
`wav_base64` and the **current** model (`frontend/src/speechDraft.ts::
effectiveModel`, "Per-model capabilities" above) through the ordinary
add-voice route (`POST /api/config/speech/voices`, `clip_base64` =
`wav_base64`), so a taken name is that route's **409 `conflict`**, shown as
an error — an existing voice is never overwritten. A file whose `model`
names a *different* model than the current one is refused client-side
before the request is sent, naming both (`voiceExport.ts::
importModelError`) — the whole point of a per-model export is that a clip
recorded for one model is not simply usable by another, so silently
recloning it onto whatever happens to be drafted would be the same
"wrong model" bug this feature exists to prevent; a file with **no**
recorded `model` (an export from before mesa task 1455) has nothing to
conflict with and always imports, landing on the current model. The parse
and check rules live in `frontend/src/voiceExport.ts`.

### Routes

- `GET /api/config/speech[?model=<name>]` → `ConfigSpeech`:
  `{voice, voices, cloned, model, models, capabilities}`, `voice`/`model`
  being the overrides (`null` when unset), `voices` what the daemon offers
  (`[]` when Naru couldn't ask — **not** an error, since the setting must
  stay visible on a machine where the daemon isn't running) and `models`
  naru-audio's text-to-speech models. `cloned` is the subset of `voices` the
  daemon marks `"cloned": true` — the ones it can export (mesa task 1430);
  `[]` on a daemon too old to send the flag, which reads as not cloned
  rather than failing the list. `capabilities` is each of `models`' `{model,
  default, clone, clone_requires_transcript, design}` (mesa task 1455, "Per-
  model capabilities" above), `[]` wherever `models` is. `?model=` picks
  whose voices `voices` lists — absent is the configured model's, blank the
  daemon default's, a name that model's (a non-name is **422 `validation`**)
  — which is how the editor shows a drafted model's voices before saving
  it; `capabilities` is unaffected by `?model=`, always every model's.
  Gated like the other config getters (`require_agent_access`); a malformed
  config is **502 `unavailable`**.
- `PUT /api/config/speech`, body `{"voice": "<name>" | null, "model":
  "<name>" | null}` (each optional; an absent key is left alone) → echoes the
  getter. `null` **and** blank both remove a key, restoring the default. A
  name that isn't a voice (or model) — or, when Naru has a list, isn't on it —
  is **422 `validation`**, writing nothing. Gated with
  `require_agent_access`, the same posture as every other config write (mesa
  task 1021).
- `GET /api/config/speech/preview?voice=<name>&model=<name>` → `audio/wav`, streamed, no
  `Content-Length`: the **test** button beside the picker (mesa task 824),
  which is how a voice is heard *before* it is saved. Two things make it a
  preview rather than a second way to play the stored setting: the voice comes
  off the **query string**, and the config file is neither read nor written.
  The spoken text is a Naru constant (`core::speech::SAMPLE`), so the voice is
  the only caller-supplied value on the path — and it must pass the same shape
  rule (`422 validation` otherwise, before the daemon is contacted). A blank or
  absent voice sends none, so the dropdown's *default* entry is auditionable
  too. Unlike a save, membership in the offered list is **not** required: a
  voice the daemon rejects is its answer to give, and hearing
  that failure (**503 `unavailable`**) is a legitimate result of pressing test.
  Gated exactly like `/api/inbox/{id}/speak` — `require_agent_access` plus the
  `Origin`-independent half a no-cors `<audio src>` needs — since it is the
  same synthesis. `model` is the drafted text-to-speech model under the same
  rules (shape-checked, blank/absent = naru-audio's default).
- `POST /api/config/speech/voices`, body `{"name", "text", "clip_base64",
  "model"}` (mesa task 1455 adds `model`, optional) →
  **201** `AddedVoice` `{voice, duration, models}` (mesa task 1418): adds a
  cloned voice to naru-audio by forwarding the clip (WAV or MP3 — anything the
  daemon's `afconvert` reads, 3–30 s, 5–15 s best), its transcript and `model`
  — the text-to-speech model it is cloned for, resolved client-side to the
  current one ("Per-model capabilities" above); an absent `model` lets the
  daemon fall back to its own default, `CLONE_MODEL` — to the
  daemon's multipart `POST /v1/audio/voices`. Base64 in JSON rather than
  multipart so the route stays inside the Content-Type gate; gated and
  body-limited exactly like `POST /api/live/transcribe` (`require_agent_access`
  + `require_same_site_fetch`, invalid/empty base64 **422**, a clip over
  `LIVE_AUDIO_MAX` **413**). `name` must pass the voice shape rule (**422**
  otherwise — the daemon takes looser names, but the voice list filters on
  this rule, so such a voice could never be picked) and `model`, when given,
  must pass the model-name shape rule. `text` must be non-blank **only when**
  the named model (or, absent one, naru-audio's own default) actually needs a
  transcript — `clone_requires_transcript` in that model's capabilities (mesa
  task 1455): a model with no use for one can be cloned from the clip alone,
  which the daemon's own multipart route now honors too (`naru-audio` repo:
  the `text` field is required only when the model's manifest needs a
  transcript, checked once the model — from the field or `CLONE_MODEL` — is
  in hand). The daemon's answers keep its own `error.message`: a taken name
  is **409 `conflict`** (an existing voice is never replaced), a bad name,
  model, clip or transcript (400/413/415) **422 `validation`**, and no
  answer, a timeout (60 s) or a 5xx **502 `unavailable`**. On success the
  cached voice list is dropped, and `models` names the text-to-speech models
  whose voice list now has the voice — only a **cloning** model lists cloned
  voices (e.g. `qwen3-tts-0.6b-base-mlx`), so a non-cloning model never
  offers it. Nothing else is written: the default engine, voice and model
  are untouched.
- `GET /api/config/speech/voices/{name}` → **200** `VoiceExport`, the
  `naru-voice` version-1 file above (mesa task 1430; `model` mesa task 1455):
  the daemon's `GET /v1/audio/voices/{name}` export (`{name, text, model,
  wav_base64}`, `ref.wav` byte for byte, `model` empty-string on a daemon too
  old to send it, read back as `null`) wrapped with `format` and `version`.
  Gated like the add-voice route (`require_agent_access` +
  `require_same_site_fetch`) — the clip is a recording of someone's voice. On
  a `name` that fails the voice shape rule **422 `validation`**, also before the
  daemon is asked (the rule is also what keeps it one path segment); no
  cloned voice of that name — a built-in voice is not one — **404
  `not_found`** with the daemon's message; a daemon 400 **422 `validation`**;
  no answer, a timeout (2 s) or a 5xx **502 `unavailable`**. Nothing is
  written.
- `GET /api/config/speech/design[?model=<name>]` → `VoiceDesign` `{available,
  model, sample, reference}` (mesa task 1426; `model` mesa task 1455,
  replacing the always-the-same hard-coded design model — the editor names
  the current one, offered only when its capabilities show both `design` and
  `clone`): whether naru-audio has the named model **pulled** (always
  `false` when `model` is absent/blank, or when the
  daemon cannot be asked — never an error), `model` echoed back, and the two
  texts the POST reads. A `model` that fails the shape rule is **422
  `validation`**.
- `POST /api/config/speech/design`, body `{"instructions", "script":
  "sample" | "reference", "model"}` (mesa task 1455 adds `model`, required) →
  **200** `audio/wav`, one exact-size body with a
  `Content-Length`: the chosen Naru text read by `model`'s voice-design model
  makes up in the voice `instructions` describes. A blank or over-long
  description, any other `script`, or a `model` that fails the shape rule is
  **422 `validation`**, also before the daemon is asked; a refusal or no
  answer from the daemon **502 `unavailable`** with the "Naru's voice isn't
  available" sentence (a model that is not pulled names the `naru-audio
  pull` command). Nothing is written.
  Both verbs are gated like the add-voice route (`require_agent_access` +
  `require_same_site_fetch`).

The Settings page's **Voice** tab shows a **Model** picker above the voice
only when `models` is non-empty — and hides it when the daemon cannot be
asked. Changing the model refetches `GET /api/config/speech?model=`
for that model's voices and keeps the drafted voice only when the new list
has it — **including** when that list is empty (mesa task 1455: a model
switch is a different voice set, so nothing carries over on an empty list's
strength alone) — else blank, the model's default voice; the pure rules live
in `frontend/src/speechDraft.ts`, whose `effectiveModel`/`capsFor` resolve
which model the rest of the tab is really talking about (drafted, else
naru-audio's own `default`) and look up its capabilities, respectively.
Only when the **current**
model's capabilities say `clone` (mesa task 1455 — the tab used to offer
this on every naru-audio model, which is what let a clone silently land on
the wrong one), the tab also offers **Add a cloned voice** — name, clip, a
transcript box shown and required only when that model's
`clone_requires_transcript` says so, and a note to clone only a voice you
have permission to use. The clip and transcript are sent with the current
model named explicitly, so a clone made while a model is drafted lands on
that model rather than naru-audio's own default. After a success it
refetches the drafted model's voices, leaving the draft and the saved
settings alone, and says either to pick the new voice or which cloning
model to pick first; a failure shows the message verbatim. The rules live
in `frontend/src/voiceClone.ts`.
Below it, **Export or import a cloned voice** (mesa task 1430) offers an
**export** button for each voice in the drafted model's `cloned` list, which
downloads `<name>.naru-voice.json`, and an import control — a file picker and
a name box seeded from the file's `name`. A file recorded for a different
model than the current one is refused with an error naming both (mesa task
1455, `voiceExport.ts::importModelError`); otherwise import adds the voice
through the add-voice route, naming the current model, and then refetches,
with the clone form's success note.
Below it, **Design a voice** (mesa task 1426) is offered only when the
current model's capabilities say **both** `design` and `clone` (mesa task
1455 — the kept take is saved by cloning it onto that same model, replacing
the old always-on-naru-audio, always-the-same-model offer) and walks the
three steps above — describe, audition/regenerate, keep/re-roll, then save
under a name (the clone form's name rule and success note) — running on
that model throughout, with the step rules in `frontend/src/voiceDesign.ts`
(`canDesignVoice` decides whether the panel renders at all).

## Live

A fifth, independent section holds settings for the live conversation
(`docs/live.md`). It used to carry two keys — the **prompt** its agent is
spawned with (mesa task 867) and the **wait** before a settled capture-box
draft is sent (mesa task 886, until mesa task 977 narrowed it to the
microphone's held recording alone — a typed line is now sent by Enter) — but
as of mesa task 919 the prompt moved out to the **library**
(`docs/library.md`): it is now the `naru-live` agent definition (mesa task 1068
made it an agent rather than a prompt), forked like any other library row when
someone edits it, and edited on `#/library` rather than in this file. This section holds the one key that is left.

```json
{
  "live": {
    "auto-send-ms": 2000,
    "handoff-tokens": 150000,
    "fragment-grace-ms": 2500,
    "voice-guard": false
  }
}
```

**A `live.prompt` key left behind by an older Naru, or hand-edited into the
file, is silently ignored** — never an error, and never read from — since
`LiveSection` simply has no field for it any more. Everything the prompt used
to be is unchanged in spirit, it has just moved: a configured prompt still
**replaces** the built-in rather than extending it (forking a built-in starts
from its text, the same "start from the built-in" idea the old editor offered
as a button), Naru still appends only the session line —
`You are driving mesa live session <id>.` — and the text is still never
parsed by a shell, handed to the `live-agent` run as its first message
([Placeholders](#placeholders)). Rewriting it is how a live
conversation changes character, but the loop it describes is what makes the
feature work at all — a prompt that never mentions `mesa live listen` produces
an agent that hears nothing. `docs/live.md` is the contract the text has to
keep; `docs/library.md` covers the fork/restore mechanics and
`core::live::agent_prompt`'s resolution (fork, else the built-in, falling back
to the built-in on any store error so a database hiccup never stops a
conversation starting).

`fragment-grace-ms` (naru task 2648) is how much **longer** than
`auto-send-ms` the page holds a recording that ends mid-sentence — a trailing
comma or dash, or an unpunctuated last word that rarely ends a sentence ("a",
"the", "and", "how can", "uh"; `liveCapture.ts::endsMidSentence`) — so a
thinking pause does not send half a question. A reply of three words or
fewer holds only on an unambiguous fragment word ("the", "and", "um"), so a
complete reply ("yes", "2", "yes I will", "A") is never held. A `.` or `?`
after an article, conjunction or modal still holds, since naru-audio
punctuates a cut-off fragment as if finished ("Alright, so how can?"). Absent or `null` ⇒ `DEFAULT_LIVE_FRAGMENT_GRACE_MS` (2500); a
whole number of milliseconds, 0..=30000, `0` turning the hold off; outside
that is **422 `validation`**. It has no Settings editor yet — set it in the
file or through `PUT /api/config/live`.

`voice-guard` (naru task 2666) is this Naru instance's **live voice guard**
switch, a bool, absent ⇒ off; anything else is **422 `validation`**. Settings
> Voice writes it through `PUT /api/voice/guard` (`docs/voice-enrollment.md`).
Beside this file Naru keeps `instance-id`, the instance's id, made once.

`auto-send-ms` is this section's key:

- **How long the person may fall silent before the page sends the microphone's
  held recording as a `user` turn** (mesa task 977 narrowed this key to the
  recording alone — a typed line is sent by Enter, since the capture box is a
  deliberate keystroke away). Dictation never presses Enter, so that pause is
  what ends a spoken sentence; how long a pause means "finished" is the
  person's own cadence, which is why it is a setting rather than a constant.
- **Absent or `null` ⇒ `core::config::DEFAULT_LIVE_AUTO_SEND_MS` (2000)**, the
  value hardcoded in `liveCapture.ts` before the key existed, so an
  unconfigured install waits exactly as long as it always did.
- **A whole number of milliseconds, 250..=60000** (`MIN_LIVE_AUTO_SEND_MS` /
  `MAX_LIVE_AUTO_SEND_MS`) — sanity bounds, not policy: below the gap between
  two spoken words Naru would post half a sentence, and a minute of silence is
  a conversation that has stopped. Outside them, or the wrong shape (a string,
  a fraction), is **422 `validation`** writing nothing.
- **A hand-edited value outside the bounds is not rejected on read.**
  `ConfigLive.auto_send_ms` reports the file verbatim, so the editor shows what
  the file actually says; the **page** clamps it
  (`frontend/src/liveCapture.ts::autoSendIdleMs`), so a hand-written `0` waits
  the minimum instead of posting a word at a time.
- **Read once per conversation the page joins** — a `useEffect` in `LiveHub`
  on going live, not on mount, since the hub is mounted for the life of the
  app — so an edit lands on the next conversation with no restart. If the read
  fails, the built-in wait applies: a settings file must never be what stalls
  a conversation.
- **It governs the microphone's held recording only** (mesa task 977 — a typed
  line is sent by Enter, since the capture box is a deliberate keystroke
  away). While the browser is listening, the recording flushes on
  whichever comes first: this silence boundary (`shouldFlushSilence`) or the
  listen switch.

`handoff-tokens` (mesa task 1606) is the context size, in tokens, at which the
live agent hands the conversation off. Absent or `null` ⇒
`DEFAULT_LIVE_HANDOFF_TOKENS` (150000); a whole number in
20000..=1000000, else 422 `validation` writing nothing. It is read fresh at
every spawn (`config::live_handoff_tokens`, both spawn sites and the handoff
successor) and stated in the spawn prompt; a hand-edited out-of-range value is
clamped there, and an unreadable file is the default. `naru live context`
reports it as `handoff_tokens` beside `over_handoff`. A fifth above it
(`live::recycle_tokens`, 180000 by default) is where `serve` hands off an idle
agent that never did (naru task 2402, `docs/live.md`).

### Routes

- `GET /api/config/live` → `ConfigLive`: `{auto_send_ms, auto_send_ms_default,
  handoff_tokens, handoff_tokens_default}`
  — the override (`null` when unset) beside the value Naru ships, sent by the
  server so the editor can show what blank means without a second copy of it
  in TypeScript. `prompt`/`default_prompt` are gone from this route entirely
  (mesa task 919) — not null, absent, since the prompt is a library item now
  (`GET /api/library`, `docs/library.md`). Gated like the other config
  getters (`require_agent_access`); a malformed config is **502
  `unavailable`**.
- `PUT /api/config/live`, body `{"auto_send_ms": <ms> | null, "handoff_tokens": <n> | null}` → echoes the
  getter. Absent leaves the setting alone, `null` removes it, restoring the
  built-in. A wait outside 250..=60000, or the wrong shape, is **422
  `validation`**, writing nothing. (`save_live` takes a raw JSON value, like
  `save_watchers`, so a bad value is named in a sentence rather than rejected
  by the deserializer as a 400.) `prompt` is no longer a key this route
  accepts — naming it is the same "unknown live setting" mistake naming
  `voice` here always was, not a special case. Gated with
  `require_agent_access`, the same posture as every other config write (mesa
  task 1021).

## Listen

A sixth, independent section names the **model** `live transcribe` asks the
naru-audio daemon to transcribe with (mesa task 955) — the input-side mirror
of Speech, above. (Naru task 1386 retired the external `auris` speech-to-text
binary this section was first written for; it is deprecated in favour of
naru-audio.)

```json
{
  "listen": {
    "model": "parakeet-tdt-0.6b-v2-int8"
  }
}
```

- **Absent or blank ⇒ no model is named.** Naru names no default model of
  its own: an unset model is sent to the daemon as `default`. There is
  deliberately **no `language` key**.
- **The list of models comes from the daemon**, not from Naru:
  `GET {audio.url}/v1/models`, every entry whose `x_kind` is `stt`, pulled or
  not (an unpulled one is a valid choice the transcribe path answers with the
  `naru-audio pull` command), filtered to bounded identifiers and cached with
  a TTL (`core::listen::models`, mesa task 1388: 10 s for a list, 2 s for an
  empty answer). An **empty list means Naru could not ask** — the daemon is
  down, or answered with something that wasn't a list of names — never "there
  are no models", so the editor falls back to a plain text box and the
  save-time membership check is skipped.
- **A model is a bounded identifier** (`core::listen::is_model_name`: up to
  64 ASCII letters/digits/`_`/`-`/`.`, starting with a letter or digit — the
  one deliberate difference from a voice's shape rule, since model names such
  as `parakeet-tdt-0.6b-v2-int8` contain a `.`), so a value can never be read
  as an option or reach a shell. The save path refuses anything else (`422`),
  and the *read* path drops it: a hand-edited `"--output /tmp/x"` transcribes
  with the default model rather than reaching the daemon. A config file that cannot be
  *read* is not a fallback at all — `live transcribe` answers **503
  `unavailable`**, the same answer the editor gets, rather than guessing at a
  setting it couldn't read. The Settings page still shows the raw stored
  value, the same split the watcher clamp draws.
- **Read on every request**, like `commands` on every spawn: change the model
  and the next transcription uses it, no restart. A malformed config file is
  `unavailable` on the transcribe route too (503) rather than a guessed
  default.
- **`engine`** (mesa task 1388) names what the **page** listens with:
  `"server"` (the naru-audio daemon) or `"browser"` (the Web Speech API
  — a deliberate opt-in, never a fallback). Absent/`null`/blank = `"server"`;
  any other word is **422**. The Settings page's Listen section edits it
  (mesa task 1391) and the page's `listenPath` acts on it (`docs/listen.md`).
- **`vocabulary`** (naru task 1754) is a string: the words and names the
  recogniser should favour, in naru-audio's `hotwords` grammar, stored
  verbatim (trimmed). One `term[ :boost]` per line; `#` starts a comment to
  the end of the line; blank lines are skipped; the whitespace-separated
  tokens before an optional last `:BOOST` token, joined by one space, are the
  term; a boost is above 0 and at most 8. `core::config::validate_vocabulary`
  refuses (**422 `validation`** naming the 1-based line, writing nothing) a
  `/` in a term, a non-numeric or out-of-range boost, a `:` inside a word
  or a stray `:` where the term belongs, an empty term, a term over 64
  bytes, a control character, and more than 128 terms. `null` or blank
  removes the key. The text is sent as `hotwords` on every transcription
  (see `docs/listen.md`). Read per request; a hand-edited value that no longer
  validates is logged once and not sent. The Settings page (Voice tab) edits
  it in a textarea and notes when the model in force ignores it.

### Routes

- `GET /api/config/listen` → `ConfigListen`: `{model, models, engine,
  engine_default, vocabulary, hotword_models, default_model}` — `vocabulary`
  the stored text or `null`; `hotword_models` the daemon's speech-to-text
  models whose `/v1/models` row has `x_hotwords: true` (empty when the
  daemon can't be asked) and `default_model` its `x_default` one,
  so the page can say whether the model in force uses the vocabulary;
  `model` is the override (`null` when unset) and
  `models` what the daemon offers (`[]` when Naru couldn't ask —
  **not** an error, since the setting must stay visible on a machine where
  the daemon isn't running); `engine` verbatim or `null`, beside
  `engine_default` (`"server"`). Gated like the other config getters
  (`require_agent_access`); a malformed config is **502 `unavailable`**.
- `PUT /api/config/listen`, body `{"model": "<name>" | null, "engine":
  "server" | "browser" | null, "vocabulary": "<text>" | null}` → echoes the getter. `null` **and** blank
  both remove the key. A name that isn't a model — or, when Naru has a list,
  isn't on it — or an unknown engine is **422 `validation`**, writing
  nothing. Gated with `require_agent_access`, the same posture as every other
  config write (mesa task 1021).

## Ambient

A tenth, independent section holds the **wake words** — the WHOLE list
naru-audio's ambient listener wakes on (naru tasks 1769, 2622).

```json
{
  "ambient": {
    "wake_words": ["Computer", "Jarvis"]
  }
}
```

- **Absent or `null` ⇒ `["Naru"]`.** "Naru" is an ordinary entry, the default
  when nothing is stored, and can be removed. **`[]` ⇒ no wake word at all**
  (voice wake off, written explicitly; a save never removes the key). Naru's
  mishearing spellings apply only while "Naru" is listed.
- **The first entry is primary: the assistant's name.** `config::assistant_name()`
  returns it ("Naru" when the list is empty or the file unreadable), and the
  live voice's spawn prompt tells the agent to go by it when it is not Naru
  (`docs/live.md`).
- **A list of strings.** Each entry is trimmed and a duplicate that differs
  only in case is dropped (the first spelling is kept). A blank entry, or one
  with fewer than 3 letters and digits in total (`a`, `it`, `OK`), is refused
  at save (`422`, nothing written), and so is one holding anything but
  letters, digits, spaces, `-`, `'` and `.`, or over 40 characters: the first
  entry is the name in the live agent's prompt, so no quote or newline may
  reach it (a hand-edited file that breaks this names the assistant Naru).
- **Matching is naru-audio's business.** Hyphens and dots count as
  spaces, so `Big-Bird` is the phrase "big bird" and `ok-computer` registers
  `computer` (the lead-in is stripped). A leading Hey/Hi/OK is optional, and
  sound-alike spellings are accepted for words of 4 or more letters.
- **naru-audio reads the file.** Inside the Mac app the page also posts
  `{"type":"wakeWords"}` after a save (`docs/live.md`, "Native host bridge").
  The Settings page shows the editor in the browser too, with a **Wake on
  voice** switch (on iff the list is non-empty) and a **Test my wake word**
  button that records one utterance, transcribes it and asks
  `POST /api/live/ambient/wake-check` whether it would wake.

### Routes

- `GET /api/config/ambient` → `ConfigAmbient`: `{"wake_words": [...]}`,
  `["Naru"]` when unset, `[]` when voice wake is off. Gated like the other config getters (`require_agent_access`); a
  malformed config is **502 `unavailable`**.
- `PUT /api/config/ambient`, body `{"wake_words": [...]}` → replaces the list
  and echoes the getter. `[]` is written as `[]` (voice wake off). A blank entry or one with
  fewer than 3 letters and digits, or one failing the character rule above, is **422 `validation`**, writing nothing. Gated with
  `require_agent_access`, the same posture as every other config write.

## Audio

A ninth, independent section says where the `naru-audio` daemon — the only
speech engine — listens (mesa task 1388):

```json
{
  "audio": {
    "url": "http://127.0.0.1:7870"
  }
}
```

Naru task 1386 retired the external `auris`/`kokoro-rs` binaries and the
`engine` key that switched between them and the daemon; they are deprecated
in favour of naru-audio. A leftover `engine` key in `config.json` is silently
ignored, and so is an `engine` key in a `PUT /api/config/audio` body.

- The daemon serves transcription (`POST /api/live/transcribe` →
  `/v1/audio/transcriptions`) and the three speak routes (→
  `/v1/audio/speech`, `wav`, streamed), and the `speech`/`listen` sections'
  offered lists and save-time checks come from it (`docs/listen.md`). Opening
  a Live session (`POST /api/live`, `naru live start`) asks the daemon to load
  its speech-to-text model (`POST {url}/api/load`, mesa task 1392) — a failure
  from `POST /api/live` feeds the server's probe, while `naru live start`
  waits for the load (up to 60 s) after its output and reports a failure
  only on stderr. A daemon refusal before the first byte of speech is
  503 `unavailable` with §4.4's "Naru's voice isn't available: …" sentence;
  one after it aborts the response body. The daemon caps speech input at
  16384 characters and Naru does not truncate, so a longer inbox item or
  turn answers 503 "…naru-audio reported: input is N characters; the cap is
  16384".
- **`url`**: a plain `http://host[:port]` (no TLS, path or query), default
  `http://127.0.0.1:7870`. **`NARU_AUDIO_URL`** (or `MESA_AUDIO_URL`), when
  set and non-empty, overrides the file. It may point at a daemon on another
  computer (naru task 1793): start that one with `naru-audio serve --listen
  0.0.0.0:7870 --allow-remote`. The daemon is loopback-only by default;
  `--allow-remote` exposes it to the network and turns off its Host check, and
  it has no authentication, so only do this on a network you trust. Naru calls
  the daemon from the server, so no browser `Origin` is involved.
- Read on every request. A hand-edited unusable value falls back to the
  built-in where it is used and is shown verbatim by the getter.
- Edited from the Settings page's **Audio** section (mesa task 1391): a
  **Daemon address** field (naru task 1793: a full `http://host:port` or a
  bare `host[:port]`, which gets `http://` put in front; blank sends `null`
  for the built-in; the server's 422 is shown on save), a **test connection**
  button that checks the typed address without saving it, a note when
  `NARU_AUDIO_URL` is overriding the setting, and the remote-daemon hint
  above, beside a status block (mesa task 1411) showing whether the daemon
  is reachable and its speech-to-text state (an `error` state claims no
  reachability, since a transport failure or a bad `/health` answer is one
  too), with the probe's `message` verbatim. That probe reads only
  `/health`'s `stt` block, so nothing is shown about speech-output
  readiness. A successful save drops the cached daemon probe
  (`audio::invalidate`) and the page refetches it, so the status shows the
  URL just saved.

### Routes

- `GET /api/config/audio` → `ConfigAudio`: `{url, url_default, url_env}`,
  `url` verbatim or `null` beside its built-in; `url_env` is the
  `NARU_AUDIO_URL`/`MESA_AUDIO_URL` value when it is set and valid (so
  actually overriding `url`), else `null`.
- `PUT /api/config/audio`, body `{"url": … | null}` →
  echoes the getter. `null` and blank remove the key; a bad value is **422
  `validation`**, writing nothing. Both verbs carry `require_agent_access`,
  like every other config route.
- `POST /api/config/audio/test`, body `{"url": … | null}` → `{url, state,
  message}` (naru task 1793): one **uncached** `GET {url}/health` through the
  same classification as the probe (`audio::check`; the TTL cache and the
  state-change log are untouched), `state` one of `ready`, `daemon_down`,
  `model_missing`, `incompatible`, `error`. `null`/blank checks the address
  in force. A malformed URL is **422 `validation`**; an unreachable daemon is
  a 200 with `daemon_down`, never a 5xx. `require_agent_access`, like the
  rest.

## Appearance

A twelfth, independent section holds the web UI's colour theme (naru task
1784):

```json
{ "appearance": { "theme": "light" } }
```

- **`theme`**: `"system"` (the built-in, absent/`null`), one of the shipped
  theme ids — `"dark"`, `"light"`, `"contrast"` (high-contrast dark), `"crimson"` (wine-black with crimson accents; a legacy `"red"` reads back as `"crimson"`) — or
  `"custom-<n>"`, an existing user-made theme (`docs/themes.md`). Anything
  else, including a `custom-<n>` that does not exist, is **422 `validation`**,
  writing nothing. Deleting the active custom theme clears the setting back to
  `system`. `system` follows the
  operating system's `prefers-color-scheme` live (dark → `dark`, otherwise
  `light`).
- **`mark-skin`** (naru task 2120): the live mark's skin id — `"waveform"`
  (the built-in, absent/`null`), `"face"` or `"blob"` (naru task 2121),
  picked in Settings → Appearance → **Mark**, or `"custom-<n>"`, an existing
  user-made skin (naru task 2122, `docs/mark-skins.md` "Custom skins").
  Anything else, including a `custom-<n>` that does not exist, is
  **422 `validation`**, writing nothing; deleting the chosen custom skin clears
  the setting back to `waveform`. A hand-edited unknown id reads back
  verbatim and the page draws the waveform. The allowed ids live in
  `config::MARK_SKINS` and `markSkin.ts::MARK_SKIN_IDS` — keep them in step.
  The skin contract is in `docs/mark-skins.md`.
- **`nav-mark`** (naru task 2607): `"off"` removes the mark at the top of the
  expanded nav — no slot, no mark, no animation loop; the nav's items move up
  into its place. `"on"` or absent (the default) shows it. Any other value is
  **422 `validation`**; the API takes it as a boolean (`PUT` `{"nav_mark":
  false}`, on removes the key) and `GET` answers `nav_mark: true|false`. Only
  the nav corner: the conversation head, the phone tier's floating orb and the
  dockable Mark panel (naru task 3171) are untouched. Toggled in Settings → Appearance → **Mark**; the page mirrors it
  in `localStorage` (`naru-nav-mark`) so a reload with it off never mounts the
  mark before the config answers.
- **Nothing in Rust reads it** beyond the getter and saver: the theme is the
  page's. `frontend/src/theme.ts` resolves the setting to one concrete theme
  and sets `data-theme` on `<html>`; the palettes are `:root[data-theme=…]`
  blocks in `frontend/src/themes.css` (`docs/style-guide.md` "Themes"). The
  allowed ids live in `config::APPEARANCE_THEMES` and `theme.ts::THEMES` —
  keep them in step.
- The page mirrors the last-applied *setting* in `localStorage`
  (`naru-theme`) and applies it in `main.tsx` before first render, so a reload
  does not flash the wrong theme; the config `GET` then reconciles it.
- Edited from Settings → **Appearance**: a radio of System plus each theme
  with palette swatches. A pick applies at once and is saved immediately (no
  save button); a refused save restores the previous theme and shows the error.

### Routes

- `GET /api/config/appearance` → `ConfigAppearance`: `{theme,
  theme_default, custom, mark_skin, mark_skin_default}` (the skin verbatim or
  `null` beside the built-in `"waveform"`), the theme verbatim or `null` beside the built-in
  `"system"`; `custom` is the active custom theme with its derived `vars` when
  `theme` is an existing `custom-<n>`, else `null` (a dangling id reads back
  verbatim and the page treats it as `system`).
- `PUT /api/config/appearance`, body `{"theme": … | null, "mark_skin": … |
  null}` (each optional, absent = unchanged) → echoes the getter.
  `null` and blank remove the key; an unknown theme is **422 `validation`**.
  Both verbs carry `require_agent_access`, like every other config route.

## Guard

A seventh, independent section holds the **cost-guard** settings — the numbers
`serve --watch-cost` and `mesa cc guard` compare a running Claude Code session
against, and what the watcher does about a session that crosses one (mesa tasks
1018 and 1054, `docs/cost-guard.md`).

```json
{
  "guard": {
    "cost-usd": 25.0,
    "total-tokens": 100000000,
    "cache-read-share": 0.98,
    "cache-read-min-tokens": 20000000,
    "repeat-count": 30,
    "context-tokens": 120000,
    "action": "stop"
  }
}
```

- `cost-usd` — estimated dollars inside the guard's hour-wide window at which
  a session is reported. **Absent or `null` ⇒ the built-in 25.** The editor
  requires a number greater than 0 and at most 100000; the upper bound is a
  sanity cap against a typo that would silently switch the rule off, not a
  policy.
- `total-tokens` — tokens in the same window at which a session is reported
  regardless of cost, since a cheap model can burn enormous volume for very
  little money. **Absent or `null` ⇒ 100000000.** A whole number ≥ 1.
- `cache-read-share` — the share of a session's tokens that must be cache
  **reads** for the spin-loop rule to fire. **Absent or `null` ⇒ 0.98.**
  Between 0.5 and 1: below half, "mostly cache reads" stops describing a loop
  and starts describing a healthy long session.
- `cache-read-min-tokens` — the token floor the spin-loop rule needs before it
  fires at all. **Absent or `null` ⇒ 20000000.** A whole number ≥ 1. A session
  three messages long is trivially 100% cache-read and perfectly healthy; this
  is what separates it from an agent re-reading its context forever.
- `repeat-count` — how many times in a row a session may run the **same**
  trivial `Bash` command before it is reported. **Absent or `null` ⇒ 30.** A
  whole number between 1 and 100000; the upper bound is the `cost-usd` sanity
  cap, not a policy. "Trivial" means the command's output was under 16 bytes,
  which is what separates a wedged `echo idle` loop from an agent legitimately
  re-running something that produces work.
- `context-tokens` — the input-side size (`input + cache read + cache
  creation` tokens) of a session's newest main-thread turn at which the
  `context` rule reports it. **Absent or `null` ⇒ 120000.** A whole number ≥ 1.
  Alert-only whatever `action` says: a session over this and nothing else is
  reported and left running.
- `action` — what the watcher **does** about a breach. **Absent or `null` ⇒
  `"stop"`.** Exactly one of two lowercase strings:
  - `"stop"` — run `claude stop <job id>` on the session, then file the alert
    saying so. The conversation survives; `claude attach <job id>` resumes it.
  - `"report"` — file the alert and nothing else, the behaviour before task
    1054.

  Anything else is refused by the editor, and in a hand-edited file falls back
  to the built-in like an out-of-range number.
- **Read at the top of every tick, not cached** — the `watchers` rule: edit
  the file (or Settings) and the very next tick uses it, no restart. A config
  file that cannot be *parsed* skips the tick and logs, rather than guarding
  against guessed numbers.
- A hand-edited value of the right type but outside its bound (found in the
  file, not written through `PUT`) falls back to the built-in **for that key
  alone** on read, the same clamp posture `queue-concurrency` takes — a stray
  `0` must not switch the guard off silently. Only the write path is strict,
  and the Settings page still shows the raw stored value.

### Routes

- `GET /api/config/guard` → `ConfigGuard`: each of the seven keys **verbatim**
  (`null` when unset) beside its built-in (`cost_usd_default`,
  `total_tokens_default`, `cache_read_share_default`,
  `cache_read_min_tokens_default`, `repeat_count_default`,
  `context_tokens_default`, `action_default`). Gated like the other config getters
  (`require_agent_access`); a malformed config is **502 `unavailable`**.
- `PUT /api/config/guard`, body `{"cost_usd": <n> | null, "total_tokens": …,
  "cache_read_share": …, "cache_read_min_tokens": …, "repeat_count": …,
  "context_tokens": …,
  "action": "stop" | "report" | null}` → echoes the getter.
  Absent leaves a key alone; `null` removes it, restoring the built-in. Any
  out-of-range or wrong-typed value is **422 `validation`**, writing nothing —
  the whole update is checked before the file is touched. Gated with
  `require_agent_access`, the same posture as every other config write (mesa
  task 1021).

## Keymap

An eighth, independent section rebinds the web UI's **global** keyboard
shortcuts (mesa task 1079, `docs/keyboard.md`) — and the only one edited from
Settings that Naru's own Rust reads nothing from.

```json
{
  "keymap": {
    "create-task": ["n"],
    "focus-left": ["a", "ArrowLeft"]
  }
}
```

- One entry per **action**, holding a **list** of chords — because the spatial
  nav has always answered to a letter *and* an arrow. The thirteen actions are
  `command-palette`, `focus-left`, `focus-down`, `focus-up`, `focus-right`,
  `create-task`, `live-listen`, `live-cancel` (Escape — discard what the
  live microphone heard and mute it, mesa task 1354) and the dock's
  `dock-left`, `dock-right`, `dock-bottom`, `dock-fold-all` (naru task 3131,
  `docs/dock.md` "Edge zones") and `dock-panels` (naru task 3172): exactly the seven global `window` keydown
  listeners the app mounts. The Files tab's chords, the code editor's
  Cmd/Ctrl+S and a modal's Escape are deliberately **not** here — each belongs
  to one panel that is on screen and owns the keyboard while it is, which is a
  different thing from a binding the whole app answers to.
- **An absent action ⇒ the chords Naru ships**, so defaults are never written:
  only overrides live in the file, and `PUT null` removes an entry rather than
  storing the default back. The shipped table is
  `config::KEYMAP_ACTIONS` — `Mod+Shift+P` and `Mod+K`; `h`/`ArrowLeft`, `j`/`ArrowDown`,
  `k`/`ArrowUp`, `l`/`ArrowRight`; `a`; `Mod+Shift+L`; `Escape` — the first
  seven exactly what the app answered to before the section existed.
- A **chord** is written modifiers-then-key, `Mod+Alt+Shift+<key>`, and stored
  canonicalized (modifiers in that order, a single-character key lowercased),
  so the file never holds two spellings of one binding. `Mod` is
  meta-**or**-ctrl: one name for both platforms, because a keymap saved on a
  Mac has to mean the same thing on the Linux box reading the same file. The
  key itself is whatever `KeyboardEvent.key` reports (`ArrowLeft`, `Enter`,
  `/`, `a`) — Naru invents no key names, so what the editor records from a real
  keystroke is exactly what is stored.
- **A collision between two actions is refused**, which is the one rule no
  other section has: a keymap is not a set of independent values but a
  partition of the keyboard, so an override is judged against the whole map the
  save would leave behind — including the actions the user never touched. The
  server refuses exactly what the editor refuses.
- **Nothing in Rust reads this section.** The shortcuts are the page's; Naru's
  job is to store them and to refuse what the editor refuses.
- The read path is **forgiving** where the write path is strict, the
  `queue-concurrency` clamp posture: a hand-edited entry Naru cannot use — a
  non-list, an empty list, a malformed chord, an action it does not bind — is
  dropped, costing **that action** its override and nothing else. The page then
  falls back to that one action's shipped chords.
- The page fetches the section **once, at mount** (`frontend/src/keymapStore.ts`
  — one `GET` however many listeners ask), and the shipped chords are in force
  until it answers, so a refused or unreadable config leaves the app with
  shortcuts rather than none. A save publishes its own response straight to the
  listeners, so a rebind takes effect with no reload.

### Routes

- `GET /api/config/keymap` → `ConfigKeymap`: `{actions: [{action, value,
  default}]}` in the shipped order, where `value` is the override (`null` when
  unset) and `default` is the chords Naru ships. Gated like the other config
  getters (`require_agent_access`); a malformed config is **502
  `unavailable`**.
- `PUT /api/config/keymap`, body a **flat map of action id to chords** —
  `{"create-task": ["n"], "focus-up": null}` — → echoes the getter. Unlike its
  fixed-key siblings the body is a table, because the actions are one: an
  absent action is left alone, `null` removes its override, a list replaces it.
  An unknown action id (named in the message), a malformed chord, an empty list
  and a chord two actions would share are each **422 `validation`**, writing
  nothing. Gated with `require_agent_access`, the same posture as every other
  config write (mesa task 1021).

## Gate

`scripts/config-check.sh` — all three commands driven by a configured hook
(placeholders, a quoted template token, a name with spaces as one argument,
an absent value as the empty string), the built-in argv proven unused while
they are set and byte-for-byte unchanged when they aren't, the `id: null`
no-receipt path, hot reload with no restart, and the malformed /
unsupported-placeholder failures — plus `GET`/`PUT /api/config`: the round
trip, the blank-clears-the-key rule, untouched keys and unknown sections
preserved, a just-saved template driving the very next spawn, and the 422/502
refusals leaving the file byte-identical — and, for multi-line hooks, a script
driving each of the three actions, a hostile `{name}`/`{prompt}` (quotes,
backticks, `$()`, a trailing backslash, a newline) arriving byte-identical in
a word position, inside `"…"`, inside `$( (…) )` and in a heredoc body while
executing nothing, a configured hook whose value holds a space and a quote
reaching the stub as **one** argument, the `$MESA_*` read-time migration and
save-time refusal, and the 422s for an out-of-scope placeholder, one in single
or `$'…'` quotes, a heredoc delimiter, arithmetic, and a bash syntax error. It writes a real
`~/.mesa/config.json` under a throwaway `HOME` rather than using
`MESA_CONFIG_FILE`, so the default path resolution is covered too. For
watchers it also covers the round trip (`GET` reporting the default with a
`null` override, `PUT` setting/clearing `queue_concurrency`), 0 and a
non-integer rejected as 422 writing nothing, 502 on a malformed file, and
`commands`/`pricing`/an unknown section surviving a watchers write and vice
versa.

For speech it covers the round trip with no daemon running (`GET` reporting
`voice: null` and an empty voice list, since the voices come from the
daemon, which this gate does not run), the saved voice written to the file,
`null` **and** `""` both removing the key, a voice that isn't a bounded
identifier 422 writing nothing, 502 on a malformed file, each of the other
four savers preserving `speech` and vice versa, and both verbs refused to a
request that isn't from this machine's own page. The `model` key (mesa task
1425) is covered the same way: a round trip beside the voice, `null` and `""`
removing only the model, and a non-name 422 on `PUT` and on `GET ?model=`;
the part that needs a daemon (the model on the request, the voices following
it) is `core::speech`'s and `core::config`'s Rust tests against a stub
daemon. The **preview** route is `scripts/api-check.sh`'s, beside the speak
route whose contract and gate it shares (5c): with no daemon a valid request
reaches the handler and answers 503 `unavailable`, an option-shaped name is
422, and the agent gate holds in both serve modes.

For live it covers `auto-send-ms`, the section's one remaining key: `GET`
reporting `null` beside the built-in 2000 and no longer mentioning `prompt` or
`default_prompt` at all, a saved wait written as a JSON number (a quoted one
would read back as nothing) and echoed, `null` removing the key, 0 / -1 / 2.5 /
60001 / `"2000"` each 422 `validation` writing nothing, `prompt` and `voice`
both rejected as an unknown live setting, 502 on a malformed file, each of the
other savers preserving `live` and vice versa, both verbs refused to a request
that isn't from this machine's own page, and the migration case: a
`live.prompt` key left behind by an older Naru survives a `GET` unread and a
`PUT` of `auto-send-ms` untouched. "A configured prompt reaches the spawn,
replacing the built-in" moved with the prompt itself (mesa task 919) — it is
now `scripts/library-check.sh`'s assertion, proved through a forked library
row instead of a config key.

For guard the coverage lives in its own gate, `scripts/cost-guard-check.sh`
(`docs/cost-guard.md`), since the thresholds are only meaningful against a live
session: `GET` reporting all-null values beside the four built-ins, a saved
threshold governing the very next verdict with no restart, `null` restoring the
built-in, every out-of-range and wrong-typed value 422 writing nothing, an
unknown body key ignored, and **all six** other sections surviving the guard
section's save.

For keymap it covers the round trip (`GET` reporting all thirteen actions with a
`null` override beside the chords Naru ships, the spatial nav's letter-and-arrow
pair included), a chord stored **canonicalized** and only the override stored,
`PUT null` removing an entry, `commands`/`watchers`/`live`/an unknown section
surviving a keymap write and vice versa, an action absent from the body left
alone, a malformed chord / an unknown action (named in the message) / a chord
the spatial nav already holds / two clashing actions in one body each 422
writing nothing, both verbs refused to a request that isn't from this machine's
own page, and the forgiving read: a hand-edited entry Naru cannot use dropped
beside a good one that survives.

For pricing it also covers the round trip: `GET` showing the built-ins with
null values, an override and a wholly new prefix landing, `PUT null` restoring
one and deleting the other, each section surviving the other's write, a
negative rate and a whitespace-bearing prefix as 422, both verbs 502 on a
malformed file, and a request that isn't from this machine's own page refused
without touching the file.

## Notify

A tenth, read-only section names the base URL `naru notify --open` builds its
Telegram button from (mesa task 1482): `{ "notify": { "base-url":
"http://192.168.1.5:7770" } }`. Only the CLI reads it — no API route, no
Settings UI — and every other section's save preserves it. See `docs/notify.md`.

## `NARU_HOME` and the dev environment (naru task 2091)

`NARU_HOME` (or `MESA_HOME`), when set and non-empty, is Naru's home directory
itself — the `~/.naru` that holds `config.json`, `runs/`, `logs/` and
`workspace/` — taken verbatim (absolute, no `.mesa` fallback). Everything that
resolves through `config::dot_dir_in` follows it. The database and other data
dirs have their own overrides (`NARU_DB`, `NARU_KB_DIR`, …).
`scripts/dev-env.sh` sets all of them under `~/.naru-dev`, points
`NARU_AUDIO_URL` at `:7871`, and `exec`s `target/release/naru serve --port 7771`
with every watcher off. It never installs, restarts or overwrites the real
install (`scripts/self-deploy.sh` does that).
