#!/usr/bin/env bash
# Mesa-live gate (mesa task 855): exercises the spoken-conversation surface end
# to end — the `mesa live` CLI group and the `/api/live*` routes — against a
# throwaway MESA_DB, a stub `claude` (MESA_CLAUDE_BIN) and a stub `loki`
# (MESA_LOKI_BIN). No real agent, no speech daemon and no real screen are ever
# touched.
#
# Covers, in order:
#   1. the CLI with nothing running — `status` prints null and exits 0, every
#      other verb is `not_found` naming `mesa live start`, and the usage errors
#      (exit 2) around them, including `--quiet` refused on `turns` and `look`;
#   2. the CLI happy path on a --no-agent session: start -> say -> navigate ->
#      turns -> sidebars -> stop -> status, plus the `--quiet` key sets compared
#      with jq (a turn drops `text`; a session drops nothing);
#   3. every `Validation` rule reachable from a surface — the route shape, the
#      8192-char text bound, a mesa turn with neither text nor action, an
#      unknown project — and the `conflict` that enforces one live session;
#   4. the spawn: project resolution by id AND by name, the `live-agent`
#      template's argv (`--agent naru-live`), the session name and working
#      folder, the prompt arriving as ONE argument and carrying the session
#      line alone (a hostile project name is data, never syntax), the
#      `naru-live` agent definition seeded into $HOME/.claude/agents on the
#      first start and never overwritten after it, and a failed spawn ending
#      the session it opened rather than stranding it;
#   5. the API twin over a live `serve` — the `{session:null,turns:[]}` empty
#      state, start/stop, the 409, the utterance write, the route write and the
#      context riding with it (both halves recorded, the CLI reading back the
#      same context, the three-way context key — omitted keeps, null clears, a
#      value replaces (task 1016) — the closed `kind` vocabulary and the
#      200-char field bound), the `?after=` cursor and the idempotent
#      played stamp;
#   6. the loop the two surfaces make together: an utterance posted over HTTP is
#      handed to `mesa live listen` exactly once, never twice, a quiet wait
#      prints `null` and exits 0, and the session's `working_since` opens when
#      the utterance is handed over, survives a reply and closes on the next
#      wait that finds nothing (task 894);
#   7. GET /api/live/turns/{id}/speak — the route's shape with no naru-audio
#      daemon: `unavailable` for a permitted request, `validation` for a
#      pure-navigate turn, 404 for an unknown turn;
#   8. `mesa live look` (task 895) against a stub loki — the window box riding
#      in the route report and read back by `mesa live status`, its own
#      three-way key and the two-client scenario that made it one (a desktop
#      reports route+context+box, a phone reports a route alone, and the box
#      survives for `look` to match — task 1016), an impossible box refused,
#      and which window the box picks: the person's rather than
#      the headless `mesa` beside it, `unavailable` when nothing is at the box
#      (or no browser reported one), `conflict` when two windows are; plus the
#      speaker claim (mesa task 1267) — `POST /api/live/speaker` naming one
#      client, a route report carrying an id refreshing but never stealing it,
#      a second client's press moving it, the bounds, and `GET /api/live`
#      carrying it on the poll the page already makes;
#   9. the security boundary in default mode — the Host allowlist, the
#      Content-Type gate on every live write, and the agent gate on the four
#      routes that carry it (POST/DELETE /api/live, speak, the speaker claim)
#      contrasted with the plain guard on their neighbours;
#  10. the same boundary under `--lan`: Host skipped, Content-Type still
#      firing, and the agent-gated routes keeping their stronger gate;
#  15. the handoff (mesa task 1150): `mesa live handoff` spawning a successor
#      on the SAME session with the note and the last 10 turns appended after
#      the notebook and summary blocks, the same leading argv as the first
#      spawn (the cache-prefix invariant), the lease refusing the outgoing
#      agent's every verb as `conflict` while a lease-less person still
#      drives, the successor's first `listen --lease` stopping the predecessor
#      exactly once, a failed spawn leaving the session untouched, an empty
#      note refused, `mesa live context`'s key set (no `--quiet`), the page
#      seeing one session id throughout, and `handoff --quiet`'s key set;
#      plus delegate results (mesa task 1359): `live result` not_found with
#      nothing live, `listen` handing a result out once and before a waiting
#      turn as `kind: result` (never a turn, never on the page), blank and
#      over-16384 validation, the `--quiet` key set, a handoff naming the
#      outgoing agent's running delegate to the successor, and the
#      successor's listen leaving that agent running until its delegate
#      finishes, delivering the result posted after the handoff, then
#      stopping it once; a listen left waiting across a handoff ending in
#      conflict, and a later handoff or `live stop` stopping a predecessor
#      that is still deferred;
#  18. barge-in (mesa task 1595): `mesa live hook` and the `live-barge-in.sh`
#      built-in delivering mid-turn speech at the agent's next tool call — a
#      PreToolUse deny carrying the words, a PostToolUse additionalContext,
#      two turns in order, claimed once (listen then gets `null`), scoped to
#      the naru-live main thread (a subagent's `agent_id`, another
#      `agent_type`, another event, a wrong lease or session, no drive line all
#      print nothing and leave the turn), a delegate result left for `listen`,
#      `working_since` opened by a claim and never cleared by an empty one,
#      and the extracted script (shebang, `bash -n`, passes the deny through,
#      ignores an ordinary payload, garbage exits 0);
#  11. session memory (mesa task 921): the `mesa live summary` CLI round-trip
#      (set/show/list, the upsert keeping `created_at`), its `--quiet`
#      contract (drops `body` only; `list --quiet` is a usage error; `--quiet`
#      typed AFTER the text lands in the body, the `live say` trap), the
#      validation/not_found/usage error shapes, `live turns --session` reading
#      an ended session's turns, and the `live-summary` template firing on
#      `live stop` — argv shape, session name, one-argument prompt — with its
#      two guards (no turns spawns nothing; a second stop is not_found and
#      spawns nothing), the recall join proving the notebook AND the single
#      most recent summary reach the NEXT conversation's spawned prompt argv
#      (both after the session line, never before, the notebook first, and
#      no older summary riding along — mesa task 1147 cut recall from 5 to
#      1), the archive being append-only (a summary for a session older than
#      dozens of already-summarised ones still readable, every row kept),
#      and the project-delete cascade;
#  12. POST /api/live/transcribe (mesa task 954), with no naru-audio daemon
#      running (NARU_AUDIO_URL points at a closed port): a well-formed
#      recording is 503 `unavailable`; a body one byte over the 25 MiB cap is
#      answered 413 validation naming the limit, still as JSON, distinct from
#      422 for invalid/empty/missing base64; both halves of the boundary in
#      default mode (Content-Type, agent gate); and under `--lan` **both verbs
#      are present and relaxed, not absent** — a LAN POST reaches the handler,
#      the GET answers `{"available": false}`, and the Content-Type gate still
#      fires;
#  13. the whiteboard (mesa task 1071): `mesa live board` — the four kinds and
#      where each body comes from (a typed body, `--file` with the kind from
#      its extension, `--image` stored as base64 with its `content_type` from the
#      inline-image allowlist, `--workflow` as an ESCAPED SVG snapshot a later
#      graph edit cannot change), `--say` speaking a turn beside the board,
#      the required-source and required-destination ArgGroups and the rest of
#      the exit-2 usage errors (`list --quiet` among them), the bodiless
#      oldest-first `list`/`show` and the `--quiet` key set (drops `body`
#      alone), `keep` into an artifact and onto a task (decoded image bytes,
#      authored `naru-live`) with an image board refused the artifact and
#      pointed at `--task`, the retention bound pruning to the newest 20,
#      `clear`'s bodiless echo, and `GET /api/live/boards/{id}/render` — a
#      type per kind, nosniff, inline, byte-identical bodies and the artifact
#      CSP verbatim on the two document kinds — with the identical header set
#      in default mode AND under `--lan`, the absence of any route that writes
#      caller-supplied board content, and the render route answering 404 `not_found` once the
#      conversation has ended (the row survives like a turn's; every read of
#      it stops); plus ink (mesa task 1353): an utterance carrying a PNG and
#      its board id writing the PNG byte-identical under MESA_LIVE_INK_DIR
#      with `image_path`/`board_id` on the turn (null on a plain one),
#      `listen` printing both and `--quiet` keeping them, bad base64 / a
#      non-PNG / an unknown or foreign board / one byte over LIVE_INK_MAX
#      each 422 validation writing nothing, and `board keep --task`
#      attaching the ink as `<name>-ink.png` while `--project` refuses an
#      inked board;
#  14. live memory v2 (mesa task 1147): the `mesa live memory` notebook CLI
#      round trip (list/show/add/replace/delete/touch) with the `--quiet` key
#      set (drops `body` alone; `list --quiet`/`search --quiet` are usage
#      errors; `--quiet` typed mid-text lands in the body, and after
#      search words is a word), `touch`
#      with no live session being not_found, every guard — the empty body,
#      the 600-char entry bound, and past the 1000-word budget an add or
#      replace neither refused nor retiring anything (mesa task 1337: no
#      `evicted` key on the CLI or over the API, no row ever retired as
#      `evicted` — the dream pass owns the budget),
#      the 30%-removal rule refusing a delete above the 100-word floor and
#      allowing one below it, a replace judged on the words it removes — a
#      retired row surviving in `list --all` and in the archive, `search`
#      hitting a turn, a summary and a note with their `kind`s, `ref_id`s
#      and bracketed snippets, a query carrying `"` and `AND` searched as
#      words rather than erroring, an entry unused for N ended sessions
#      staying active as a retirement candidate (mesa task 1337: `live start`
#      retires nothing and says nothing, the dream prompt marks it
#      `, unused`, the stop at which it crosses the mark spawns a dream pass
#      and the next stop does not; `live memory keep` stamping `kept_at`
#      once, idempotently, with no live session, `--quiet` dropping `body`
#      alone, and a kept entry no longer marked `, unused`; an unknown or
#      retired id `not_found`), the four `/api/live/memory` routes
#      with both halves of the security boundary in default mode AND under
#      `--lan` (the Settings posture: `require_agent_access`, reads
#      included), and `GET /api/live` carrying no notebook (the 2s poll stays
#      bounded); then the dream pass (mesa task 1152): `merge` retiring its
#      sources as `merged` with `merged_into` pointing at the new row, which
#      carries the OLDEST source's provenance, both text bodies still
#      searchable, its refusals (one id, a repeated id, a retired or unknown
#      id, an empty body, no --ids) touching nothing, its removal guard
#      judged on the NET words and a merge past the budget retiring nothing
#      but its sources, `restore` un-retiring a
#      merged or deleted row (retirement fields cleared, nothing else moved),
#      past the budget too, and refused on an active row, the `--quiet` key
#      set on both, and `dream` — `--quiet` a usage error, `{spawned:
#      false}` under two entries, `conflict` while a session is live (never
#      spawning), the built-in `live-dream` template's argv with
#      DREAM_PROMPT plus every active entry line and no retired one in the
#      workspace cwd, and a configured template receiving `{prompt}`
#      byte-identical and `{id}` as the newest session's;
#  16. notice turns (mesa task 1157): `mesa live notice permission`
#      writing a mesa turn with the fixed text, no action and `notice` set,
#      the `--quiet` key set (drops `text`, keeps `notice`), the dedupe (a
#      second call answers the SAME id and writes nothing) and a fresh
#      `next_user_turn` span allowing a fresh one, a bad kind a usage error
#      (`stalled` included, removed by mesa task 1218) and `not_found`
#      with nothing live; `POST /api/live/notice`'s round
#      trip, its 422 for a bad/missing kind, its 404 with nothing live and
#      the Content-Type gate; `GET /api/live` answering `blocked: null` for a
#      plain stub job and `"permission prompt"` once the stub reports the
#      session's job blocked; and the notice absent from
#      `mesa live memory search` while the agent's own turn is found;
#  17. the automatic dream (mesa task 1155): `mesa live context` carrying
#      `dream` (null under threshold), a handoff under threshold resting
#      nothing and spawning no dream, two lookalike entries making `context`
#      report a reason and the next handoff spawn the `live-dream` template
#      beside the successor with `resting_since` set (on `live status` and
#      `GET /api/live`), the explicit verb still `conflict` while resting,
#      `listen --lease` waking the session once the stub reports the dream
#      job done (predecessor still stopped once), and `live stop` spawning
#      a dream over threshold and none under it.
#
# Naru task 1886 moved the conversation's agent itself off `claude --bg` onto
# `naru run` (core::runner): `live start`/`handoff` start a run whose receipt is
# `run:<job>`, launched as `claude -p --input-format stream-json … --agent
# naru-live --name {name} --session-id <uuid>` with the spawn prompt as the
# first stream-json user line on stdin; the stub's matching branch answers a
# result per user line and records each run's argv/cwd/prompt under
# $STUB_DIR/runs/<job>/. Stopping an agent is the run's `stop` marker (a
# handoff writes it at once unless the outgoing run has delegates, else the
# successor's `listen` does), `live context` reads the run's session uuid from
# job.json, and a run receipt is never `blocked` (section 16 rebinds a session
# to a legacy `--bg` receipt to keep the derived `blocked` covered). The
# trap kills only the runner/claude pids this gate's job directories hold.
#
# Naru task 1690 moved the summariser and both dream passes off `claude --bg`
# agents: each is one synchronous `claude -p --output-format json
# --json-schema` call (no tools) inside a detached `naru __job`, and Naru
# applies the answer itself. The stub's `-p` branch records each call per
# kind (summary / dream), `hold-p` keeps one running, and a kind's
# `<kind>-out.json` is its staged answer (none staged = the call fails, so a
# job a section is not about writes nothing). The sections above assert the
# argv, the schema, the prompt (it carries the turn log and the notebook, no
# `mesa live` command), the cwd, that `live stop`/`handoff` do not wait for
# the call, that a refused edit never blocks the others (and lands in
# `logs/memory-jobs.log`), and that a saved `--bg` override is ignored.
set -euo pipefail
# Drop inherited NARU_* vars: Naru reads them before MESA_*, so one would escape this script's isolation.
unset $(env | sed -n 's/^\(NARU_[A-Za-z0-9_]*\)=.*/\1/p')

cd "$(dirname "$0")/.."
command -v jq >/dev/null || { echo "jq is required" >&2; exit 1; }

cargo build --quiet
MESA=target/debug/mesa

TMP=$(mktemp -d)
# A free port per server, so a concurrent check's server never answers ours.
free_port() { python3 -c 'import socket;s=socket.socket();s.bind(("127.0.0.1",0));print(s.getsockname()[1])'; }
# A detached memory job (`naru __job …`, naru task 1690) may still be running
# when the gate ends and would write into $TMP while it is removed, so the trap
# waits (bounded, ~10s) for any whose command line names the physical $TMP
# (its --dir is under the throwaway HOME or project folder) before the rm.
TMP_PHYS=$(cd "$TMP" && pwd -P)
wait_jobs() {
  local i
  rm -f "$TMP/stub/hold-p"
  for i in $(seq 1 100); do
    pgrep -f "__job.*$TMP_PHYS" >/dev/null 2>&1 || return 0
    sleep 0.1
  done
}
# The live agent is a `naru run` job (naru task 1886): a detached runner and
# its stub claude outlive the command that started them. Kill exactly the ones
# this gate started, by the pids their job directories hold (runner.pid and
# job.json), never by a pattern other sessions' identical processes match.
kill_runners() {
  local d pid
  for d in "$TMP"/home/.naru/runs/*/; do
    for pid in $(cat "$d/runner.pid" 2>/dev/null) $(jq -r '.runner_pid // empty, .claude_pid // empty' "$d/job.json" 2>/dev/null); do
      kill "$pid" 2>/dev/null || true
      kill -- "-$pid" 2>/dev/null || true
    done
  done
}
trap '[ -n "${SERVER_PID:-}" ] && kill "$SERVER_PID" 2>/dev/null;
      [ -n "${LAN_PID:-}" ] && kill "$LAN_PID" 2>/dev/null;
      kill_runners; wait_jobs; rm -rf "$TMP"; true' EXIT
export MESA_DB="$TMP/mesa.db"
# Where a user turn's annotated board is written (mesa task 1353, section 13):
# never beside the developer's own db.
export MESA_LIVE_INK_DIR="$TMP/live-ink"
export MESA_LIVE_REPORTS_DIR="$TMP/live-reports"
# This gate asserts the BUILT-IN `live-agent` template, so the developer's own
# ~/.mesa/config.json must not leak in (config-check.sh owns the configured
# half, under a throwaway HOME).
# The config file is pinned to an empty one; the only speech engine is the
# naru-audio daemon, which this gate never starts, and NARU_AUDIO_URL points at
# a closed port so a daemon on the developer's machine cannot answer a speak or
# transcribe request.
echo '{}' > "$TMP/empty-config.json"
export MESA_CONFIG_FILE="$TMP/empty-config.json"
export NARU_AUDIO_URL="http://127.0.0.1:9"
# This gate pins `listen`'s hand-out; the serve push loop (naru task 2051,
# scripts/live-push-check.sh) would take the turns first, so it is off here.
export NARU_LIVE_PUSH=off
# A live start seeds the `naru-live` agent definition into
# $HOME/.claude/agents (mesa task 1068), and every unbound spawn runs in
# $HOME/.naru/workspace, so the whole gate runs under a throwaway home rather
# than writing into the developer's own. Physically resolved: a child records
# its cwd, and /tmp is a symlink on macOS.
mkdir -p "$TMP/home"
HOME=$(cd "$TMP/home" && pwd -P)
export HOME

CHECKS=0
fail() { echo "FAIL: $*" >&2; exit 1; }
ok() { CHECKS=$((CHECKS + 1)); echo "ok: $*"; }

# wait_p <summary|dream> <n> — blocks until the stub has recorded <n> calls of
# that kind (a memory job runs detached, so its effects are polled for).
wait_p() {
  local i
  for i in $(seq 1 100); do
    [ "$(cat "$STUB_DIR/p-$1-calls" 2>/dev/null || echo 0)" -ge "$2" ] && return 0
    sleep 0.1
  done
  fail "the stub never recorded $2 $1 call(s) (got $(cat "$STUB_DIR/p-$1-calls" 2>/dev/null || echo 0))"
}
# pc <summary|dream> — how many calls of that kind the stub has recorded.
pc() { cat "$STUB_DIR/p-$1-calls" 2>/dev/null || echo 0; }
# p_base <kind> — the call count after letting a straggler from the step
# before land, to compare against with no_new_p.
p_base() { sleep 0.3; pc "$1"; }
# no_new_p <kind> <base> <what> — no job of that kind ran since <base>: a job
# is spawned before the command that started it returns, so a short wait is
# enough to see one.
no_new_p() {
  sleep 1
  [ "$(pc "$1")" = "$2" ] || fail "$3 (got $(( $(pc "$1") - $2 )) new $1 call(s))"
}
# wait_for <description> <command...> — polls the command until it succeeds.
wait_for() {
  local what=$1 i
  shift
  for i in $(seq 1 100); do
    "$@" && return 0
    sleep 0.1
  done
  fail "timed out waiting for $what"
}

# run <expected-exit> <cmd...> — captures STDOUT, STDERR, CODE.
run() {
  local expected=$1; shift
  set +e
  STDOUT=$("$@" 2>"$TMP/stderr")
  CODE=$?
  set -e
  # The naru-audio probe logs its state to stderr when no daemon answers
  # (`warn audio state unknown -> daemon_down …`); that is not what the
  # "nothing on stderr" checks below are about.
  STDERR=$(grep -v '^\(warn\|info\) audio state ' "$TMP/stderr" || true)
  [ "$CODE" -eq "$expected" ] ||
    fail "expected exit $expected, got $CODE: $* (stderr: $STDERR)"
}

jqs() { jq -r "$1" <<<"$STDOUT"; } # query last stdout
jqe() { jq -r "$1" <<<"$STDERR"; } # query last stderr

# ---- stub claude (`live start` spawns an agent through agents::spawn_bg) ----
#
# A stub, not the real CLI: this gate asserts the argv the `live-agent`
# template produces and the fact that the prompt is one argument, neither of
# which needs a real Claude Code session. It records the last spawn's argument
# count, its leading flags, its final argument (the prompt) and its working
# directory, so the assertions below can read them back. A `fail` marker turns
# it into a spawn that cannot start — the case that must end the session again.
STUB_DIR="$TMP/stub"
mkdir -p "$STUB_DIR"
cat > "$STUB_DIR/claude" <<EOF
#!/usr/bin/env bash
[ -e "$STUB_DIR/fail" ] && { echo "stub claude is down" >&2; exit 1; }
case "\$1" in
  -p)
    # The live conversation itself (naru task 1886): a \`naru run\` job, so
    # \`claude -p --input-format stream-json …\` with the spawn prompt as the
    # first user line on stdin. Per run (\$NARU_RUN_DIR names the job) it
    # records the argv one element per line, the cwd, the prompt text and the
    # raw first line under \$STUB_DIR/runs/<job>/, the argv LAST so its
    # presence says the rest is written, then answers a result per user line
    # like runner-check.sh's stub and ends when its stdin does.
    if [[ " \$* " == *" --input-format "* ]]; then
      RID=\$(basename "\$NARU_RUN_DIR")
      D="$STUB_DIR/runs/\$RID"
      mkdir -p "\$D"
      pwd > "\$D/cwd"
      IFS= read -r FIRST || exit 0
      printf '%s\\n' "\$FIRST" > "\$D/first-line"
      jq -j '.message.content[0].text' <<<"\$FIRST" > "\$D/prompt"
      printf '%s\\n' "\$@" > "\$D/flags.tmp"
      mv "\$D/flags.tmp" "\$D/flags"
      printf '{"type":"result","subtype":"success","is_error":false,"result":"ok"}\\n'
      while IFS= read -r LINE; do
        printf '%s\\n' "\$LINE" >> "\$D/stdin.log"
        if [ "\$(jq -r '.type' <<<"\$LINE")" = control_request ]; then
          # An interrupt (naru task 1889): while a held turn is open, cut it
          # the way claude does, with a result for the interrupted turn.
          if [ -e "$STUB_DIR/hold-turn" ]; then
            rm -f "$STUB_DIR/hold-turn"
            printf '{"type":"result","subtype":"error_during_execution","is_error":true,"result":"interrupted"}\\n'
          fi
          continue
        fi
        # \`hold-turn\` keeps a turn in flight: no result until interrupted.
        if [ -e "$STUB_DIR/hold-turn" ]; then continue; fi
        printf '{"type":"result","subtype":"success","is_error":false,"result":"ok"}\\n'
      done
      exit 0
    fi
    # A memory job (naru task 1690): the summariser and both dream passes are
    # one synchronous \`claude -p --output-format json --json-schema\` call,
    # run inside a detached \`naru __job\`. Recorded per kind (the name ends
    # " summary" for the summariser), since a stop can run both at once: the
    # flags before the prompt, the schema, the prompt, the cwd and a call
    # counter. A \`hold-p\` file keeps the call running (so a gate can prove
    # \`live stop\`/\`handoff\` do not wait for it); the answer is the kind's
    # \`<kind>-out.json\`, and with none staged the call fails.
    NAME=""
    for ((i = 1; i < \$#; i++)); do
      if [ "\${!i}" = "--name" ]; then j=\$((i + 1)); NAME=\${!j}; fi
    done
    case "\$NAME" in *" summary") K=summary ;; live-recovery-*) K=recovery ;; *) K=dream ;; esac
    PROMPT=""
    for a in "\$@"; do PROMPT=\$a; done
    printf '%s\n' "\${@:1:\$# - 1}" > "$STUB_DIR/p-\$K-flags"
    for ((i = 1; i < \$#; i++)); do
      if [ "\${!i}" = "--json-schema" ]; then j=\$((i + 1)); printf '%s' "\${!j}" > "$STUB_DIR/p-\$K-schema"; fi
    done
    printf '%s' "\$PROMPT" > "$STUB_DIR/p-\$K-prompt"
    pwd > "$STUB_DIR/p-\$K-cwd"
    printf '%s\n' "\$(( \$(cat "$STUB_DIR/p-\$K-calls" 2>/dev/null || echo 0) + 1 ))" > "$STUB_DIR/p-\$K-calls"
    while [ -e "$STUB_DIR/hold-p" ]; do sleep 0.1; done
    # No answer staged: the call fails, so a job a section is not about
    # writes nothing (no stray summary rows, no edits) — only the jobs a
    # section stages an answer for have any effect.
    if [ ! -e "$STUB_DIR/\$K-out.json" ]; then echo "stub claude: no \$K-out.json staged" >&2; exit 1; fi
    OUT=\$(cat "$STUB_DIR/\$K-out.json")
    printf '{"type":"result","subtype":"success","is_error":false,"result":"","structured_output":%s}\n' "\$OUT"
    ;;
  --bg)
    # No live spawn comes here any more (naru task 1886); kept for the
    # \`claude --bg\` shape other gates' stubs share.
    printf '%s\n' "\$#" > "$STUB_DIR/last-argc"
    # The flags before the prompt, one per line: a name carrying shell syntax
    # must come back as exactly one line for the injection assertion to mean
    # anything.
    printf '%s\n' "\${@:1:6}" > "$STUB_DIR/last-flags"
    PROMPT=""
    for a in "\$@"; do PROMPT=\$a; done
    printf '%s' "\$PROMPT" > "$STUB_DIR/last-prompt"
    pwd > "$STUB_DIR/last-cwd"
    # A DISTINCT id per spawn (mesa task 1150): a handoff binds a successor to
    # the same session, and the assertions must be able to tell the two
    # apart. The first spawn is still \`deadbeef\`; the rest are \`deadbeef-<n>\`.
    N=\$(( \$(cat "$STUB_DIR/spawns" 2>/dev/null || echo 0) + 1 ))
    printf '%s\n' "\$N" > "$STUB_DIR/spawns"
    if [ "\$N" -eq 1 ]; then ID=deadbeef; else ID="deadbeef-\$N"; fi
    printf '%s\n' "\$ID" > "$STUB_DIR/last-id"
    echo "backgrounded · \$ID (idle — send a prompt to start)"
    ;;
  agents)
    # \`claude agents --json --all\`, for \`mesa live context\` (mesa task 1150):
    # one row naming the newest spawned job and a fixed session uuid, the two
    # keys \`agents::find_session_for_job\` reads. The uuid has no transcript
    # under the throwaway HOME, so the pulse answers null — what it answers
    # for any transcript it cannot read. A \`blocked-id\` file naming a job
    # makes that row a session stuck on a permission prompt, the shape
    # \`GET /api/live\`'s derived \`blocked\` reads (mesa task 1157); a
    # \`blocked-reason\` file beside it names the \`waitingFor\` instead, so a
    # test can present one of the four \`requires_action\` reasons that are
    # NOT a permission prompt (mesa task 1293).
    # A \`done-ids\` file listing the job makes its row \`state: "done"\`, the
    # shape \`agents::job_running\` reads as finished (mesa task 1155).
    # An \`extra-id\` file naming an older job lists it too, on the same
    # session uuid — the outgoing agent of a handoff, still alive while its
    # delegates run (mesa task 1359). Whole rows, as the \`working\` one below.
    ID=\$(cat "$STUB_DIR/agents-id" 2>/dev/null)
    EXTRA=\$(cat "$STUB_DIR/extra-id" 2>/dev/null)
    if [ -n "\$EXTRA" ] && [ "\$EXTRA" != "\$ID" ]; then
      printf '[{"id":"%s","sessionId":"00000000-0000-0000-0000-000000000000","state":"working","cwd":"/","kind":"background","startedAt":0},{"id":"%s","sessionId":"00000000-0000-0000-0000-000000000000","state":"working","cwd":"/","kind":"background","startedAt":0}]\n' "\$ID" "\$EXTRA"
    elif [ "\$ID" = "\$(cat "$STUB_DIR/blocked-id" 2>/dev/null)" ]; then
      REASON=\$(cat "$STUB_DIR/blocked-reason" 2>/dev/null)
      [ -n "\$REASON" ] || REASON="permission prompt"
      printf '[{"id":"%s","sessionId":"00000000-0000-0000-0000-000000000000","state":"blocked","waitingFor":"%s"}]\n' "\$ID" "\$REASON"
    elif grep -qx "\$ID" "$STUB_DIR/done-ids" 2>/dev/null; then
      printf '[{"id":"%s","sessionId":"00000000-0000-0000-0000-000000000000","state":"done"}]\n' "\$ID"
    else
      # \`cwd\`/\`kind\`/\`startedAt\` too: \`agents::list_all\` parses whole rows
      # (the delegate probe, mesa task 1359), where the lookups above read
      # only the keys they need.
      printf '[{"id":"%s","sessionId":"00000000-0000-0000-0000-000000000000","state":"working","cwd":"/","kind":"background","startedAt":0}]\n' "\$ID"
    fi
    ;;
  stop)
    # The other end of the receipt: ending a conversation stops the agent it
    # was started with. Records the argv so the assertions can read back WHICH
    # job was stopped; a \`stop-fail\` marker makes it the failure that must
    # still leave a cleanly ended session behind.
    printf '%s\n' "\$*" > "$STUB_DIR/last-stop"
    # Every stop, in order, for a command that stops two jobs (mesa task 1359).
    printf '%s\n' "\$*" >> "$STUB_DIR/stop-log"
    # An \`if\`, not \`[ … ] &&\`: as the case's last command the bare test
    # would make every ordinary stop exit 1 (mesa task 1155 caught it).
    if [ -e "$STUB_DIR/stop-fail" ]; then echo "No job matching" >&2; exit 1; fi
    ;;
  *) exit 2 ;;
esac
EOF
chmod +x "$STUB_DIR/claude"
export MESA_CLAUDE_BIN="$STUB_DIR/claude"

# ---- the live agent's runs (naru task 1886) ----
#
# A receipt `run:<job>` names a job directory under the throwaway HOME. The
# stub announces each run's argv/cwd/prompt asynchronously (the runner starts
# claude after `live start` returns), so `use_agent` waits for it and exposes
# those files as `last-*`, the names the assertions below read.
RUNS="$HOME/.naru/runs"
run_id() { printf '%s' "${1#run:}"; }
spawns() { { ls "$RUNS" 2>/dev/null || true; } | wc -l | tr -d ' '; }
run_marker() { [ -e "$RUNS/$(run_id "$1")/stop" ]; }
run_status() { jq -r .status "$RUNS/$(run_id "$1")/job.json"; }
run_session() { jq -r .session_id "$RUNS/$(run_id "$1")/job.json"; }
wait_run_stopped() { # <receipt> — the runner honoured the stop marker
  local _
  for _ in $(seq 1 150); do
    [ "$(run_status "$1")" = "stopped" ] && return 0
    sleep 0.1
  done
  fail "run $1 never reached status stopped (it is $(run_status "$1"))"
}
use_agent() { # <receipt>
  local id _
  [[ "$1" =~ ^run:[0-9a-f]{8}$ ]] || fail "not a run receipt: $1"
  id=$(run_id "$1")
  for _ in $(seq 1 100); do
    [ -e "$STUB_DIR/runs/$id/flags" ] && break
    sleep 0.1
  done
  [ -e "$STUB_DIR/runs/$id/flags" ] || fail "the stub claude never announced run $id (runner.log: $(cat "$RUNS/$id/runner.log" 2>/dev/null))"
  cp "$STUB_DIR/runs/$id/flags" "$STUB_DIR/last-flags"
  cp "$STUB_DIR/runs/$id/prompt" "$STUB_DIR/last-prompt"
  cp "$STUB_DIR/runs/$id/cwd" "$STUB_DIR/last-cwd"
  printf '%s\n' "$1" > "$STUB_DIR/last-id"
}
# The value after --name in the last announced argv.
agent_name() { awk 'p{print;exit} $0=="--name"{p=1}' "$STUB_DIR/last-flags"; }


# ---- stub loki (`live look` photographs the person's browser window) ----
#
# A stub, and it has to be one: a gate has no screen, no browser and no window
# server, and the half of `live look` that is mesa's — WHICH of the windows on
# offer the reported box picks — needs none of the three. It answers
# `-f json windows` from a file section 8 rewrites per case, writes a file
# wherever `--output` points for `screenshot`, and records every invocation so
# a check can assert that nothing was run at all.
cat > "$STUB_DIR/loki" <<EOF
#!/usr/bin/env bash
printf '%s\n' "\$*" > "$STUB_DIR/last-loki"
case "\$1" in
  -f) cat "$STUB_DIR/windows.json" ;;
  screenshot)
    OUT=""
    while [ \$# -gt 0 ]; do
      [ "\$1" = "--output" ] && OUT=\$2
      shift
    done
    printf '\x89PNG\r\n\x1a\n' > "\$OUT"
    ;;
  *) exit 2 ;;
esac
EOF
chmod +x "$STUB_DIR/loki"
export MESA_LOKI_BIN="$STUB_DIR/loki"


# ---- fixtures ----
#
# `--no-git` throughout: a scripted fixture repo would produce a root commit
# that collides with other gates' fixtures under the DB-unique root_commit
# binding (see scripts/cli-check.sh).
mkdir -p "$TMP/work"
PROJ=$("$MESA" project create "Live gate project" --no-git | jq -r .id)
# Read the folder back rather than assuming it: `project update --path` stores
# the CANONICAL path, and on macOS $TMPDIR lives under a /var -> /private/var
# symlink, so the stored value is what the spawn's cwd must equal.
WORKDIR=$("$MESA" project update "$PROJ" --path "$TMP/work" | jq -r .local_path)

# =====================================================================
# 1. The CLI with nobody talking to mesa
# =====================================================================

run 0 "$MESA" live status
[ "$STDOUT" = "null" ] || fail "live status with no session: expected null, got $STDOUT"
run 0 "$MESA" live show
[ "$STDOUT" = "null" ] || fail "live show (alias): expected null"
run 0 "$MESA" live get
[ "$STDOUT" = "null" ] || fail "live get (alias): expected null"
ok "live status/show/get with no session: null, exit 0 — an answer, not a failure"

for verb in stop turns listen look; do
  run 1 "$MESA" live "$verb"
  [ "$(jqe .error.code)" = "not_found" ] || fail "live $verb with no session: error.code"
  grep -q 'naru live start' <<<"$STDERR" ||
    fail "live $verb with no session: the message must name \`naru live start\`"
done
run 1 "$MESA" live say "into the void"
[ "$(jqe .error.code)" = "not_found" ] || fail "live say with no session: error.code"
run 1 "$MESA" live navigate '#/inbox'
[ "$(jqe .error.code)" = "not_found" ] || fail "live navigate with no session: error.code"
run 1 "$MESA" live sidebars collapse
[ "$(jqe .error.code)" = "not_found" ] || fail "live sidebars with no session: error.code"
ok "every other live verb with no session: exit 1 not_found, hinting at \`live start\`"

# ---- usage errors (exit 2), and the one --quiet exclusion ----

run 1 "$MESA" live turns
PLAIN=$STDERR
run 1 "$MESA" live turns --quiet
[ "$STDERR" = "$PLAIN" ] || fail "live turns --quiet: must fail exactly as without it (not a usage error)"
ok "live turns --quiet: accepted and ignored (mesa task 1513), output identical"

# `look` is the other command with no record to project: it prints a shot, not
# a stored object, so there is nothing for --quiet to drop.
LOOK_A=0; "$MESA" live look >/dev/null 2>&1 || LOOK_A=$?
LOOK_B=0; "$MESA" live look --quiet >/dev/null 2>&1 || LOOK_B=$?
[ "$LOOK_A" = "$LOOK_B" ] && [ "$LOOK_B" != 2 ] || fail "live look --quiet: must behave as without it ($LOOK_A vs $LOOK_B)"
ok "live look --quiet: accepted and ignored (mesa task 1513), same exit as without it"

run 2 "$MESA" live listen --wait not-a-number
[ "$(jqe .error.code)" = "usage" ] || fail "live listen --wait <junk>: error.code"
run 2 "$MESA" live start "Live gate project" --project "$PROJ"
[ "$(jqe .error.code)" = "usage" ] || fail "live start with both project forms: error.code"
run 2 "$MESA" live say
[ "$(jqe .error.code)" = "usage" ] || fail "live say with no text: error.code"
run 2 "$MESA" live navigate
[ "$(jqe .error.code)" = "usage" ] || fail "live navigate with no route: error.code"
run 2 "$MESA" live sidebars
[ "$(jqe .error.code)" = "usage" ] || fail "live sidebars with no state: error.code"
run 2 "$MESA" live sidebars sideways
[ "$(jqe .error.code)" = "usage" ] ||
  fail "live sidebars <not collapse|expand>: a closed vocabulary, refused by clap"
ok "usage errors are exit 2: bad --wait, both project forms, a missing required arg"

run 1 "$MESA" live ambient on
[ "$(jqe .error.code)" = "not_found" ] || fail "live ambient with no session: error.code"
run 2 "$MESA" live ambient
[ "$(jqe .error.code)" = "usage" ] || fail "live ambient with no state: error.code"
run 2 "$MESA" live ambient sideways
[ "$(jqe .error.code)" = "usage" ] ||
  fail "live ambient <not on|off>: a closed vocabulary, refused by clap"
ok "live ambient: not_found with no session, usage (exit 2) for a missing or unknown state"

# =====================================================================
# 2. The CLI happy path (start -> say -> navigate -> turns -> sidebars -> stop)
# =====================================================================
#
# `--no-agent` throughout this section: the loop is what is under test here,
# and the spawn has a section of its own below.

run 0 "$MESA" live start --no-agent
S1=$(jqs .id)
[ "$(jqs .status)" = "live" ] || fail "live start: status must be live"
[ "$(jqs .project_id)" = "null" ] || fail "live start: an unscoped session has no project"
[ "$(jqs .agent_id)" = "null" ] || fail "live start --no-agent: agent_id must stay null"
[ "$(jqs .route)" = "null" ] || fail "live start: route starts null"
[ "$(jqs .ended_at)" = "null" ] || fail "live start: ended_at starts null"
[ "$(jqs .started_at)" != "null" ] || fail "live start: started_at must be stamped"
ok "live start --no-agent: exit 0, a live session with no agent bound"

run 0 "$MESA" live status
[ "$(jqs .id)" = "$S1" ] || fail "live status: must be the session just started"
ok "live status during a conversation: the live session"

run 0 "$MESA" live say Three tasks are in progress right now.
SAY_ID=$(jqs .id)
[ "$(jqs .session_id)" = "$S1" ] || fail "live say: session_id"
[ "$(jqs .role)" = "naru" ] || fail "live say: role must be naru"
[ "$(jqs .text)" = "Three tasks are in progress right now." ] ||
  fail "live say: the trailing words are joined into the spoken text"
[ "$(jqs .action)" = "null" ] || fail "live say: a plain reply carries no action"
[ "$(jqs .target)" = "null" ] || fail "live say: a plain reply carries no target"
[ "$(jqs .played_at)" = "null" ] || fail "live say: played_at is the page's stamp, not the CLI's"
ok "live say: a mesa turn, unquoted words joined, no action"

run 0 "$MESA" live navigate '#/projects/3' --say "Opening that project."
NAV_ID=$(jqs .id)
[ "$(jqs .action)" = "navigate" ] || fail "live navigate: action"
[ "$(jqs .target)" = "#/projects/3" ] || fail "live navigate: target"
[ "$(jqs .text)" = "Opening that project." ] || fail "live navigate --say: spoken text"
run 0 "$MESA" live navigate '#/inbox'
PURE_NAV_ID=$(jqs .id)
[ "$(jqs .text)" = "" ] || fail "live navigate with no --say: a pure action turn says nothing"
[ "$(jqs .action)" = "navigate" ] || fail "live navigate with no --say: action"
ok "live navigate: a navigate turn with and without spoken text"

run 0 "$MESA" live turns
[ "$(jqs type)" = "array" ] || fail "live turns: bare array"
[ "$(jqs 'map(.id) | join(",")')" = "$SAY_ID,$NAV_ID,$PURE_NAV_ID" ] ||
  fail "live turns: oldest first, every turn"
run 0 "$MESA" live turns --after "$SAY_ID"
[ "$(jqs 'map(.id) | join(",")')" = "$NAV_ID,$PURE_NAV_ID" ] ||
  fail "live turns --after: an exclusive id cursor"
run 0 "$MESA" live turns --limit 1
[ "$(jqs length)" = "1" ] || fail "live turns --limit: must bound the page"
run 0 "$MESA" live turns --after "$PURE_NAV_ID"
[ "$(jqs length)" = "0" ] || fail "live turns past the end: an empty array, not an error"
ok "live turns: bare array oldest first, --after cursor, --limit, empty past the end"

# ---- the sidebar verbs (mesa task 859) ----
#
# The second page action: it changes what the person is *looking at*, like
# navigate, and like navigate it may narrate itself or move in silence. What it
# must never do is carry a route — that is the other verb.

run 0 "$MESA" live sidebars collapse --say "Making some room."
[ "$(jqs .action)" = "collapse-sidebars" ] || fail "live sidebars collapse: action"
[ "$(jqs .target)" = "null" ] || fail "live sidebars collapse: a sidebar turn carries no target"
[ "$(jqs .text)" = "Making some room." ] || fail "live sidebars --say: spoken text"
[ "$(jqs .role)" = "naru" ] || fail "live sidebars: role must be naru"
run 0 "$MESA" live sidebars expand
[ "$(jqs .action)" = "expand-sidebars" ] || fail "live sidebars expand: action"
[ "$(jqs .text)" = "" ] || fail "live sidebars with no --say: a pure action turn says nothing"
ok "live sidebars collapse|expand: a targetless action turn, with and without spoken text"

run 0 "$MESA" live sidebars collapse --quiet
[ "$(jqs 'has("text")')" = "false" ] || fail "live sidebars --quiet: text must be dropped"
[ "$(jqs .action)" = "collapse-sidebars" ] ||
  fail "live sidebars --quiet: the action is bounded, so it must survive"
ok "live sidebars --quiet: the same projection every live turn gets"

# ---- --quiet key sets (jq, never byte-for-byte) ----
#
# The same record read twice: `--quiet` writes the turn, then `live turns`
# reads that same row back in full, so a difference can only be the projection.

run 0 "$MESA" live say --quiet Working on it.
printf '%s' "$STDOUT" >"$TMP/turn-quiet.json"
QT_ID=$(jqs .id)
[ "$(jqs 'has("text")')" = "false" ] || fail "live say --quiet: text must be dropped"
[ "$(jqs .id)" = "$QT_ID" ] || fail "live say --quiet: id must survive"
run 0 "$MESA" live turns --after "$PURE_NAV_ID"
printf '%s' "$(jq ".[] | select(.id == $QT_ID)" <<<"$STDOUT")" >"$TMP/turn-full.json"
[ "$(jq -r .text "$TMP/turn-full.json")" = "Working on it." ] ||
  fail "live turns: the full record must still carry the spoken text"
jq -e --slurpfile q "$TMP/turn-quiet.json" 'del(.text) == $q[0]' "$TMP/turn-full.json" >/dev/null ||
  fail "live say --quiet: must be the full turn minus \`text\` and nothing else"
ok "live turn --quiet: the full record minus \`text\`, every other key present and equal"

run 0 "$MESA" live status --quiet
printf '%s' "$STDOUT" >"$TMP/session-quiet.json"
run 0 "$MESA" live status
printf '%s' "$STDOUT" >"$TMP/session-full.json"
jq -e --slurpfile q "$TMP/session-quiet.json" '. == $q[0]' "$TMP/session-full.json" >/dev/null ||
  fail "live status --quiet: a session has no unbounded field, so it passes through unchanged"
ok "live session --quiet: identical to the default output (nothing to drop)"

run 0 "$MESA" live listen --quiet --wait 0
[ "$STDOUT" = "null" ] || fail "live listen --quiet with nothing said: null"
ok "live listen --quiet: still null when there is nothing to hear"

# ---- stop, and what it leaves behind ----

run 0 "$MESA" live stop
[ "$(jqs .id)" = "$S1" ] || fail "live stop: must echo the session it ended"
[ "$(jqs .status)" = "ended" ] || fail "live stop: status must be ended"
ENDED_AT=$(jqs .ended_at)
[ "$ENDED_AT" != "null" ] || fail "live stop: ended_at must be stamped"
run 0 "$MESA" live status
[ "$STDOUT" = "null" ] || fail "live status after stop: nobody is talking, so null"
ok "live stop: the ended session with its ended_at stamp; status goes back to null"

# An ended session is not the current one, so every verb is `not_found` again —
# including a second stop. (`Store::end_live_session` is idempotent, but there
# has to BE a session to end.)
run 1 "$MESA" live stop
[ "$(jqe .error.code)" = "not_found" ] || fail "second live stop: error.code"
run 1 "$MESA" live say "after the end"
[ "$(jqe .error.code)" = "not_found" ] || fail "live say after stop: error.code"
ok "after stop: stop/say are not_found again — an ended session is not the current one"

# =====================================================================
# 3. Validation rules and the single-live-session conflict
# =====================================================================

run 0 "$MESA" live start --no-agent
S2=$(jqs .id)

run 1 "$MESA" live start --no-agent
[ "$(jqe .error.code)" = "conflict" ] || fail "second live start: error.code must be conflict"
grep -q "$S2" <<<"$STDERR" || fail "second live start: the message must name the live session"
run 0 "$MESA" live status
[ "$(jqs .id)" = "$S2" ] || fail "a refused start must leave the running session alone"
ok "live start while one is running: exit 1 conflict naming the live session"

# The route rule, shared by `navigate --target` and POST /api/live/route.
run 1 "$MESA" live navigate 'projects/3'
[ "$(jqe .error.code)" = "validation" ] || fail "navigate to a non-hash route: error.code"
run 1 "$MESA" live navigate '/projects/3'
[ "$(jqe .error.code)" = "validation" ] || fail "navigate to an absolute path: error.code"
run 1 "$MESA" live navigate '#projects'
[ "$(jqe .error.code)" = "validation" ] || fail "navigate to '#projects' (no slash): error.code"
run 1 "$MESA" live navigate ''
[ "$(jqe .error.code)" = "validation" ] || fail "navigate to an empty route: error.code"
run 1 "$MESA" live navigate "#/$(printf 'x%.0s' $(seq 1 210))"
[ "$(jqe .error.code)" = "validation" ] || fail "navigate to a 200+ char route: error.code"
run 0 "$MESA" live navigate "#/$(printf 'x%.0s' $(seq 1 197))"
[ "$(jqs .target)" = "#/$(printf 'x%.0s' $(seq 1 197))" ] ||
  fail "a 199-char route must be accepted (the bound is 200, inclusive)"
ok "route rule: must be a non-empty \`#/…\` under 200 chars, else validation"

# A mesa turn must say something or do something. `say ""` is the reachable
# shape of "neither": clap accepts the empty argument, `Store` refuses the turn.
run 1 "$MESA" live say ""
[ "$(jqe .error.code)" = "validation" ] || fail "live say \"\": error.code"
run 1 "$MESA" live say "   "
[ "$(jqe .error.code)" = "validation" ] ||
  fail "live say with only whitespace: text is trimmed, so this is validation too"
ok "a mesa turn with neither text nor an action: validation (a navigate turn is how you say nothing)"

# The spoken text is bounded — a runaway body would wedge the synthesiser.
LONG=$(printf 'x%.0s' $(seq 1 8193))
run 1 "$MESA" live say "$LONG"
[ "$(jqe .error.code)" = "validation" ] || fail "8193-char say: error.code"
grep -q '8192' <<<"$STDERR" || fail "the text bound must name itself in the message"
run 0 "$MESA" live say "$(printf 'x%.0s' $(seq 1 8192))"
[ "$(jqs '.text | length')" = "8192" ] || fail "an 8192-char say must be accepted (inclusive bound)"
ok "turn text is capped at 8192 chars: 8192 accepted, 8193 validation"

run 0 "$MESA" live stop >/dev/null

# An unknown project id is not_found (the CLI's shared resolver, task 3192)
# — and it must leave no session behind.
run 1 "$MESA" live start --project 999999 --no-agent
[ "$(jqe .error.code)" = "not_found" ] || fail "live start with an unknown project id: error.code"
run 1 "$MESA" live start --project "No such project" --no-agent
[ "$(jqe .error.code)" = "not_found" ] ||
  fail "live start with an unknown project NAME: the resolver's not_found"
run 0 "$MESA" live status
[ "$STDOUT" = "null" ] || fail "a refused start must not leave a session behind"
ok "live start: an unknown project id or name is not_found, neither starts a session"

# =====================================================================
# 4. The spawn: project resolution, the live-agent argv, and a failed spawn
# =====================================================================

# By NAME (the standard resolver: case-insensitive exact match).
run 0 "$MESA" live start "live gate project"
S3=$(jqs .id)
[ "$(jqs .project_id)" = "$PROJ" ] || fail "live start <name>: must resolve the project by name"
S3_AGENT=$(jqs .agent_id)
[[ "$S3_AGENT" =~ ^run:[0-9a-f]{8}$ ]] ||
  fail "live start: the spawn receipt is a run:<8 hex> job id (got $S3_AGENT)"
[ -d "$RUNS/$(run_id "$S3_AGENT")" ] || fail "live start: the receipt names no job directory"
use_agent "$S3_AGENT"
ok "live start <PROJECT>: resolves a project by name and binds the run:<job> spawn receipt"

# The argv the built-in `live-agent` template produces (naru task 1886):
#   claude -p --input-format stream-json --output-format stream-json --verbose
#     --agent naru-live --name {name} {session_flag} {session_id}
# The agent is named literally (mesa task 1068): the conversation runs as the
# `naru-live` agent definition, which is where its instructions live now.
EXPECTED_FLAGS="-p
--input-format
stream-json
--output-format
stream-json
--verbose
--agent
naru-live
--name
Live gate project: live $S3
--session-id"
[ "$(head -11 "$STUB_DIR/last-flags")" = "$EXPECTED_FLAGS" ] ||
  fail "live spawn argv: expected
$EXPECTED_FLAGS
got
$(cat "$STUB_DIR/last-flags")"
[ "$(sed -n 12p "$STUB_DIR/last-flags")" = "$(run_session "$S3_AGENT")" ] ||
  fail "live spawn: --session-id must be the run's session uuid"
[ "$(wc -l <"$STUB_DIR/last-flags" | tr -d ' ')" = "12" ] ||
  fail "live spawn: expected 12 arguments, got $(cat "$STUB_DIR/last-flags")"
! grep -qx -- '--bg' "$STUB_DIR/last-flags" || fail "live spawn: a --bg agent is retired (naru task 1886)"
# The prompt is the run's first stream-json user line on stdin, never an
# argument; since mesa task 1068 it carries the session line and nothing else
# — the loop travels as the agent definition.
jq -e '.type == "user" and .message.role == "user"' "$STUB_DIR/runs/$(run_id "$S3_AGENT")/first-line" >/dev/null ||
  fail "live spawn: the prompt must arrive as the first stream-json user line on stdin"
! grep -qF -- "Drive naru live session" "$STUB_DIR/last-flags" || fail "live spawn: the prompt must not ride in argv"
grep -q "Drive naru live session $S3" "$STUB_DIR/last-prompt" ||
  fail "live spawn: the prompt must be the session line naming the session it drives"
if grep -q 'You are the voice of Naru' "$STUB_DIR/last-prompt"; then
  fail "live spawn: the instruction block must NOT be injected into the prompt any more"
fi
if grep -q 'naru live listen' "$STUB_DIR/last-prompt"; then
  fail "live spawn: the loop belongs to the agent definition, not the prompt"
fi
[ "$(cat "$STUB_DIR/last-cwd")" = "$WORKDIR" ] ||
  fail "live spawn: must run in the project's local_path (got $(cat "$STUB_DIR/last-cwd"))"
ok "live spawn: the runner's live-agent argv (-p --input-format stream-json, --agent naru-live, no --bg), the session name, the session line on stdin, the project's folder"

# ---- the agent definition is seeded before the spawn (mesa task 1068) ----
#
# `claude --agent naru-live` errors on an agent Claude Code has never seen, and
# nothing auto-syncs the library, so the first start writes the definition to
# $HOME/.claude/agents/naru-live.md itself.
SEEDED="$HOME/.claude/agents/naru-live.md"
[ -f "$SEEDED" ] ||
  fail "live spawn: must seed the naru-live agent definition at $SEEDED"
grep -q 'naru live listen' "$SEEDED" ||
  fail "the seeded agent definition must carry the loop"
head -1 "$SEEDED" | grep -q -- '---' ||
  fail "the seeded agent definition must open with YAML frontmatter"
ok "live spawn: seeds the naru-live agent definition into \$HOME/.claude/agents"

# It never overwrites: after the first seed the file belongs to the library
# sync flow, where the user picks a winner between disk and mesa.
printf 'sentinel, hand-edited\n' > "$SEEDED"
run 0 "$MESA" live stop >/dev/null
run 0 "$MESA" live start "$PROJ"
[ "$(cat "$SEEDED")" = "sentinel, hand-edited" ] ||
  fail "live spawn: an existing agent definition must be left byte-identical"
ok "live spawn: never overwrites an existing naru-live agent definition"

# ---- stopping the conversation stops its agent ----
#
# The other half of the spawn: hanging up finishes the background session
# rather than leaving one idling per conversation. The run named by the
# receipt gets its stop marker (naru task 1886), and nothing else is stopped.
run 0 "$MESA" live status
STOP_AGENT=$(jqs .agent_id)
[[ "$STOP_AGENT" =~ ^run:[0-9a-f]{8}$ ]] || fail "live status: the session carries a run receipt (got $STOP_AGENT)"
! run_marker "$STOP_AGENT" || fail "a live run has no stop marker before the conversation ends"
run 0 "$MESA" live stop
[ "$(jqs .status)" = "ended" ] || fail "live stop: status must be ended"
run_marker "$STOP_AGENT" || fail "live stop: must write the run's stop marker"
wait_run_stopped "$STOP_AGENT"
run_marker "$S3_AGENT" || fail "the earlier conversation's run was stopped when it ended"
ok "live stop: ends the session AND stops the run it was started with — its stop marker, the job reaching stopped"

# Best-effort, both ways round: a session with no agent has nothing to stop,
# and a run stop that fails is a warning on stderr — never a nonzero exit,
# and never anything on stdout but the ended session.
RUNS_BEFORE=$(spawns)
run 0 "$MESA" live start --no-agent
run 0 "$MESA" live stop
[ "$(spawns)" = "$RUNS_BEFORE" ] || fail "a --no-agent session starts no run"
[ -z "$STDERR" ] || fail "live stop on a --no-agent session: nothing to warn about"

# A stop that fails: the run's job.json is unreadable for the moment, so
# stop_in cannot load the job.
run 0 "$MESA" live start
BROKEN_AGENT=$(jqs .agent_id)
cp "$RUNS/$(run_id "$BROKEN_AGENT")/job.json" "$TMP/job.json.bak"
printf 'not json' >"$RUNS/$(run_id "$BROKEN_AGENT")/job.json"
run 0 "$MESA" live stop
cp "$TMP/job.json.bak" "$RUNS/$(run_id "$BROKEN_AGENT")/job.json"
[ "$(jqs .status)" = "ended" ] ||
  fail "live stop with a failing run stop: the conversation is still ended"
grep -q 'could not stop its agent' <<<"$STDERR" ||
  fail "live stop with a failing run stop: the warning belongs on stderr"
run 0 "$MESA" live status
[ "$STDOUT" = "null" ] || fail "a failed agent stop must still leave no live session"
ok "live stop is best-effort: no agent is a no-op, a failing run stop warns on stderr and still exits 0"

# The folder every unbound agent runs in: `~/.naru/workspace`, created on
# demand (mesa task 1040). Physically resolved, because a throwaway $HOME may
# sit behind a symlink and the stub records `pwd` in the child.
workspace_path() { (cd "$HOME/.naru/workspace" && pwd -P); }

# By ID, and a project with no local_path: the folder degrades to the workspace
# rather than refusing to start (a conversation needs no checkout).
NOPATH=$("$MESA" project create "Live gate pathless" --no-git | jq -r .id)
run 0 "$MESA" live start --project "$NOPATH"
S4=$(jqs .id)
[ "$(jqs .project_id)" = "$NOPATH" ] || fail "live start --project <id>: project_id"
[ -d "$HOME/.naru/workspace" ] ||
  fail "live spawn with no local_path: must create ~/.naru/workspace on demand"
use_agent "$(jqs .agent_id)"
[ "$(cat "$STUB_DIR/last-cwd")" = "$(workspace_path)" ] ||
  fail "live spawn with no local_path: must fall back to ~/.naru/workspace (got $(cat "$STUB_DIR/last-cwd"))"
run 0 "$MESA" live stop >/dev/null
ok "live start --project <id>: resolves by id; a pathless project runs the agent in ~/.naru/workspace"

# An unscoped session names itself `naru live <id>` and also runs in the workspace.
run 0 "$MESA" live start
S5=$(jqs .id)
use_agent "$(jqs .agent_id)"
[ "$(agent_name)" = "naru live $S5" ] ||
  fail "an unscoped live session must be named 'naru live <id>' (got $(agent_name))"
run 0 "$MESA" live stop >/dev/null
ok "an unscoped live start: the session name is \`naru live <id>\`"

# Untrusted input: a project name is data. It reaches the spawn as ONE argv
# entry, so shell syntax inside it is a string, never something a shell parses.
HOSTILE_NAME='$(touch '"$TMP"'/pwned); rm -rf / #'
HOSTILE=$("$MESA" project create "$HOSTILE_NAME" --no-git | jq -r .id)
run 0 "$MESA" live start --project "$HOSTILE"
HS=$(jqs .id)
use_agent "$(jqs .agent_id)"
[ "$(agent_name)" = "$HOSTILE_NAME: live $HS" ] ||
  fail "a hostile project name must arrive verbatim as one argument (got $(agent_name))"
[ ! -e "$TMP/pwned" ] || fail "a hostile project name was evaluated by a shell"
run 0 "$MESA" live stop >/dev/null
ok "live spawn: a hostile project name is one argv entry, never syntax"

# A spawn that cannot start must END the session it just opened: a live session
# nothing is listening to can never answer, and would `conflict` every retry.
# What fails a run's start is the runner process itself (naru task 1886): a
# stub claude that exits at once is a run that ends `failed`, not a failed spawn.
MESA_SELF_BIN="$TMP/no-such-naru" run 1 "$MESA" live start
[ "$(jqe .error.code)" = "unavailable" ] ||
  fail "a failed spawn: error.code must be unavailable (something outside mesa)"
run 0 "$MESA" live status
[ "$STDOUT" = "null" ] || fail "a failed spawn must leave NO live session behind"
run 0 "$MESA" live start --no-agent
[ "$(jqs .status)" = "live" ] || fail "after a failed spawn, the obvious retry must work"
run 0 "$MESA" live stop >/dev/null
ok "a failed spawn: exit 1 unavailable, the session is ended again, the retry is not a conflict"

# =====================================================================
# 5. The API twin over a live `serve`
# =====================================================================

PORT=$(free_port)
BASE="http://127.0.0.1:$PORT"
"$MESA" serve --port "$PORT" >"$TMP/serve.log" 2>&1 &
SERVER_PID=$!
for _ in $(seq 1 50); do
  curl -sf "$BASE/api/projects" >/dev/null 2>&1 && break
  sleep 0.1
done
curl -sf "$BASE/api/projects" >/dev/null ||
  fail "server did not start (log: $(cat "$TMP/serve.log"))"

# raw <method> <path> [curl args...] — no implied headers, for the gate checks.
raw() {
  local method=$1 path=$2
  shift 2
  STATUS=$(curl -s -o "$TMP/body" -w '%{http_code}' -X "$method" "$@" "$BASE$path")
  BODY=$(cat "$TMP/body")
}

# api <expected-status> <method> <path> [json-body] — the well-formed client.
api() {
  local expected=$1 method=$2 path=$3 body=${4:-}
  local args=(-H 'Accept: application/json')
  case "$method" in
    POST | PUT | PATCH | DELETE)
      args+=(-H 'Content-Type: application/json' -d "${body:-{\}}")
      ;;
  esac
  raw "$method" "$path" "${args[@]}"
  [ "$STATUS" = "$expected" ] ||
    fail "expected HTTP $expected, got $STATUS: $method $path ($BODY)"
}

jqb() { jq -r "$1" <<<"$BODY"; }

# ---- the empty state ----
api 200 GET "/api/live"
[ "$(jqb .session)" = "null" ] || fail "GET /api/live idle: session must be null"
[ "$(jqb '.turns | length')" = "0" ] || fail "GET /api/live idle: turns must be []"
[ "$(jqb '.turns | type')" = "array" ] || fail "GET /api/live idle: turns must be an array"
ok "GET /api/live with nothing running: 200 {session:null, turns:[]} — an idle page is normal"

# Every write acts on THE current session, so with none they are not_found.
api 404 POST "/api/live/utterance" '{"text":"anyone there?"}'
[ "$(jqb .error.code)" = "not_found" ] || fail "utterance with no session: error.code"
grep -q 'POST /api/live' <<<"$BODY" || fail "utterance with no session: the hint must name the route"
api 404 POST "/api/live/route" '{"route":"#/inbox"}'
[ "$(jqb .error.code)" = "not_found" ] || fail "route with no session: error.code"
api 404 DELETE "/api/live"
[ "$(jqb .error.code)" = "not_found" ] || fail "DELETE with no session: error.code"
ok "the live writes with no session: 404 not_found naming POST /api/live"

# ---- start ----
api 422 POST "/api/live" '{"project_id":999999}'
[ "$(jqb .error.code)" = "validation" ] || fail "POST /api/live unknown project: error.code"
api 200 GET "/api/live"
[ "$(jqb .session)" = "null" ] || fail "a refused start must leave no session"
ok "POST /api/live with an unknown project_id: 422 validation, no session opened"

api 201 POST "/api/live" "{\"project_id\":$PROJ}"
AS=$(jqb .id)
[ "$(jqb .status)" = "live" ] || fail "POST /api/live: status"
[ "$(jqb .project_id)" = "$PROJ" ] || fail "POST /api/live: project_id"
API_AGENT=$(jqb .agent_id)
[[ "$API_AGENT" =~ ^run:[0-9a-f]{8}$ ]] || fail "POST /api/live: the spawn receipt must be a bound run:<job> id (got $API_AGENT)"
use_agent "$API_AGENT"
[ "$(sed -n 2p "$STUB_DIR/last-flags")" = "--input-format" ] && ! grep -qx -- '--bg' "$STUB_DIR/last-flags" ||
  fail "POST /api/live: the agent must be the runner's stream-json claude, not a --bg one"
[ "$(cat "$STUB_DIR/last-cwd")" = "$WORKDIR" ] ||
  fail "POST /api/live: the agent must be spawned in the project's folder"
[ "$(agent_name)" = "Live gate project: live $AS" ] ||
  fail "POST /api/live: the session name must be the CLI's (got $(agent_name))"
grep -q "session $AS" "$STUB_DIR/last-prompt" ||
  fail "POST /api/live: the same core::live prompt, naming this session"
ok "POST /api/live: 201, the session + spawn receipt, and the CLI's folder/name/prompt"

api 409 POST "/api/live" '{}'
[ "$(jqb .error.code)" = "conflict" ] || fail "second POST /api/live: error.code"
grep -q "$AS" <<<"$BODY" || fail "second POST /api/live: must name the live session"
ok "POST /api/live while one is running: 409 conflict naming it"

# The CLI sees the same session — one store, two surfaces.
run 0 "$MESA" live status
[ "$(jqs .id)" = "$AS" ] || fail "the CLI must see the session the API started"
ok "one live session across both surfaces: the CLI sees the API's session"

# ---- utterance ----
api 201 POST "/api/live/utterance" '{"text":"open the board please"}'
U1=$(jqb .id)
[ "$(jqb .role)" = "user" ] || fail "utterance: role must be user"
[ "$(jqb .session_id)" = "$AS" ] || fail "utterance: session_id"
[ "$(jqb .text)" = "open the board please" ] || fail "utterance: text"
[ "$(jqb .action)" = "null" ] || fail "utterance: a user turn carries no action"
[ "$(jqb .delivered_at)" = "null" ] || fail "utterance: undelivered until an agent listens"
ok "POST /api/live/utterance: 201, an undelivered user turn"

api 422 POST "/api/live/utterance" '{"text":""}'
[ "$(jqb .error.code)" = "validation" ] || fail "empty utterance: error.code"
api 422 POST "/api/live/utterance" '{"text":"   "}'
[ "$(jqb .error.code)" = "validation" ] || fail "whitespace utterance: error.code"
api 422 POST "/api/live/utterance" '{}'
[ "$(jqb .error.code)" = "validation" ] || fail "utterance with no text field: error.code"
LONGJSON=$(jq -n --arg t "$LONG" '{text:$t}')
api 422 POST "/api/live/utterance" "$LONGJSON"
[ "$(jqb .error.code)" = "validation" ] || fail "8193-char utterance: error.code"
ok "POST /api/live/utterance: empty/blank/missing/over-long text is 422 validation"

# ---- route ----
api 200 POST "/api/live/route" '{"route":"#/projects/7/files"}'
[ "$(jqb .route)" = "#/projects/7/files" ] || fail "POST /api/live/route: must record the route"
[ "$(jqb .id)" = "$AS" ] || fail "POST /api/live/route: answers the session"
api 422 POST "/api/live/route" '{"route":"/projects/7"}'
[ "$(jqb .error.code)" = "validation" ] || fail "a non-hash route: error.code"
api 422 POST "/api/live/route" '{"route":""}'
[ "$(jqb .error.code)" = "validation" ] || fail "an empty route: error.code"
api 200 GET "/api/live"
[ "$(jqb .session.route)" = "#/projects/7/files" ] ||
  fail "a refused route must leave the recorded one alone"
ok "POST /api/live/route: records a hash route, refuses anything else (422)"

# ---- context: what is open on that page (task 888) ----
#
# The route says which page; the context says what is in focus on it. They
# arrive in ONE body because they are one statement about one moment: a page
# that reports both cannot have them disagree about which page a focus is on.
CTX=$(jq -n '{route:"#/projects/7/files",
              context:{kind:"files", id:"src/core/store.rs",
                       label:"store.rs", detail:"line 42"}}')
api 200 POST "/api/live/route" "$CTX"
[ "$(jqb .route)" = "#/projects/7/files" ] || fail "route+context: must record the route"
[ "$(jqb .id)" = "$AS" ] || fail "route+context: still answers the session"
[ "$(jqb .context.kind)" = "files" ] || fail "route+context: must record the kind"
[ "$(jqb .context.id)" = "src/core/store.rs" ] || fail "route+context: must record the id"
[ "$(jqb .context.label)" = "store.rs" ] || fail "route+context: must record the label"
[ "$(jqb .context.detail)" = "line 42" ] || fail "route+context: must record the detail"
api 200 GET "/api/live"
[ "$(jqb '.session.context')" != "null" ] || fail "the context must survive the write"
ok "POST /api/live/route: records the page AND what is open on it"

# The agent never reads this over HTTP — it runs `mesa live status`, which
# opens its own Store against the same file. The two surfaces share `core` and
# must not disagree about what the person is looking at.
run 0 "$MESA" live status
[ "$(jqs .context.kind)" = "files" ] || fail "live status: the CLI must see the reported kind"
[ "$(jqs .context.id)" = "src/core/store.rs" ] || fail "live status: the CLI must see the id"
[ "$(jqs .context.label)" = "store.rs" ] || fail "live status: the CLI must see the label"
[ "$(jqs .context.detail)" = "line 42" ] || fail "live status: the CLI must see the detail"
ok "mesa live status: the CLI reads back the context the page reported over HTTP"

# The context key is THREE-way, and the three are genuinely different things
# to say (mesa task 1016). Omitting it is silence — "I have nothing to say
# about what is open" — and leaves the stored context exactly as it is, which
# is the only report a client with no notion of a focused file can ever make.
# The route itself is required, so it is always written either way.
api 200 POST "/api/live/route" '{"route":"#/inbox"}'
[ "$(jqb .context.kind)" = "files" ] ||
  fail "omitting the context must leave the stored one standing, not clear it"
[ "$(jqb .context.id)" = "src/core/store.rs" ] ||
  fail "omitting the context must leave every field of it standing"
[ "$(jqb .route)" = "#/inbox" ] || fail "…while the route is always written"

# An explicit null is the other half: the page stating that nothing is
# selected. That is what mesa's own page sends when its editor is empty, and
# it still clears.
api 200 POST "/api/live/route" '{"route":"#/inbox","context":null}'
[ "$(jqb .context)" = "null" ] || fail "an explicit null context must clear what was selected"

# …and a value replaces whatever was there.
api 200 POST "/api/live/route" "$CTX"
[ "$(jqb .context.kind)" = "files" ] || fail "re-reporting the context must record it again"
api 200 POST "/api/live/route" '{"route":"#/inbox","context":null}'
[ "$(jqb .context)" = "null" ] || fail "an explicit null context must clear it again"
ok "the context key is three-way: omitted keeps, null clears, a value replaces"

# "Nothing selected" is genuinely absent, never "". A page whose editor is
# empty reports its kind and no more, and the agent must not have to treat an
# empty string as a name.
api 200 POST "/api/live/route" \
  '{"route":"#/projects/7/files","context":{"kind":"files","id":"","label":"   ","detail":"\t"}}'
[ "$(jqb .context.kind)" = "files" ] || fail "a bare context still names its page"
[ "$(jqb .context.id)" = "null" ] || fail "a blank id must come back null, not \"\""
[ "$(jqb .context.label)" = "null" ] || fail "a whitespace label must come back null"
[ "$(jqb .context.detail)" = "null" ] || fail "a whitespace detail must come back null"
ok "blank/whitespace context fields fold to null: nothing selected is absent, not empty"

# Each free-text field is bounded for the reason the route is — a label is
# SPOKEN — and the bound is inclusive, exactly as the route's is.
F200=$(printf 'x%.0s' $(seq 1 200))
for FIELD in id label detail; do
  BODY200=$(jq -n --arg f "$FIELD" --arg v "$F200" \
    '{route:"#/projects/7/files", context:({kind:"files"} + {($f): $v})}')
  api 200 POST "/api/live/route" "$BODY200"
  [ "$(jqb ".context.$FIELD | length")" = "200" ] ||
    fail "a 200-char $FIELD must be accepted (the bound is 200, inclusive)"
  BODY201=$(jq -n --arg f "$FIELD" --arg v "x$F200" \
    '{route:"#/projects/7/files", context:({kind:"files"} + {($f): $v})}')
  api 422 POST "/api/live/route" "$BODY201"
  [ "$(jqb .error.code)" = "validation" ] || fail "a 201-char $FIELD: error.code"
  grep -q "$FIELD" <<<"$(jqb .error.message)" || fail "the message must name the field ($FIELD)"
done
ok "each context field is capped at 200 chars: 200 accepted, 201 validation naming the field"

# `kind` is a CLOSED vocabulary, and serde is the gate: a page mesa does not
# have never reaches the handler, and comes back as the same 422 `validation`
# an over-long field gets.
api 422 POST "/api/live/route" '{"route":"#/inbox","context":{"kind":"holodeck"}}'
[ "$(jqb .error.code)" = "validation" ] || fail "an unknown context kind: error.code"
api 422 POST "/api/live/route" '{"route":"#/inbox","context":{}}'
[ "$(jqb .error.code)" = "validation" ] || fail "a context with no kind: error.code"
# `custom` is a real project tab and deliberately NOT a context kind — a custom
# layout is several views at once and each publishes what it holds, so the tab
# is never the answer. Pinned here so nobody adds it back by reflex.
api 422 POST "/api/live/route" '{"route":"#/projects/7","context":{"kind":"custom"}}'
[ "$(jqb .error.code)" = "validation" ] || fail "the custom tab is not a context kind: error.code"
ok "an unknown page kind is 422 validation: the vocabulary is closed"

# A refused report leaves BOTH halves of the stored one alone — the route rule
# already promises that, and validating the context before either is written is
# what keeps the promise now that a report carries two things.
api 200 POST "/api/live/route" "$CTX"
api 422 POST "/api/live/route" \
  "$(jq -n --arg v "x$F200" '{route:"#/inbox", context:{kind:"inbox", label:$v}}')"
api 200 GET "/api/live"
[ "$(jqb .session.route)" = "#/projects/7/files" ] ||
  fail "a refused context must leave the recorded route alone"
[ "$(jqb .session.context.label)" = "store.rs" ] ||
  fail "a refused context must leave the recorded context alone"
ok "a refused context writes nothing: the stored route AND context are untouched"

# Every value of the vocabulary, because a vocabulary the gate does not
# exercise is a vocabulary that rots. These ARE the app's pages: seven project
# tabs plus the two global pages that have a focus. There is deliberately no
# `custom`: a custom layout is several views at once and each publishes what
# it holds, so the tab is never the answer (see `LiveContextKind`).
for KIND in board dashboard files git inbox scripts settings terminal workflows; do
  api 200 POST "/api/live/route" \
    "$(jq -n --arg k "$KIND" '{route:"#/projects/7", context:{kind:$k, label:"a thing"}}')"
  [ "$(jqb .context.kind)" = "$KIND" ] || fail "context kind $KIND must be accepted"
done
ok "all nine page kinds are accepted: board, dashboard, files, git, inbox, scripts, settings, terminal, workflows"

# ---- the page's poll: session + turns, and the ?after= cursor ----
"$MESA" live say "Opening the board." >/dev/null
"$MESA" live navigate '#/projects/3' --say "Here it is." >/dev/null
api 200 GET "/api/live"
[ "$(jqb .session.id)" = "$AS" ] || fail "GET /api/live: the session rides with the turns"
[ "$(jqb '.turns | map(.id) | length')" = "3" ] ||
  fail "GET /api/live: every turn so far (the utterance and both replies)"
LAST=$(jqb '.turns | last | .id')
SPEAK_TURN=$(jqb '.turns | map(select(.role == "naru" and .text != "")) | first | .id')
api 200 GET "/api/live?after=$U1"
[ "$(jqb '.turns | map(select(.id <= '"$U1"')) | length')" = "0" ] ||
  fail "GET /api/live?after=: the cursor is exclusive"
api 200 GET "/api/live?after=$LAST"
[ "$(jqb '.turns | length')" = "0" ] || fail "GET /api/live at the head: an empty turn list"
ok "GET /api/live: session + turns in one poll, ?after= as an exclusive cursor"

# ---- the played stamp ----
api 200 POST "/api/live/turns/$SPEAK_TURN/played"
FIRST_PLAYED=$(jqb .played_at)
[ "$FIRST_PLAYED" != "null" ] || fail "played: must stamp played_at"
sleep 1
api 200 POST "/api/live/turns/$SPEAK_TURN/played"
[ "$(jqb .played_at)" = "$FIRST_PLAYED" ] ||
  fail "played: a second stamp must not move the first (was $FIRST_PLAYED, now $(jqb .played_at))"
api 404 POST "/api/live/turns/999999/played"
[ "$(jqb .error.code)" = "not_found" ] || fail "played on an unknown turn: error.code"
ok "POST /api/live/turns/{id}/played: idempotent — stamped once, never moved, 404 on an unknown turn"

# =====================================================================
# 6. The loop: an utterance is handed out exactly once
# =====================================================================
#
# The page posts over HTTP; the agent pulls over the CLI, which opens its own
# Store beside the server's. `next_user_turn` is one UPDATE … RETURNING, so two
# listeners can never be handed the same utterance.

run 0 "$MESA" live listen --wait 5
[ "$(jqs .id)" = "$U1" ] || fail "live listen: must hand over the oldest undelivered utterance"
[ "$(jqs .role)" = "user" ] || fail "live listen: role"
[ "$(jqs .delivered_at)" != "null" ] || fail "live listen: the turn must come back stamped delivered"
ok "live listen: the API's utterance reaches the CLI, stamped delivered"

# The agent's half of the header band (task 894). Taking an utterance opens a
# working span on the session row, which is what the page's existing poll shows
# as "she is working on it" — and what tells it apart from never having heard.
api 200 GET "/api/live"
[ "$(jqb .session.working_since)" != "null" ] ||
  fail "live listen: taking an utterance must mark the session working"
# Saying something does not close it: an agent that says "one moment" and then
# does the job is working for the whole of it.
run 0 "$MESA" live say "One moment."
api 200 GET "/api/live"
[ "$(jqb .session.working_since)" != "null" ] ||
  fail "live say must not end the working span — the agent may still be working"
ok "live listen: taking an utterance marks the session working, and a reply does not clear it"

run 0 "$MESA" live listen --wait 1
[ "$STDOUT" = "null" ] || fail "live listen: a delivered utterance must never be handed out twice"
ok "live listen: never the same utterance twice (delivery is the stamp)"

# …and going back to the wait with nothing to hand out ends the span only for a
# legacy agent. This session was started over the API, so its agent is a
# `run:<job>` one, which is pushed its turns (naru task 2165): the empty poll
# says nothing about whether it is working and leaves the span open, and
# `close_live_working` ends it once the run is idle and the span is 2 s old
# (live-push-check.sh pins the push side, a store test the plain-agent clear).
api 200 GET "/api/live"
case "$(jqb .session.agent_id)" in
  run:*) ;;
  *) fail "section 6 expects the API-started session to carry a run:<job> agent" ;;
esac
[ "$(jqb .session.working_since)" != "null" ] ||
  fail "live listen with nothing to hand out must not end a run: agent's working span"
sleep 3
run 0 "$MESA" live listen --wait 1
api 200 GET "/api/live"
[ "$(jqb .session.working_since)" = "null" ] ||
  fail "live listen with nothing to hand out must end an idle run: agent's working span"
ok "live listen: an empty poll leaves a run: agent's span open until the run is idle, then clears it"

run 0 "$MESA" live listen --wait 1
[ "$STDOUT" = "null" ] || fail "live listen with nothing said: expected null"
[ "$CODE" = "0" ] || fail "live listen on timeout must exit 0 — a quiet minute is data"
ok "live listen on timeout: null, exit 0"

# ---- the view line (mesa task 1424) ----
#
# A user turn carries the page's one-line view of the browser at the moment it
# was submitted, and that line becomes the session's latest view. The route
# report carries it too, three-way like `context`, so a panel toggled between
# turns reaches `live status`. Bounded at LIVE_VIEW_MAX (300) chars.
VIEW='p7 claude-config · files · SKILL.md · chat open · agents closed · board 12 · nav collapsed'
api 201 POST "/api/live/utterance" "$(jq -n --arg v "$VIEW" '{text:"what is this file", view:$v}')"
UV=$(jqb .id)
[ "$(jqb .view)" = "$VIEW" ] || fail "utterance with view: must carry it (got $(jqb .view))"
run 0 "$MESA" live listen --wait 5
[ "$(jqs .id)" = "$UV" ] || fail "live listen: the view turn"
[ "$(jqs .view)" = "$VIEW" ] || fail "live listen: the turn must carry its view"
run 0 "$MESA" live status
[ "$(jqs .view)" = "$VIEW" ] || fail "live status: the latest view (got $(jqs .view))"
run 0 "$MESA" live status --quiet
[ "$(jqs .view)" = "$VIEW" ] || fail "live status --quiet keeps the bounded view"
api 201 POST "/api/live/utterance" '{"text":"no view here"}'
[ "$(jqb .view)" = "null" ] || fail "an utterance with no view carries null"
run 0 "$MESA" live listen --quiet --wait 5
jq -e 'has("view") and (has("text") | not)' <<<"$STDOUT" >/dev/null ||
  fail "live listen --quiet must keep view and drop text: $STDOUT"
run 0 "$MESA" live status
[ "$(jqs .view)" = "$VIEW" ] || fail "a turn without a view must leave the session's alone"
ok "a user turn carries its view to live listen (kept by --quiet), and live status shows the latest"

api 200 POST "/api/live/route" '{"route":"#/inbox","view":"inbox · chat closed"}'
[ "$(jqb .view)" = "inbox · chat closed" ] || fail "route report: a view replaces"
run 0 "$MESA" live status
[ "$(jqs .view)" = "inbox · chat closed" ] || fail "live status: the reported view"
api 200 POST "/api/live/route" '{"route":"#/inbox"}'
[ "$(jqb .view)" = "inbox · chat closed" ] || fail "route report: an omitted view leaves it"
LONGVIEW=$(printf 'x%.0s' $(seq 301))
api 422 POST "/api/live/route" "$(jq -n --arg v "$LONGVIEW" '{route:"#/live", view:$v}')"
[ "$(jqb .error.code)" = "validation" ] || fail "an over-long view on the route: error.code"
api 422 POST "/api/live/utterance" "$(jq -n --arg v "$LONGVIEW" '{text:"too much", view:$v}')"
[ "$(jqb .error.code)" = "validation" ] || fail "an over-long view on an utterance: error.code"
run 0 "$MESA" live listen --wait 1
[ "$STDOUT" = "null" ] || fail "a refused view must write no turn"
api 200 GET "/api/live"
[ "$(jqb .session.route)" = "#/inbox" ] || fail "a refused view must leave the route alone"
[ "$(jqb .session.view)" = "inbox · chat closed" ] || fail "a refused view must leave the view alone"
api 200 POST "/api/live/route" '{"route":"#/inbox","view":null}'
[ "$(jqb .view)" = "null" ] || fail "route report: an explicit null clears the view"
ok "the route report's view is three-way (omitted keeps, null clears, a value replaces), and one over 300 chars is 422 writing nothing"

# Two listeners, one utterance: exactly one of them may hear it.
"$MESA" live listen --wait 6 >"$TMP/listen-a.json" 2>/dev/null &
LA=$!
"$MESA" live listen --wait 6 >"$TMP/listen-b.json" 2>/dev/null &
LB=$!
sleep 1
api 201 POST "/api/live/utterance" '{"text":"exactly once"}'
RACE=$(jqb .id)
wait "$LA"; wait "$LB"
HEARD=$(cat "$TMP/listen-a.json" "$TMP/listen-b.json" | jq -s "map(select(.id == $RACE)) | length")
[ "$HEARD" = "1" ] ||
  fail "two concurrent listeners heard the utterance $HEARD times (must be exactly 1)"
ok "two concurrent listeners, one utterance: heard exactly once"

# A session ended from the web UI ends the wait early rather than leaving the
# agent listening to a finished conversation.
"$MESA" live listen --wait 60 >"$TMP/listen-end.json" 2>/dev/null &
LE=$!
sleep 1
! run_marker "$API_AGENT" || fail "DELETE /api/live: the run is not stopped before the delete"
api 200 DELETE "/api/live"
[ "$(jqb .status)" = "ended" ] || fail "DELETE /api/live: status must be ended"
wait "$LE"
[ "$(cat "$TMP/listen-end.json")" = "null" ] ||
  fail "live listen must return null when the session ends under it"
# The API twin of the CLI's stop: the same run, stopped the same way.
run_marker "$API_AGENT" || fail "DELETE /api/live: must write the stop marker of the run it spawned"
wait_run_stopped "$API_AGENT"
ok "DELETE /api/live: 200 the ended session, its agent stopped, and a waiting \`live listen\` returns null early"

api 404 DELETE "/api/live"
[ "$(jqb .error.code)" = "not_found" ] || fail "second DELETE /api/live: error.code"
api 200 GET "/api/live"
[ "$(jqb .session)" = "null" ] || fail "after DELETE: back to the idle state"
ok "DELETE /api/live twice: the second is 404 not_found, and the page is idle again"

# Best-effort there too: a run stop that fails must not turn hanging up
# into an error — the store write is what ended the conversation.
api 201 POST "/api/live" '{}'
FAIL_AGENT=$(jqb .agent_id)
cp "$RUNS/$(run_id "$FAIL_AGENT")/job.json" "$TMP/job.json.bak"
printf 'not json' >"$RUNS/$(run_id "$FAIL_AGENT")/job.json"
api 200 DELETE "/api/live"
cp "$TMP/job.json.bak" "$RUNS/$(run_id "$FAIL_AGENT")/job.json"
[ "$(jqb .status)" = "ended" ] ||
  fail "DELETE /api/live with a failing run stop: the conversation is still ended"
api 200 GET "/api/live"
[ "$(jqb .session)" = "null" ] || fail "a failed agent stop must still leave no live session"
ok "DELETE /api/live is best-effort: a failing run stop still answers the ended session"

# =====================================================================
# 7. GET /api/live/turns/{id}/speak — the speak route's shape
# =====================================================================
#
# The same route shape as the inbox's speak (api-check.sh section 5b): the
# only engine is the naru-audio daemon, which this gate does not run, so a
# permitted request is `unavailable`. What is its own here is the empty-text
# case — a mesa turn may carry an action instead of words, and asking to speak
# one is validation.

speak() { # speak <path> [curl args...] -> STATUS, $TMP/audio, $TMP/headers
  local path=$1
  shift
  STATUS=$(curl -s -o "$TMP/audio" -D "$TMP/headers" -w '%{http_code}' "$@" "$BASE$path")
}

# A fresh session whose turns carry a hostile body, so the injection assertion
# has something to read back.
api 201 POST "/api/live" '{}'
SS=$(jqb .id)
HOSTILE_TEXT='$(touch '"$TMP"'/spoken-pwned); rm -rf / # spoken'
SPOKEN=$("$MESA" live say "$HOSTILE_TEXT" | jq -r .id)
SILENT=$("$MESA" live navigate '#/inbox' | jq -r .id)

speak "/api/live/turns/$SPOKEN/speak"
[ "$STATUS" = "503" ] || fail "speak: with no daemon expected 503, got $STATUS ($(cat "$TMP/audio"))"
[ "$(jq -r .error.code <"$TMP/audio")" = "unavailable" ] ||
  fail "speak: no daemon must be code unavailable"
ok "GET /api/live/turns/{id}/speak: a permitted request with no naru-audio daemon is 503 unavailable (an outside-mesa dependency)"

# A pure navigate says nothing, and silence coming down an audio element is
# indistinguishable from a broken synthesiser. So it is validation, not a
# zero-length WAV — and no synthesis is attempted.
speak "/api/live/turns/$SILENT/speak"
[ "$STATUS" = "422" ] || fail "speak on a pure-navigate turn: expected 422, got $STATUS"
[ "$(jq -r .error.code <"$TMP/audio")" = "validation" ] ||
  fail "speak on a pure-navigate turn: error.code must be validation"
ok "speak on a turn with no text: 422 validation"

speak "/api/live/turns/999999/speak"
[ "$STATUS" = "404" ] || fail "speak on an unknown turn: expected 404, got $STATUS"
[ "$(jq -r .error.code <"$TMP/audio")" = "not_found" ] || fail "speak unknown turn: error.code"
ok "speak on an unknown turn: 404 not_found"

# =====================================================================
# 8. `mesa live look`: photographing the person's browser window (task 895)
# =====================================================================
#
# The stub loki above stands in for a screen. What is under test is mesa's
# half: the box the page reports travelling with the route, and which of the
# windows on offer that box picks.

# ---- a conversation no browser has joined ----
#
# Session SS was started over HTTP and has reported no window, which is every
# CLI-driven and every --no-agent conversation. mesa must say so itself rather
# than asking loki for a window at a box of nothing.
rm -f "$STUB_DIR/last-loki"
run 1 "$MESA" live look
[ "$(jqe .error.code)" = "unavailable" ] || fail "live look with no reported window: error.code"
grep -q 'press Listen' <<<"$STDERR" ||
  fail "live look with no reported window: the message must name the way to get one"
[ ! -e "$STUB_DIR/last-loki" ] ||
  fail "live look with no reported window must not run loki at all"
ok "live look on a session no browser has joined: exit 1 unavailable, and loki is never run"

# ---- the window box rides in the route report ----
#
# Not a route of its own: the box says which desktop window the route and the
# context are showing in, so all three are one statement from one poster.
LOOKBOX='{"x":118,"y":64,"width":1512,"height":982}'
api 200 POST "/api/live/route" "{\"route\":\"#/projects/7/files\",\"window\":$LOOKBOX}"
[ "$(jqb .window.x)" = "118" ] || fail "route+window: must record x"
[ "$(jqb .window.y)" = "64" ] || fail "route+window: must record y"
[ "$(jqb .window.width)" = "1512" ] || fail "route+window: must record width"
[ "$(jqb .window.height)" = "982" ] || fail "route+window: must record height"

# The agent reads it over its own Store, never over HTTP — the two surfaces
# share `core` and must not disagree about where the person's window is.
run 0 "$MESA" live status
[ "$(jqs .window.x)" = "118" ] || fail "live status: the CLI must see the reported x"
[ "$(jqs .window.width)" = "1512" ] || fail "live status: the CLI must see the reported width"
[ "$(jqs .window.height)" = "982" ] || fail "live status: the CLI must see the reported height"
ok "POST /api/live/route: the window box rides with the route and reaches \`mesa live status\`"

# The same three-way key as the context — and the box is the reason it had to
# become one, since `mesa live look` has nothing else to go on and no second
# client will ever put a box back once one is lost.
api 200 POST "/api/live/route" '{"route":"#/inbox"}'
[ "$(jqb .window.x)" = "118" ] ||
  fail "omitting the window must leave the stored box standing, not clear it"
[ "$(jqb .window.width)" = "1512" ] || fail "omitting the window must leave every field of it"
api 200 POST "/api/live/route" '{"route":"#/inbox","window":null}'
[ "$(jqb .window)" = "null" ] || fail "an explicit null window must clear the stored box"
ok "the window box is three-way too: omitted keeps the box, null clears it"

# An origin may be negative: a display to the LEFT of the primary one is where
# a great many people keep their browser.
api 200 POST "/api/live/route" \
  '{"route":"#/inbox","window":{"x":-1440,"y":-200,"width":1440,"height":900}}'
[ "$(jqb .window.x)" = "-1440" ] || fail "a negative origin must be accepted (a display to the left)"
ok "a negative window origin is legal: only the extents must be positive"

# …but a box no browser could be in is refused, and refused before anything is
# written, exactly as an over-long context field is.
api 200 POST "/api/live/route" "{\"route\":\"#/projects/7/files\",\"window\":$LOOKBOX}"
for BAD in '{"x":0,"y":0,"width":20001,"height":982}' \
           '{"x":0,"y":0,"width":0,"height":982}' \
           '{"x":0,"y":0,"width":1512,"height":-1}' \
           '{"x":-20001,"y":0,"width":1512,"height":982}' \
           '{"x":0,"y":20001,"width":1512,"height":982}'; do
  api 422 POST "/api/live/route" "{\"route\":\"#/inbox\",\"window\":$BAD}"
  [ "$(jqb .error.code)" = "validation" ] || fail "an impossible window box ($BAD): error.code"
done
api 200 GET "/api/live"
[ "$(jqb .session.route)" = "#/projects/7/files" ] ||
  fail "a refused window box must leave the recorded route alone"
[ "$(jqb .session.window.width)" = "1512" ] ||
  fail "a refused window box must leave the recorded box alone"
ok "an impossible window box is 422 validation and writes nothing (route AND box untouched)"

# ---- two clients, one conversation (mesa task 1016) ----
#
# The scenario the three-way key exists for. A desktop browser reports all
# three parts; the person then picks up their phone, whose page reports a route
# and nothing else — it has no focused file and no window box, and never will.
# Under the old complete-statement rule that report erased both for the rest of
# the session, so `mesa live look` could never find the window again. Now the
# last client that actually KNEW something still holds the answer, while the
# route is whoever reported most recently.
api 200 POST "/api/live/route" \
  "{\"route\":\"#/projects/7/files\",\"context\":{\"kind\":\"files\",\"id\":\"src/api.rs\",\"label\":\"api.rs\"},\"window\":$LOOKBOX}"
api 200 POST "/api/live/route" '{"route":"#/inbox"}'
[ "$(jqb .route)" = "#/inbox" ] || fail "two clients: the phone's route must be the recorded one"
[ "$(jqb .context.label)" = "api.rs" ] ||
  fail "two clients: the desktop's context must survive a phone that never had one"
[ "$(jqb .window.width)" = "1512" ] ||
  fail "two clients: the desktop's window box must survive a phone that has none"

# …and the agent reads the surviving box over its own Store, which is what
# `mesa live look` matches a real window against below.
run 0 "$MESA" live status
[ "$(jqs .window.x)" = "118" ] || fail "two clients: the CLI must still see the desktop's box"
[ "$(jqs .window.height)" = "982" ] || fail "two clients: the CLI must still see its height"
ok "two clients on one session: a route-only report keeps the context and box it cannot speak for"

# ---- the speaker claim (mesa task 1267) ----
#
# The other thing two clients on one conversation do: both speak it. Every
# page that has ever pressed Go live or Listen has audio, and `played_at` is
# stamped only once a turn has finished sounding — a record of what was said,
# never a claim on what is about to be — so each tab said every reply, half a
# beat apart. The session now names ONE speaker: claimed by a press, refreshed
# by that same browser's route report, and never movable by a passive one.
[ "$(jqb .speaker)" = "null" ] ||
  fail "speaker: an unclaimed conversation must read null (got $(jqb .speaker))"
api 200 POST "/api/live/speaker" '{"client":"tab-a"}'
[ "$(jqb .speaker)" = "tab-a" ] || fail "speaker: the claim must name the claiming client"
run 0 "$MESA" live status
[ "$(jqs .speaker)" = "tab-a" ] || fail "speaker: the CLI must read the same claim"

# The other tab, polling away with its own id in the report: the voice does
# not move. Then the speaker's own report, which is a refresh and keeps it.
api 200 POST "/api/live/route" '{"route":"#/inbox","client":"tab-b"}'
[ "$(jqb .speaker)" = "tab-a" ] ||
  fail "speaker: a passive route report must never take the claim"
api 200 POST "/api/live/route" '{"route":"#/inbox","client":"tab-a"}'
[ "$(jqb .speaker)" = "tab-a" ] || fail "speaker: the speaker's own report must keep its claim"

# A press on the second browser moves it outright — the person saying they
# want to hear the conversation there — and the page learns it on the poll it
# already makes rather than through anything new.
api 200 POST "/api/live/speaker" '{"client":"tab-b"}'
[ "$(jqb .speaker)" = "tab-b" ] || fail "speaker: a second client's press must move the claim"
api 200 GET "/api/live"
[ "$(jqb .session.speaker)" = "tab-b" ] ||
  fail "speaker: GET /api/live must carry the speaker on the 2s poll"

# Detach (naru task 2013): the holder leaving frees the voice at once and a
# passive report cannot re-pin it; another client's leave touches nothing; the
# session stays live. Re-claimed after so the checks below are unchanged.
api 204 POST "/api/live/leave" '{"client":"tab-a"}'
api 200 GET "/api/live"
[ "$(jqb .session.speaker)" = "tab-b" ] || fail "leave: a non-holder's leave must keep the claim"
api 204 POST "/api/live/leave" '{"client":"tab-b"}'
api 200 POST "/api/live/route" '{"route":"#/inbox","client":"tab-b"}'
api 200 GET "/api/live"
[ "$(jqb .session.speaker)" = "null" ] || fail "leave: the holder's leave must free the voice for good"
[ "$(jqb .session.status)" = "live" ] || fail "leave: Detach must never end the session"
api 200 POST "/api/live/speaker" '{"client":"tab-b"}'

# Bounded and non-empty like every other stored string, and a refusal writes
# nothing — the voice stays where the last good press put it.
api 422 POST "/api/live/speaker" '{"client":"   "}'
[ "$(jqb .error.code)" = "validation" ] || fail "speaker: an empty client id must be validation"
LONG_CLIENT=$(printf 'x%.0s' $(seq 1 65))
api 422 POST "/api/live/speaker" "{\"client\":\"$LONG_CLIENT\"}"
[ "$(jqb .error.code)" = "validation" ] || fail "speaker: an over-long client id must be validation"
api 200 GET "/api/live"
[ "$(jqb .session.speaker)" = "tab-b" ] || fail "speaker: a refused claim must write nothing"
# …and the route report it was riding on is unaffected: the box `live look`
# matches below is still the desktop's.
[ "$(jqb .session.window.width)" = "1512" ] ||
  fail "speaker: claiming the voice must not touch the reported window box"
ok "the speaker claim: a press names one client, a passive report refreshes but never steals, and GET /api/live carries it"

# Only the speaker posts (naru task 2095): two pages open on one conversation
# both heard one line, and both posted it. An utterance naming a client that
# does not hold the claim is now `conflict`, storing nothing; the holder's is
# stored; re-claiming reverses the two. A body with no client (the CLI, an
# older page) is never checked — every other utterance in this gate.
user_turns() { run 0 "$MESA" live turns --limit 500; jqs 'map(select(.role == "user")) | length'; }
api 200 POST "/api/live/speaker" '{"client":"tab-a"}'
BEFORE=$(user_turns)
api 201 POST "/api/live/utterance" '{"text":"one line, two pages","client":"tab-a"}'
api 409 POST "/api/live/utterance" '{"text":"one line, two pages","client":"tab-b"}'
[ "$(jqb .error.code)" = "conflict" ] || fail "two clients: a non-speaker's utterance must be conflict"
[ "$(( $(user_turns) - BEFORE ))" = "1" ] ||
  fail "two clients: one line from two pages must store exactly one user turn"
api 200 POST "/api/live/speaker" '{"client":"tab-b"}'
api 409 POST "/api/live/utterance" '{"text":"the other way","client":"tab-a"}'
[ "$(jqb .error.code)" = "conflict" ] || fail "two clients: the old speaker's utterance must be conflict after a re-claim"
api 201 POST "/api/live/utterance" '{"text":"the other way","client":"tab-b"}'
[ "$(( $(user_turns) - BEFORE ))" = "2" ] ||
  fail "two clients: after a re-claim the new speaker's line must store exactly one more turn"
ok "two clients (user_turns_per_line_two_clients = 1): only the speaker's utterance is stored, the other is 409 conflict, and a re-claim reverses them"

# A report mesa REFUSES writes nothing — the refresh included. Proving the
# refresh did not land needs a claim old enough to tell apart, and
# `datetime('now')` has one-second resolution, so the age is backdated in the
# db rather than waited out (`library-check.sh`'s own sqlite3 section, and its
# guard): an hour-old claim reads as unclaimed, an invalid route from its own
# client is 422 and leaves it that way, and the same report with a valid route
# revives it. This pins the ten-second expiry over HTTP too — a tab that was
# closed frees the conversation rather than leaving it mute.
if command -v sqlite3 >/dev/null; then
  api 200 POST "/api/live/speaker" '{"client":"tab-b"}'
  sqlite3 "$MESA_DB" \
    "UPDATE live_sessions SET speaker_seen_at = datetime('now','-1 hour') WHERE id = $SS;"
  api 200 GET "/api/live"
  [ "$(jqb .session.speaker)" = "null" ] ||
    fail "speaker: a claim nobody refreshed must read back as unclaimed"
  api 422 POST "/api/live/route" '{"route":"not-a-hash","client":"tab-b"}'
  [ "$(jqb .error.code)" = "validation" ] || fail "speaker: a bad route must be validation"
  api 200 GET "/api/live"
  [ "$(jqb .session.speaker)" = "null" ] ||
    fail "speaker: a refused route report must NOT refresh the claim it carried"
  [ "$(jqb .session.route)" = "#/inbox" ] ||
    fail "speaker: a refused route report must not move the route either"
  api 200 POST "/api/live/route" '{"route":"#/inbox","client":"tab-b"}'
  [ "$(jqb .speaker)" = "tab-b" ] ||
    fail "speaker: a good report from the speaker must revive its own claim"
  ok "the speaker claim: it expires unrefreshed, and a report mesa refuses writes nothing — the refresh included"
else
  echo "skip: sqlite3 is not installed — the stale-claim/refused-report case needs it"
fi

if [ "$(uname -s)" != "Darwin" ]; then
  # loki drives macOS's own window server, and mesa says so before it goes
  # looking for a binary that could never have worked here — "not installed"
  # would send someone off to install it.
  run 1 "$MESA" live look
  [ "$(jqe .error.code)" = "unavailable" ] || fail "live look off a Mac: error.code"
  grep -qi 'mac' <<<"$STDERR" || fail "live look off a Mac: the message must say loki is a Mac tool"
  ok "live look on a machine that is not a Mac: exit 1 unavailable, saying so"
else
  # ---- which window the box picks ----
  #
  # The list the stub answers with is the real situation this design exists
  # for: a khora-launched HEADLESS Chrome titled `mesa`, the person's own
  # window, and a menu bar. Only the size tells the first two apart, so a
  # title match would photograph the headless one. The person's frame is
  # deliberately fractional — the window server reports a float CGRect and the
  # page reports integers, and rounding is what makes those one statement.
  cat > "$STUB_DIR/windows.json" <<'JSON'
[{"window_id":40484,"pid":34872,"title":"mesa","bundle_id":"com.google.Chrome",
  "frame":{"x":0.0,"y":0.0,"width":1600.0,"height":1200.0},"is_on_screen":false},
 {"window_id":40041,"pid":501,"title":"mesa","bundle_id":"com.google.Chrome",
  "frame":{"x":118.4,"y":63.7,"width":1512.0,"height":981.5},"is_on_screen":true},
 {"window_id":38878,"pid":403,"title":"Finder","bundle_id":"com.apple.finder",
  "frame":{"x":0.0,"y":0.0,"width":1728.0,"height":38.0},"is_on_screen":true}]
JSON
  rm -f "$STUB_DIR/last-loki"
  run 0 "$MESA" live look
  SHOT=$(jqs .path)
  [ "$(jqs .window_id)" = "40041" ] ||
    fail "live look photographed window $(jqs .window_id): the box must pick the PERSON's window, not the headless mesa beside it"
  [ "$(jqs .width)" = "1512" ] || fail "live look: width must be the reported one"
  [ "$(jqs .height)" = "982" ] || fail "live look: height must be the reported one"
  [ -s "$SHOT" ] || fail "live look: no file at the path it printed ($SHOT)"
  case "$SHOT" in
    */naru-live-"$SS"-*.png) ;;
    *) fail "live look: the default path must be a temp file named for the session (got $SHOT)" ;;
  esac
  [ "$(cat "$STUB_DIR/last-loki")" = "screenshot --window 40041 --output $SHOT" ] ||
    fail "live look: the shot must be of the matched window (got $(cat "$STUB_DIR/last-loki"))"
  ok "live look: the reported box picks the person's window over a lookalike titled \`mesa\`, and a PNG lands at a temp path named for the session"

  run 0 "$MESA" live look --output "$TMP/screen.png"
  [ "$(jqs .path)" = "$TMP/screen.png" ] || fail "live look --output: must print the path it was given"
  [ -s "$TMP/screen.png" ] || fail "live look --output: no file written"
  ok "live look --output: the shot lands exactly where the caller asked"

  # Nothing at that box: the browser moved or closed since it reported. This
  # moment is wrong, not the conversation — so `unavailable`, and a message
  # naming the box rather than a nearest-match guess.
  cat > "$STUB_DIR/windows.json" <<'JSON'
[{"window_id":40484,"title":"mesa",
  "frame":{"x":0.0,"y":0.0,"width":1600.0,"height":1200.0}}]
JSON
  run 1 "$MESA" live look
  [ "$(jqe .error.code)" = "unavailable" ] || fail "live look with no window at the box: error.code"
  grep -q '1512×982' <<<"$STDERR" ||
    fail "live look with no window at the box: the message must name the box it looked for"
  ok "live look with nothing at the reported box: exit 1 unavailable, never a nearest guess"

  # Several maximized windows share one box exactly. loki lists front to back
  # and marks what is visible, so the frontmost on-screen one is picked: the
  # off-screen one listed first and the on-screen one behind it are skipped.
  cat > "$STUB_DIR/windows.json" <<'JSON'
[{"window_id":10,"title":"mesa","is_on_screen":false,"frame":{"x":118.0,"y":64.0,"width":1512.0,"height":982.0}},
 {"window_id":11,"title":"mesa","is_on_screen":true,"frame":{"x":118.0,"y":64.0,"width":1512.0,"height":982.0}},
 {"window_id":12,"title":"mesa","is_on_screen":true,"frame":{"x":118.0,"y":64.0,"width":1512.0,"height":982.0}}]
JSON
  run 0 "$MESA" live look
  [ "$(jqs .window_id)" = "11" ] ||
    fail "live look with stacked windows: must pick the frontmost on-screen one (11), got $(jqs .window_id)"
  ok "live look with several windows at one box: the frontmost on-screen one is photographed"

  # Tied and none on screen: nothing to tell them apart by, so both ids are
  # named and the person can fix it.
  cat > "$STUB_DIR/windows.json" <<'JSON'
[{"window_id":11,"title":"mesa","is_on_screen":false,"frame":{"x":118.0,"y":64.0,"width":1512.0,"height":982.0}},
 {"window_id":12,"title":"mesa","is_on_screen":false,"frame":{"x":118.0,"y":64.0,"width":1512.0,"height":982.0}}]
JSON
  run 1 "$MESA" live look
  [ "$(jqe .error.code)" = "conflict" ] || fail "live look with two off-screen windows at one box: error.code"
  grep -q '11' <<<"$STDERR" && grep -q '12' <<<"$STDERR" ||
    fail "live look with two windows at one box: the message must name both ids"
  ok "live look with several off-screen windows at one box: exit 1 conflict naming both — never a coin toss"
fi

# There is deliberately no HTTP route for any of this: capturing the person's
# screen must not be reachable over a socket that `--lan` opens to the network.
raw POST "/api/live/look" -H 'Content-Type: application/json' -d '{}'
[ "$STATUS" = "404" ] || fail "POST /api/live/look must not be a route: expected 404, got $STATUS"
[ "$(jqb .error.code)" = "not_found" ] || fail "POST /api/live/look: error.code must be not_found"
raw GET "/api/live/look"
jq -e 'type == "object" and has("path")' <<<"$BODY" >/dev/null 2>&1 &&
  fail "GET /api/live/look answered a screenshot — this must not be reachable over HTTP"
ok "there is no /api/live/look route: the screen is reachable only from the CLI"

# =====================================================================
# 9. The security boundary in default mode
# =====================================================================

# ---- Host-header allowlist (DNS-rebinding defense) ----
raw GET "/api/live" -H "Host: evil.example"
[ "$STATUS" = "403" ] || fail "bogus Host on GET /api/live: expected 403, got $STATUS"
[ "$(jqb .error.code)" = "validation" ] || fail "bogus Host: error.code"
raw POST "/api/live/utterance" -H "Host: evil.example" -H 'Content-Type: application/json' \
  -d '{"text":"must not be recorded"}'
[ "$STATUS" = "403" ] ||
  fail "bogus Host on a well-formed utterance: expected 403, got $STATUS"
raw GET "/api/live" -H "Host: localhost:$PORT"
[ "$STATUS" = "200" ] || fail "Host localhost:$PORT: expected 200, got $STATUS"
raw GET "/api/live" -H "Host: 127.0.0.1:$PORT"
[ "$STATUS" = "200" ] || fail "Host 127.0.0.1:$PORT: expected 200, got $STATUS"
raw GET "/api/live" -H "Host: localhost:1"
[ "$STATUS" = "403" ] || fail "Host on the wrong port: expected 403, got $STATUS"
ok "Host allowlist: a foreign Host is 403 on read and write; both allowlisted spellings pass"

# ---- Content-Type gate (cross-site form posts), on every live write ----
#
# /api/live/transcribe rides in this same loop in default mode ONLY: under
# --lan the route does not exist at all (section 12), so the loop's "must be
# 415" expectation would not hold there.
for p in "/api/live" "/api/live/utterance" "/api/live/route" "/api/live/turns/$SPOKEN/played" \
         "/api/live/speaker" "/api/live/transcribe"; do
  raw POST "$p"
  [ "$STATUS" = "415" ] || fail "POST $p without Content-Type: expected 415, got $STATUS"
  [ "$(jqb .error.code)" = "validation" ] || fail "POST $p no Content-Type: error.code"
  raw POST "$p" -d 'text=form+post'
  [ "$STATUS" = "415" ] || fail "form-encoded POST $p: expected 415, got $STATUS"
done
raw DELETE "/api/live" -d 'x=1'
[ "$STATUS" = "415" ] || fail "DELETE /api/live without JSON Content-Type: expected 415, got $STATUS"
raw GET "/api/live"
[ "$STATUS" = "200" ] || fail "GET /api/live is exempt from the Content-Type gate"
ok "Content-Type gate: every live mutation (POST ×6, DELETE) is 415 without JSON; GET is exempt"

# ---- the agent gate on the three routes that carry it ----
#
# `POST`/`DELETE /api/live` spawn and hang up on a background agent, and the
# speak route pins a core for as long as the audio is — all three carry
# `require_agent_access`, stronger than the writes beside them. The contrast is
# the point, so the plain-guard neighbours are probed with the SAME header.
origin_status() { # origin_status <method> <path> <origin> [json-body]
  local method=$1 path=$2 origin=$3 body=${4:-}
  local args=(-s -o /dev/null -w '%{http_code}' -X "$method" -H "Origin: $origin")
  [ -n "$body" ] && args+=(-H 'Content-Type: application/json' -d "$body")
  curl "${args[@]}" "$BASE$path"
}
[ "$(origin_status POST "/api/live" 'https://evil.example' '{}')" = "403" ] ||
  fail "POST /api/live with a foreign Origin must be 403"
[ "$(origin_status DELETE "/api/live" 'https://evil.example' '{}')" = "403" ] ||
  fail "DELETE /api/live with a foreign Origin must be 403"
speak "/api/live/turns/$SPOKEN/speak" -H 'Origin: http://evil.example'
[ "$STATUS" = "403" ] || fail "speak with a foreign Origin must be 403, got $STATUS"
# The speaker claim (mesa task 1267) carries the same gate: deciding which
# machine in the house starts talking is the agent routes' posture, not a task
# edit's — so a foreign Origin is refused here too.
[ "$(origin_status POST "/api/live/speaker" 'https://evil.example' '{"client":"tab-evil"}')" = "403" ] ||
  fail "POST /api/live/speaker with a foreign Origin must be 403"
# …while the plain-guard neighbours are served with that same Origin.
[ "$(origin_status GET "/api/live" 'https://evil.example')" = "200" ] ||
  fail "GET /api/live must stay on the plain guard (foreign Origin)"
[ "$(origin_status POST "/api/live/utterance" 'https://evil.example' '{"text":"plain guard"}')" = "201" ] ||
  fail "POST /api/live/utterance must stay on the plain guard (foreign Origin)"
[ "$(origin_status POST "/api/live/route" 'https://evil.example' '{"route":"#/live"}')" = "200" ] ||
  fail "POST /api/live/route must stay on the plain guard (foreign Origin)"
[ "$(origin_status POST "/api/live/turns/$SPOKEN/played" 'https://evil.example' '{}')" = "200" ] ||
  fail "POST /api/live/turns/{id}/played must stay on the plain guard (foreign Origin)"
[ "$(origin_status POST "/api/live" 'http://localhost:7770' '{}')" = "409" ] ||
  fail "POST /api/live from a local Origin must reach the handler (409: one is live)"
[ "$(origin_status POST "/api/live/speaker" 'http://localhost:7770' '{"client":"tab-b"}')" = "200" ] ||
  fail "POST /api/live/speaker from a local Origin must reach the handler"
api 200 GET "/api/live"
[ "$(jqb .session.speaker)" = "tab-b" ] ||
  fail "the refused foreign-Origin claim must not have taken the voice"
ok "agent gate: start/stop/speak/speaker refuse a foreign Origin; the plain-guard live writes do not"

# The speak route's second half: a cross-site <audio> subresource sends NO
# Origin, so `Sec-Fetch-Site` is what refuses it — exactly as the inbox's.
speak "/api/live/turns/$SPOKEN/speak" -H 'Sec-Fetch-Site: cross-site' -H 'Sec-Fetch-Dest: audio'
[ "$STATUS" = "403" ] || fail "speak: a cross-site subresource must be 403, got $STATUS"
[ "$(jq -r .error.code <"$TMP/audio")" = "validation" ] ||
  fail "speak: the cross-site refusal must be code validation"
speak "/api/live/turns/$SPOKEN/speak" -H 'Sec-Fetch-Site: same-origin' -H 'Sec-Fetch-Dest: audio'
[ "$STATUS" = "503" ] || fail "speak: our own page's <audio> must reach the handler, got $STATUS"
speak "/api/live/turns/$SPOKEN/speak" -H 'Sec-Fetch-Site: none'
[ "$STATUS" = "503" ] || fail "speak: a typed-in URL must reach the handler, got $STATUS"
ok "speak: Sec-Fetch-Site closes the no-Origin subresource hole (cross-site 403, same-origin/none reach the handler)"

kill "$SERVER_PID" 2>/dev/null || true
wait "$SERVER_PID" 2>/dev/null || true
SERVER_PID=

# =====================================================================
# 10. LAN mode: Host allowlist off, Content-Type gate still on
# =====================================================================
#
# `--lan` flips the bind address and the Host policy together — two halves of
# one opt-in posture (CLAUDE.md). What it must NOT do is relax the Content-Type
# gate, or let the agent-gated live routes off their stronger gate.

LAN_PORT=$(free_port)
LAN_BASE="http://127.0.0.1:$LAN_PORT"
"$MESA" serve --lan --port "$LAN_PORT" >"$TMP/lan.log" 2>&1 &
LAN_PID=$!
for _ in $(seq 1 50); do
  curl -sf "$LAN_BASE/api/live" >/dev/null 2>&1 && break
  sleep 0.1
done
curl -sf "$LAN_BASE/api/live" >/dev/null ||
  fail "LAN server did not start (log: $(cat "$TMP/lan.log"))"

BASE=$LAN_BASE

raw GET "/api/live" -H "Host: evil.example"
[ "$STATUS" = "200" ] || fail "--lan: a foreign Host must be allowed on the read, got $STATUS"
[ "$(jqb .session.id)" = "$SS" ] || fail "--lan: the same session is served"
ok "--lan: the Host allowlist is skipped on the ordinary live read (opt-in LAN trust)"

raw POST "/api/live/utterance" -H "Host: evil.example" -d 'text=form+post'
[ "$STATUS" = "415" ] || fail "--lan: a form-encoded utterance must still be 415, got $STATUS"
[ "$(jqb .error.code)" = "validation" ] || fail "--lan 415: error.code"
raw POST "/api/live/route" -H "Host: evil.example" -d 'route=%23/live'
[ "$STATUS" = "415" ] || fail "--lan: a form-encoded route post must still be 415, got $STATUS"
ok "--lan: the Content-Type gate still rejects a form-encoded live write (415)"

raw POST "/api/live/utterance" -H "Host: evil.example" -H 'Content-Type: application/json' \
  -d '{"text":"dictated from the LAN"}'
[ "$STATUS" = "201" ] || fail "--lan: a JSON utterance from any Host must work, got $STATUS ($BODY)"
ok "--lan: a JSON live write from any Host is accepted"

raw PUT "/api/live/boards/1/ink-state" -H "Host: evil.example" -d 'x=1'
[ "$STATUS" = "415" ] || fail "--lan: a form-encoded ink-state PUT must still be 415, got $STATUS"
raw PUT "/api/live/boards/1/ink-state" -H "Host: evil.example" -H 'Content-Type: application/json' -d '{}'
[ "$STATUS" != "415" ] && [ "$STATUS" != "403" ] ||
  fail "--lan: a JSON ink-state PUT from any Host must reach the handler, got $STATUS"
ok "--lan: the ink-state route skips the Host allowlist and keeps the Content-Type gate"

# The agent-gated routes do NOT follow the Host allowlist off: under --lan a
# DNS-name Host is still refused while the IP-literal Host a real LAN browser
# sends is served — the pairing that must not drift apart.
lan_status() { # lan_status <method> <path> <host> [json-body]
  local method=$1 path=$2 host=$3 body=${4:-}
  local args=(-s -o /dev/null -w '%{http_code}' -X "$method" -H "Host: $host")
  [ -n "$body" ] && args+=(-H 'Content-Type: application/json' -d "$body")
  curl "${args[@]}" "$LAN_BASE$path"
}
[ "$(lan_status POST "/api/live" 'evil.example' '{}')" = "403" ] ||
  fail "--lan: POST /api/live must still refuse a DNS-name Host (rebinding defense)"
[ "$(lan_status POST "/api/live" "evil.example:$LAN_PORT" '{}')" = "403" ] ||
  fail "--lan: POST /api/live must refuse a DNS-name Host even on our port"
[ "$(lan_status DELETE "/api/live" 'evil.example' '{}')" = "403" ] ||
  fail "--lan: DELETE /api/live must still refuse a DNS-name Host"
speak "/api/live/turns/$SPOKEN/speak" -H "Host: evil.example"
[ "$STATUS" = "403" ] || fail "--lan speak: a DNS-name Host must still be 403, got $STATUS"
speak "/api/live/turns/$SPOKEN/speak" -H "Host: 127.0.0.1:$LAN_PORT"
[ "$STATUS" = "503" ] || fail "--lan speak: a local Host must reach the handler (503 unavailable), got $STATUS"
speak "/api/live/turns/$SPOKEN/speak" -H "Host: 192.0.2.7:$LAN_PORT"
[ "$STATUS" = "503" ] || fail "--lan speak: an IP-literal Host must reach the handler, got $STATUS"
speak "/api/live/turns/$SPOKEN/speak" -H "Host: 192.0.2.7:999"
[ "$STATUS" = "403" ] || fail "--lan speak: an IP Host on a foreign port must be 403, got $STATUS"
# The speaker claim relaxes rather than refusing under --lan, like every other
# route on this gate: a page this server handed a phone may ask to hear the
# conversation there, while the rebinding defense stays shut.
[ "$(lan_status POST "/api/live/speaker" 'evil.example' '{"client":"tab-evil"}')" = "403" ] ||
  fail "--lan: POST /api/live/speaker must still refuse a DNS-name Host"
[ "$(lan_status POST "/api/live/speaker" "127.0.0.1:$LAN_PORT" '{"client":"the-phone"}')" = "200" ] ||
  fail "--lan: POST /api/live/speaker from a local Host must reach the handler"
raw GET "/api/live" -H "Host: 127.0.0.1:$LAN_PORT"
[ "$(jqb .session.speaker)" = "the-phone" ] ||
  fail "--lan: the claim a LAN page made must be the one the poll carries"
# Still 409 rather than 403 for a local Host: the gate passed and the handler
# refused, which is what proves the 403s above were the gate and not the store.
[ "$(lan_status POST "/api/live" "127.0.0.1:$LAN_PORT" '{}')" = "409" ] ||
  fail "--lan: POST /api/live from a local Host must reach the handler"
ok "--lan: start/stop/speak/speaker keep the agent gate (DNS Host 403, local/IP-literal Host through to the handler)"

[ "$(lan_status DELETE "/api/live" "127.0.0.1:$LAN_PORT" '{}')" = "200" ] ||
  fail "--lan: DELETE /api/live from a local Host must end the session"
ok "--lan: the conversation can still be ended from a local client"

kill "$LAN_PID" 2>/dev/null || true
wait "$LAN_PID" 2>/dev/null || true
LAN_PID=

# =====================================================================
# 11. Session memory (mesa task 921): `mesa live summary` + the live-summary
#     spawn on `live stop`
# =====================================================================

SUMMARY_MAX=$(grep -Eo 'pub const LIVE_SUMMARY_MAX: usize = [0-9]+' src/core/store.rs |
  grep -Eo '[0-9]+$')
[ -n "$SUMMARY_MAX" ] || fail "could not read LIVE_SUMMARY_MAX from src/core/store.rs"

# ---- the CLI round-trip ----

run 0 "$MESA" live start --no-agent
SUM1=$(jqs .id)
run 0 "$MESA" live say "Talked about the roadmap."
run 0 "$MESA" live stop
[ "$(jqs .id)" = "$SUM1" ] || fail "session memory setup: stop must echo $SUM1"

run 0 "$MESA" live summary set "$SUM1" Discussed the roadmap and opened task 42.
[ "$(jqs .session_id)" = "$SUM1" ] || fail "live summary set: session_id"
[ "$(jqs .body)" = "Discussed the roadmap and opened task 42." ] ||
  fail "live summary set: trailing words are joined into the body"
[ "$(jqs .updated_at)" = "$(jqs .created_at)" ] ||
  fail "live summary set: a fresh row's updated_at must equal its created_at"
ok "live summary set: upserts a fresh row, trailing words joined into the body"

run 0 "$MESA" live summary show "$SUM1"
[ "$(jqs .session_id)" = "$SUM1" ] || fail "live summary show: session_id"
[ "$(jqs .body)" = "Discussed the roadmap and opened task 42." ] || fail "live summary show: body"
ok "live summary show: the stored record"

run 0 "$MESA" live summary list
[ "$(jqs type)" = "array" ] || fail "live summary list: bare array"
[ "$(jqs '.[0].session_id')" = "$SUM1" ] ||
  fail "live summary list: newest first, must include the row just set"
ok "live summary list: a bare array, newest first"

# ---- the --quiet contract ----

run 0 "$MESA" live summary set --quiet "$SUM1" Second summary, replacing the first.
printf '%s' "$STDOUT" >"$TMP/summary-quiet.json"
[ "$(jqs 'has("body")')" = "false" ] || fail "live summary set --quiet: body must be dropped"
[ "$(jqs .session_id)" = "$SUM1" ] || fail "live summary set --quiet: session_id must survive"
run 0 "$MESA" live summary show "$SUM1"
printf '%s' "$STDOUT" >"$TMP/summary-full.json"
[ "$(jqs .body)" = "Second summary, replacing the first." ] ||
  fail "live summary set --quiet: must still have written the full record"
jq -e --slurpfile q "$TMP/summary-quiet.json" 'del(.body) == $q[0]' "$TMP/summary-full.json" >/dev/null ||
  fail "live summary set --quiet: must be the full record minus \`body\` and nothing else"
ok "live summary set --quiet: the full record minus \`body\`, every other key present and equal"

run 0 "$MESA" live summary show "$SUM1" --quiet
[ "$(jqs 'has("body")')" = "false" ] || fail "live summary show --quiet: body must be dropped"
[ "$(jqs .session_id)" = "$SUM1" ] || fail "live summary show --quiet: session_id must survive"
ok "live summary show --quiet: the same projection as set"

PLAIN=$("$MESA" live summary list)
run 0 "$MESA" live summary list --quiet
[ "$STDOUT" = "$PLAIN" ] || fail "live summary list --quiet: output must equal the plain one"
ok "live summary list --quiet: accepted and ignored (mesa task 1513)"

# `--quiet` typed AFTER the id/text is spoken into the body, never parsed as
# the flag — the exact trap `live say` sets, since everything after the id
# that is not a LEADING flag is swallowed as the summary text.
run 0 "$MESA" live summary set "$SUM1" A note that mentions --quiet in passing.
[ "$(jqs .body)" = "A note that mentions --quiet in passing." ] ||
  fail "live summary set: --quiet typed after the text must land in the body, not be parsed as the flag"
ok "live summary set: --quiet after the text is spoken into the body, exactly like \`live say\`"

# ---- validation and errors ----

run 1 "$MESA" live summary set "$SUM1" ""
[ "$(jqe .error.code)" = "validation" ] || fail "live summary set with an empty body: error.code"
run 1 "$MESA" live summary set "$SUM1" "   "
[ "$(jqe .error.code)" = "validation" ] ||
  fail "live summary set with a whitespace-only body: trimmed, so this is validation too"
ok "live summary set: an empty or whitespace-only body is validation"

LONG_SUMMARY=$(printf 'x%.0s' $(seq 1 $((SUMMARY_MAX + 1))))
run 1 "$MESA" live summary set "$SUM1" "$LONG_SUMMARY"
[ "$(jqe .error.code)" = "validation" ] || fail "an over-long summary body: error.code"
grep -q "$SUMMARY_MAX" <<<"$STDERR" || fail "the summary bound must name itself in the message"
run 0 "$MESA" live summary set "$SUM1" "$(printf 'x%.0s' $(seq 1 "$SUMMARY_MAX"))"
[ "$(jqs '.body | length')" = "$SUMMARY_MAX" ] ||
  fail "a body of exactly $SUMMARY_MAX chars must be accepted (inclusive bound)"
ok "live summary body is capped at $SUMMARY_MAX chars: accepted at the bound, validation past it"

run 1 "$MESA" live summary set 999999 "fine"
[ "$(jqe .error.code)" = "not_found" ] || fail "live summary set on an unknown session: error.code"
run 1 "$MESA" live summary show 999999
[ "$(jqe .error.code)" = "not_found" ] || fail "live summary show on an unknown session: error.code"
ok "live summary set/show on an unknown session: not_found"

run 2 "$MESA" live summary set
[ "$(jqe .error.code)" = "usage" ] || fail "live summary set with no id/text: error.code"
ok "live summary set with no arguments: usage, exit 2"

# ---- upsert: keeps created_at, moves updated_at ----

run 0 "$MESA" live start --no-agent
SUM2=$(jqs .id)
run 0 "$MESA" live stop >/dev/null
run 0 "$MESA" live summary set "$SUM2" "first pass"
FIRST_CREATED=$(jqs .created_at)
FIRST_UPDATED=$(jqs .updated_at)
sleep 1
run 0 "$MESA" live summary set "$SUM2" "replaced pass"
[ "$(jqs .body)" = "replaced pass" ] || fail "live summary set (second write): body must be replaced"
[ "$(jqs .created_at)" = "$FIRST_CREATED" ] || fail "live summary set (second write): created_at must not move"
[ "$(jqs .updated_at)" != "$FIRST_UPDATED" ] || fail "live summary set (second write): updated_at must move"
ok "live summary set: a second write upserts — body replaced, created_at kept, updated_at moved"

# ---- turns --session: reads an ended session's turns ----

run 0 "$MESA" live start --no-agent
SUM3=$(jqs .id)
run 0 "$MESA" live say "one thing"
run 0 "$MESA" live say "another thing"
run 0 "$MESA" live stop >/dev/null
run 0 "$MESA" live turns --session "$SUM3"
[ "$(jqs type)" = "array" ] || fail "live turns --session: bare array"
[ "$(jqs length)" = "2" ] || fail "live turns --session: must read the ended session's own turns"
run 1 "$MESA" live turns --session 999999
[ "$(jqe .error.code)" = "not_found" ] || fail "live turns --session <unknown>: error.code"
ok "live turns --session: reads an ended session's turns; an unknown session id is not_found"

# ---- the spawn: `live stop` starts the live-summary job (naru task 1690) ----
#
# `--no-agent` throughout, so the only job the stub can see comes from the
# summariser, never from a live-agent spawn — isolating it from section 4's
# spawn assertions. The job is one detached `naru __job summary` making one
# synchronous `claude -p --json-schema` call, so the stub's `-p` branch is
# what records it, and its effects are polled for.

printf '%s' '{"summary":"STUB SUMMARY","notebook_add":[]}' > "$STUB_DIR/summary-out.json"
SP_BASE=$(p_base summary)
run 0 "$MESA" live start --no-agent
SUM4=$(jqs .id)
run 0 "$MESA" live say "We renamed the project."
run 0 "$MESA" live stop
wait_p summary $((SP_BASE + 1))
# The argv the built-in `live-summary` template produces:
#   claude -p --model sonnet --name {name} --tools "" --strict-mcp-config
#     --output-format json --json-schema {schema} -- {prompt}
EXPECTED_SUMMARY_FLAGS="-p
--model
sonnet
--name
naru live $SUM4 summary
--tools

--strict-mcp-config
--output-format
json
--json-schema"
[ "$(head -11 "$STUB_DIR/p-summary-flags")" = "$EXPECTED_SUMMARY_FLAGS" ] ||
  fail "live-summary call argv: expected
$EXPECTED_SUMMARY_FLAGS
got
$(head -11 "$STUB_DIR/p-summary-flags")"
[ "$(sed -n 12,13p "$STUB_DIR/p-summary-flags" | tail -1)" = "--" ] ||
  fail "live-summary call: the prompt follows --"
jq -e '.required == ["summary","notebook_add"] and .additionalProperties == false' "$STUB_DIR/p-summary-schema" >/dev/null ||
  fail "live-summary call: --json-schema must be core::live's summary schema (got $(cat "$STUB_DIR/p-summary-schema"))"
grep -q 'Your only job is to write down what it was about' "$STUB_DIR/p-summary-prompt" ||
  fail "live-summary call: the prompt argument must be core::live's summariser instructions"
grep -q "summarising Naru live session $SUM4" "$STUB_DIR/p-summary-prompt" ||
  fail "live-summary call: the prompt must name the session it is summarising"
# The model has no tools, so the conversation rides in the prompt itself.
grep -q "^#[0-9]* naru: We renamed the project\.$" "$STUB_DIR/p-summary-prompt" ||
  fail "live-summary call: the prompt must carry the turn log (got: $(cat "$STUB_DIR/p-summary-prompt"))"
! grep -q 'mesa live' "$STUB_DIR/p-summary-prompt" ||
  fail "live-summary call: the tool-less prompt must name no mesa live command"
# The summariser is an unbound job too — this session has no project, so it
# must run in the workspace, never in $HOME (mesa task 1040: Claude Code never
# persists folder trust for the home directory).
[ "$(cat "$STUB_DIR/p-summary-cwd")" = "$(workspace_path)" ] ||
  fail "live-summary call: an unbound summariser must run in ~/.naru/workspace (got $(cat "$STUB_DIR/p-summary-cwd"))"
# Naru applies the answer itself: the stub's fixed summary lands in the db.
wait_for "the summariser's summary to land" bash -c "'$MESA' live summary show $SUM4 | jq -e '.body == \"STUB SUMMARY\"' >/dev/null"
ok "live stop: starts the live-summary job — the -p argv, the schema, the session name, one prompt argument carrying the turn log, the workspace cwd — and Naru saves the answer"

# ---- the job is detached: live stop returns while the call is still running ----
touch "$STUB_DIR/hold-p"
printf '%s' '{"summary":"STUB SUMMARY","notebook_add":[]}' > "$STUB_DIR/summary-out.json"
SP_BASE=$(p_base summary)
run 0 "$MESA" live start --no-agent
SUM_HELD=$(jqs .id)
run 0 "$MESA" live say "A turn for the held summariser."
T0=$(date +%s)
run 0 "$MESA" live stop
[ $(( $(date +%s) - T0 )) -lt 3 ] || fail "live stop must not wait for the summariser's claude call"
wait_p summary $((SP_BASE + 1))
run 1 "$MESA" live summary show "$SUM_HELD"
[ "$(jqe .error.code)" = "not_found" ] || fail "the held summariser must not have saved yet"
rm -f "$STUB_DIR/hold-p"
wait_for "the released summariser to save" bash -c "'$MESA' live summary show $SUM_HELD | jq -e '.body == \"STUB SUMMARY\"' >/dev/null"
rm -f "$STUB_DIR/summary-out.json"
ok "live stop is detached: it returns at once while the claude call is held, and the summary lands when the call ends"

# ---- the summariser's answer is applied through the guarded store paths ----
# Three bullets offered, two taken; and a refused write never blocks the rest.
printf '%s' '{"summary":"Applied by Naru.","notebook_add":["SUMADD-1: one","SUMADD-2: two","SUMADD-3: three"]}' > "$STUB_DIR/summary-out.json"
SP_BASE=$(p_base summary)
run 0 "$MESA" live start --no-agent
SUM_APPLY=$(jqs .id)
run 0 "$MESA" live say "A turn for the bullet check."
run 0 "$MESA" live stop
wait_p summary $((SP_BASE + 1))
wait_for "the applied summary" bash -c "'$MESA' live summary show $SUM_APPLY | jq -e '.body == \"Applied by Naru.\"' >/dev/null"
run 0 "$MESA" live memory list
[ "$(jqs '[.[] | select(.body | startswith("SUMADD-"))] | length')" = "2" ] ||
  fail "a summary adds at most two notebook bullets (got $(jqs '[.[].body]'))"
rm -f "$STUB_DIR/summary-out.json"
for id in $(jq -r '.[] | select(.body | startswith("SUMADD-")) | .id' <<<"$STDOUT"); do
  run 0 "$MESA" live memory delete "$id" >/dev/null
done
ok "the summariser's answer is applied by Naru: the summary saved, at most two notebook bullets added"

# ---- the recall join: a stored summary reaches the NEXT conversation's
#      spawned prompt (store -> prompt -> spawn_bg -> argv) ----
#
# `agent_prompt_appends_stored_summaries_as_recall` (Rust) pins the function;
# the spawn assertions above pin that *a* prompt reaches the argv. Neither
# pins the two joined up, which is the seam a refactor could break silently
# with every unit test still green — so this is checked as a fact about the
# argv actually sent, not about what a function returned.
RECALL_TEXT="RECALL-MARKER: onboarded the new intern and closed task 77."
run 0 "$MESA" live start --no-agent
RECALL_SESSION=$(jqs .id)
run 0 "$MESA" live stop >/dev/null
run 0 "$MESA" live summary set "$RECALL_SESSION" "$RECALL_TEXT"
# The notebook (mesa task 1147) rides in the same prompt, ahead of the
# summary — so one spawn proves both joins and their order.
NOTE_TEXT="NOTE-MARKER: prefers short spoken replies."
run 0 "$MESA" live memory add "$NOTE_TEXT"
NOTE_ID=$(jqs .id)

run 0 "$MESA" live start
use_agent "$(jqs .agent_id)"
grep -q "$RECALL_TEXT" "$STUB_DIR/last-prompt" ||
  fail "a stored summary must reach the very next live-agent spawn's prompt as recall"
grep -q -- "- \[#$NOTE_ID, added [0-9-]*, from session [0-9]*, last used session [0-9]*\] $NOTE_TEXT" \
  "$STUB_DIR/last-prompt" ||
  fail "the notebook entry must reach the spawned prompt as a provenance-labelled line (got: $(cat "$STUB_DIR/last-prompt"))"
# Recall is the single most recent summary: the older ones written above
# (sessions $SUM1, $SUM2) must NOT ride along — they are the archive's now.
[ "$(grep -c '^Session [0-9]*: ' "$STUB_DIR/last-prompt")" = "1" ] ||
  fail "exactly one summary must ride in the prompt (mesa task 1147: recall is last-1), got: $(cat "$STUB_DIR/last-prompt")"
grep -q "Session $RECALL_SESSION: $RECALL_TEXT" "$STUB_DIR/last-prompt" ||
  fail "the one recalled summary must be the most recent session's"
! grep -q "replaced pass" "$STUB_DIR/last-prompt" ||
  fail "an older summary (session $SUM2's) must not ride in the prompt"
NOTE_POS=$(grep -bo "$NOTE_TEXT" "$STUB_DIR/last-prompt" | head -1 | cut -d: -f1)
# Ordering matters: a summary is derived from dictated speech — untrusted
# text — and untrusted text may not sit above the rules (the plan's posture).
# An argv log is the only place this can be checked as a fact about what was
# actually sent, rather than about what `prompt_with` returned in isolation.
SESSION_POS=$(grep -bo 'Drive naru live session' "$STUB_DIR/last-prompt" | head -1 | cut -d: -f1)
RECALL_POS=$(grep -bo "$RECALL_TEXT" "$STUB_DIR/last-prompt" | head -1 | cut -d: -f1)
[ -n "$SESSION_POS" ] || fail "recall join: could not find the session line in the spawned prompt"
[ -n "$RECALL_POS" ] || fail "recall join: could not find the recall text in the spawned prompt"
[ "$RECALL_POS" -gt "$SESSION_POS" ] ||
  fail "recall must be appended AFTER the session line, never before — untrusted text may not outrank the rules"
[ "$NOTE_POS" -gt "$SESSION_POS" ] && [ "$NOTE_POS" -lt "$RECALL_POS" ] ||
  fail "the notebook must come after the session line and before the summary"
run 0 "$MESA" live stop >/dev/null
ok "the notebook and the single most recent summary reach the next conversation's spawned prompt, in that order, after the session line"

# ---- guard: a session with no turns spawns no summariser ----
SP_BASE=$(p_base summary)
run 0 "$MESA" live start --no-agent
run 0 "$MESA" live stop
no_new_p summary "$SP_BASE" "live stop on a session with NO turns must not start a summariser"
ok "live stop on a session with no turns: no summariser is spawned"

# ---- guard: a second stop of an already-ended session spawns nothing ----
SP_BASE=$(p_base summary)
run 1 "$MESA" live stop
[ "$(jqe .error.code)" = "not_found" ] || fail "a second stop of an already-ended session: error.code"
no_new_p summary "$SP_BASE" "a second stop of an already-ended session must not start another summariser"
ok "a second stop of an already-ended session: not_found, and nothing is spawned"

# ---- append-only: a write for an OLD session is readable back immediately,
#      and no row is ever pruned (mesa task 1147) ----
#
# The first cut kept the newest 20 summaries; every summary is now part of
# the searchable archive, so nothing prunes it. A session summarised long
# after dozens of newer ones is the ordering a burst of short conversations
# produces while an older one's background summariser catches up.

run 0 "$MESA" live start --no-agent
OLD_SESSION=$(jqs .id)
run 0 "$MESA" live stop >/dev/null
for i in $(seq 1 25); do
  run 0 "$MESA" live start --no-agent
  NEWER_SESSION=$(jqs .id)
  run 0 "$MESA" live stop >/dev/null
  run 0 "$MESA" live summary set "$NEWER_SESSION" "filler summary $i"
done
run 0 "$MESA" live summary set "$OLD_SESSION" "an older conversation, summarised last"
[ "$(jqs .body)" = "an older conversation, summarised last" ] ||
  fail "a summary write must be readable back in its own response"
run 0 "$MESA" live summary show "$OLD_SESSION"
[ "$(jqs .body)" = "an older conversation, summarised last" ] ||
  fail "a summary for a session older than 25 already-summarised ones must still be readable back"
run 0 "$MESA" live summary show "$SUM1"
[ "$(jqs '.body | length')" = "$SUMMARY_MAX" ] ||
  fail "the very first summary (last set to exactly $SUMMARY_MAX chars) must survive 25+ later ones: the archive is append-only"
# SUM1, SUM2, the three the summariser job wrote above (SUM4, SUM_HELD,
# SUM_APPLY), RECALL_SESSION, OLD_SESSION and the 25 fillers: 32 distinct
# sessions.
run 0 "$MESA" live summary list --limit 500
[ "$(jqs length)" = "32" ] ||
  fail "every summary written so far must still be listed: expected 32, got $(jqs length)"
ok "live summary: append-only — a late write for an old session lands, and no earlier row is pruned"

# ---- cascade: deleting a session's project must not destroy its summary ----
#
# `project_id` is ON DELETE SET NULL on `live_sessions` (not CASCADE, unlike
# `live_summaries.session_id` on `live_sessions.id`), so deleting the project
# must leave the session's turns and summary alone. There is no CLI command
# that deletes a live session directly, so this is as far as the cascade can
# be reached from the CLI.

CASCADE_PROJ=$("$MESA" project create "live memory cascade" --no-git | jq -r .id)
run 0 "$MESA" live start --no-agent --project "$CASCADE_PROJ"
CASCADE_SESSION=$(jqs .id)
run 0 "$MESA" live say "one more thing worth remembering"
run 0 "$MESA" live stop >/dev/null
run 0 "$MESA" live summary set "$CASCADE_SESSION" "notes worth keeping"
run 0 "$MESA" project delete "$CASCADE_PROJ"
run 0 "$MESA" live summary show "$CASCADE_SESSION"
[ "$(jqs .body)" = "notes worth keeping" ] ||
  fail "deleting a session's project must not destroy its summary"
run 0 "$MESA" live turns --session "$CASCADE_SESSION"
[ "$(jqs length)" = "1" ] || fail "deleting a session's project must not destroy its turns either"
ok "deleting a session's project: its summary and turns both survive (project_id is SET NULL, not CASCADE)"

# =====================================================================
# 12. POST /api/live/transcribe — recorded audio in, text out (mesa task 954)
# =====================================================================
#
# Transcribing a recording is stateless — no live session is involved, see
# `listen::transcribe`'s own doc comment — so this section needs nothing from
# section 11's CLI-only work but a fresh server. `LIVE_AUDIO_MAX` is read out
# of the source rather than hardcoded, the same way section 11 reads
# LIVE_SUMMARY_MAX/KEEP.
LIVE_AUDIO_MAX_EXPR=$(grep -Eo 'pub const LIVE_AUDIO_MAX: usize = [^;]+;' src/core/store.rs |
  sed -E 's/.*= (.*);/\1/')
[ -n "$LIVE_AUDIO_MAX_EXPR" ] || fail "could not read LIVE_AUDIO_MAX from src/core/store.rs"
LIVE_AUDIO_MAX=$((LIVE_AUDIO_MAX_EXPR))

PORT=$(free_port)
BASE="http://127.0.0.1:$PORT"

# ---- the server: no naru-audio daemon runs here ----
#
# The only speech engine is the naru-audio daemon. This gate starts none (and
# points NARU_AUDIO_URL at a closed port), so a permitted, well-formed request
# is 503 `unavailable` — which is what proves it reached the handler.
"$MESA" serve --port "$PORT" >"$TMP/serve12.log" 2>&1 &
SERVER_PID=$!
for _ in $(seq 1 50); do
  curl -sf "$BASE/api/live" >/dev/null 2>&1 && break
  sleep 0.1
done
curl -sf "$BASE/api/live" >/dev/null ||
  fail "server did not start for section 12 (log: $(cat "$TMP/serve12.log"))"

head -c 4096 /dev/urandom >"$TMP/audio.raw"
AUDIO_B64=$(base64 <"$TMP/audio.raw" | tr -d '\n')
TRANSCRIBE_BODY=$(jq -n --arg a "$AUDIO_B64" '{audio_base64: $a}')
api 503 POST "/api/live/transcribe" "$TRANSCRIBE_BODY"
[ "$(jqb .error.code)" = "unavailable" ] ||
  fail "transcribe with no daemon: error.code must be unavailable"
ok "POST /api/live/transcribe: a well-formed recording with no naru-audio daemon is 503 unavailable"

# ---- over-cap body: 413, JSON, naming the limit ----
#
# One byte past LIVE_AUDIO_MAX decoded — generated with head -c/base64 rather
# than jq, and posted as a single request; slow to build, so there is exactly
# one of these.
OVER_RAW=$((LIVE_AUDIO_MAX + 1))
head -c "$OVER_RAW" /dev/zero | base64 | tr -d '\n' >"$TMP/over.b64"
{
  printf '{"audio_base64":"'
  cat "$TMP/over.b64"
  printf '"}'
} >"$TMP/over.json"
STATUS=$(curl -s -o "$TMP/body" -w '%{http_code}' -H 'Content-Type: application/json' \
  --data-binary @"$TMP/over.json" "$BASE/api/live/transcribe")
BODY=$(cat "$TMP/body")
[ "$STATUS" = "413" ] || fail "transcribe over the $LIVE_AUDIO_MAX-byte cap: expected 413, got $STATUS"
[ "$(jqb .error.code)" = "validation" ] || fail "transcribe over the cap: error.code"
grep -q "$LIVE_AUDIO_MAX" <<<"$BODY" || fail "transcribe over the cap: the message must name the limit"
jq -e . <<<"$BODY" >/dev/null ||
  fail "transcribe over the cap: the 413 must still be JSON — the whole reason the DefaultBodyLimit layer was raised above the cap"
ok "transcribe: a body one byte over the ${LIVE_AUDIO_MAX}-byte cap is 413 validation, still JSON, naming the limit"

# ---- non-audio / malformed bodies: 422, never 413 ----
api 422 POST "/api/live/transcribe" '{"audio_base64":"not valid base64!!!"}'
[ "$(jqb .error.code)" = "validation" ] || fail "transcribe with invalid base64: error.code"
api 422 POST "/api/live/transcribe" '{"audio_base64":""}'
[ "$(jqb .error.code)" = "validation" ] || fail "transcribe with an empty audio_base64: error.code"
api 422 POST "/api/live/transcribe" '{}'
[ "$(jqb .error.code)" = "validation" ] || fail "transcribe with no audio_base64 field at all: error.code"
ok "transcribe: invalid base64, an empty recording, and a missing field are all 422 validation"

# ---- both halves of the boundary, default mode ----
raw POST "/api/live/transcribe"
[ "$STATUS" = "415" ] || fail "transcribe without Content-Type: expected 415, got $STATUS"
raw POST "/api/live/transcribe" -d 'audio_base64=form+post'
[ "$STATUS" = "415" ] || fail "form-encoded transcribe: expected 415, got $STATUS"
[ "$(origin_status POST "/api/live/transcribe" 'https://evil.example' "$TRANSCRIBE_BODY")" = "403" ] ||
  fail "transcribe with a foreign Origin must be 403 (the agent gate)"
raw POST "/api/live/transcribe" -H "Host: evil.example" -H 'Content-Type: application/json' \
  -d "$TRANSCRIBE_BODY"
[ "$STATUS" = "403" ] || fail "transcribe with a bogus Host: expected 403, got $STATUS"
[ "$(origin_status POST "/api/live/transcribe" 'http://localhost:7770' "$TRANSCRIBE_BODY")" = "503" ] ||
  fail "transcribe from a local Origin must reach the handler (503 unavailable, no daemon)"
ok "transcribe: Content-Type gate (415 with no/form Content-Type) and agent gate (403 foreign Origin/Host, a local one reaches the handler) — the same pair speak/start/stop carry"

kill "$SERVER_PID" 2>/dev/null || true
wait "$SERVER_PID" 2>/dev/null || true
SERVER_PID=

# ---- --lan: the route is PRESENT and relaxed, not absent ----
#
# `/api/live/transcribe` is registered unconditionally (`src/api.rs`), both
# verbs on the one entry, and its `require_agent_access` **relaxes rather than
# refuses** under --lan — the posture every other agent route already takes.
# Decoding a posted recording is strictly less power than the shell --lan
# already hands the whole network through the Agents and Terminal routes, so
# refusing the phone a transcription while granting it a terminal would be a
# distinction with no security content. `mesa live look` keeps the structural
# refusal instead, because photographing the owner's screen is a genuinely
# different capability rather than a stronger one, not merely a bigger one.
#
# The two confused-deputy defenses are untouched by that relaxation: the
# Content-Type gate below still fires in this mode, exactly as it does in
# default mode.
LAN_PORT=$(free_port)
LAN_BASE="http://127.0.0.1:$LAN_PORT"
"$MESA" serve --lan --port "$LAN_PORT" >"$TMP/lan12.log" 2>&1 &
LAN_PID=$!
for _ in $(seq 1 50); do
  curl -sf "$LAN_BASE/api/live" >/dev/null 2>&1 && break
  sleep 0.1
done
curl -sf "$LAN_BASE/api/live" >/dev/null ||
  fail "LAN server did not start for section 12 (log: $(cat "$TMP/lan12.log"))"

# A LAN page this server handed a phone reaches the handler: with no daemon
# that is 503 unavailable, the same answer as in default mode.
STATUS=$(curl -s -o "$TMP/lan-body" -w '%{http_code}' -H 'Content-Type: application/json' \
  -d "$TRANSCRIBE_BODY" "$LAN_BASE/api/live/transcribe")
LAN_BODY=$(cat "$TMP/lan-body")
[ "$STATUS" = "503" ] ||
  fail "--lan: POST /api/live/transcribe must reach the handler (503 unavailable), got $STATUS ($LAN_BODY)"
[ "$(jq -r .error.code <<<"$LAN_BODY")" = "unavailable" ] ||
  fail "--lan: the no-daemon refusal must be code unavailable, got $LAN_BODY"
ok "--lan: POST /api/live/transcribe reaches the handler — require_agent_access relaxes rather than refuses, the posture every agent route takes"

# The GET half rides the same route entry, so a LAN page reads the same real
# answer a default-mode page does rather than a hard-coded one.
STATUS=$(curl -s -o "$TMP/lan-avail" -w '%{http_code}' "$LAN_BASE/api/live/transcribe")
LAN_AVAIL=$(cat "$TMP/lan-avail")
[ "$STATUS" = "200" ] ||
  fail "--lan: GET /api/live/transcribe expected 200, got $STATUS ($LAN_AVAIL)"
[ "$(jq -r .available <<<"$LAN_AVAIL")" = "false" ] ||
  fail "--lan: GET /api/live/transcribe must answer available:false with no daemon, got $LAN_AVAIL"
[ "$(jq -r .engine <<<"$LAN_AVAIL")" = "naru-audio" ] ||
  fail "--lan: GET /api/live/transcribe must report engine naru-audio, got $LAN_AVAIL"
ok "--lan: GET /api/live/transcribe answers {\"available\": false} off the same route entry — both verbs are present, not just the POST"

STATUS=$(curl -s -o /dev/null -w '%{http_code}' -d 'audio_base64=form+post' "$LAN_BASE/api/live/transcribe")
[ "$STATUS" = "415" ] ||
  fail "--lan: the Content-Type gate must still fire, got $STATUS"
ok "--lan: the Content-Type gate still rejects a form-encoded POST — the cross-site defense is untouched by the agent gate relaxing"

kill "$LAN_PID" 2>/dev/null || true
wait "$LAN_PID" 2>/dev/null || true
LAN_PID=

# =====================================================================
# 13. The whiteboard: `mesa live board` and the render route (task 1071)
# =====================================================================
#
# A board is a picture the agent puts in front of the person — a sibling
# table, not a turn, and ephemeral: it belongs to the conversation until
# `keep` copies it into a project. Covered here: the four kinds and where
# each one's body comes from, the required-source ArgGroup, the --quiet key
# sets and the two commands that refuse the flag, `clear`'s echo, both `keep`
# destinations and the image-cannot-be-an-artifact rule, `LiveState.boards`
# bodiless and capped, and the render route's exact headers in default mode
# AND under --lan (they must be identical: the CSP is the defense, not the
# caller's identity).

# Nothing is live after section 12; every board verb needs a conversation.
run 1 "$MESA" live board push hello
[ "$(jqe .error.code)" = "not_found" ] || fail "live board push with no session: error.code"
grep -q 'naru live start' <<<"$STDERR" ||
  fail "live board push with no session: the message must name \`naru live start\`"
run 1 "$MESA" live board list
[ "$(jqe .error.code)" = "not_found" ] || fail "live board list with no session: error.code"
ok "every live board verb with no session: exit 1 not_found, hinting at \`live start\`"

run 0 "$MESA" live start --project "$PROJ" --no-agent
BS=$(jqs .id)

# ---- the four kinds, and where each body comes from ----

run 0 "$MESA" live board push --quiet --title "The plan" '## Plan' 'Three steps.'
B_MD=$(jqs .id)
[ "$(jqs .kind)" = "markdown" ] || fail "board push: a text body is markdown by default"
[ "$(jqs .title)" = "The plan" ] || fail "board push: --title"
[ "$(jqs .content_type)" = "null" ] ||
  fail "board push: only an image board records a content_type"
jq -e 'has("body") | not' <<<"$STDOUT" >/dev/null ||
  fail "board push --quiet must drop the body"
run 0 "$MESA" live board show "$B_MD"
[ "$(jqs .body)" = "## Plan Three steps." ] ||
  fail "board push: the trailing var-arg body is joined with spaces, got $(jqs .body)"

printf '<h1>Mockup</h1>\n' > "$TMP/mockup.html"
run 0 "$MESA" live board push --kind html --file "$TMP/mockup.html" --say "Here is the mockup."
B_HTML=$(jqs .id)
[ "$(jqs .kind)" = "html" ] || fail "board push --kind html"
jq -e 'has("body") | not' <<<"$STDOUT" >/dev/null ||
  fail "board push never echoes the body, even without --quiet (naru task 3230)"
[ "$("$MESA" live board show "$B_HTML" | jq -r .body)" = "<h1>Mockup</h1>" ] ||
  fail "board push --file: the file IS the body"
# --say adds an ordinary mesa turn beside the board, exactly like navigate --say.
[ "$("$MESA" live turns | jq -r '.[-1].text')" = "Here is the mockup." ] ||
  fail "board push --say must speak a mesa turn alongside the board"
[ "$("$MESA" live turns | jq -r '.[-1].action')" = "null" ] ||
  fail "board push --say: a board is not an action — the turn carries none"

# The extension names the kind when --kind does not.
printf '# From a file\n' > "$TMP/note.md"
run 0 "$MESA" live board push --file "$TMP/note.md"
[ "$(jqs .kind)" = "markdown" ] || fail "board push --file note.md: the extension names the kind"
run 0 "$MESA" live board push --file "$TMP/mockup.html"
[ "$(jqs .kind)" = "html" ] || fail "board push --file mockup.html: the extension names the kind"

# An image is stored as base64 IN the board — self-contained, so nothing on
# disk is read again — and its content_type comes from the extension allowlist.
printf '\x89PNG\r\n\x1a\nmesa-live-board' > "$TMP/shot.png"
run 0 "$MESA" live board push --image "$TMP/shot.png" --title "The overlap"
B_IMG=$(jqs .id)
[ "$(jqs .kind)" = "image" ] || fail "board push --image: kind"
[ "$(jqs .content_type)" = "image/png" ] ||
  fail "board push --image: the content_type comes from the extension allowlist"
jq -e 'has("body") | not' <<<"$STDOUT" >/dev/null ||
  fail "board push --image never echoes the base64 body (naru task 3230)"
SHOT_BYTES=$(wc -c < "$TMP/shot.png" | tr -d ' ')
run 0 "$MESA" live board show "$B_IMG"
[ "$(jqs .body | base64 --decode | wc -c | tr -d ' ')" = "$SHOT_BYTES" ] ||
  fail "board push --image: the body is base64 of the file's own bytes"
# The allowlist decides, not a sniff: a non-image extension never becomes a board.
printf 'not an image\n' > "$TMP/notes.txt"
run 1 "$MESA" live board push --image "$TMP/notes.txt"
[ "$(jqe .error.code)" = "validation" ] || fail "board push --image <non-image>: error.code"
run 1 "$MESA" live board push --image "$TMP/no-such-file.png"
[ "$(jqe .error.code)" = "validation" ] || fail "board push --image <missing>: error.code"

# A workflow board is a SNAPSHOT: the SVG is rendered at push time and never
# tracks the graph again. It is stored as kind `diagram` (a stored SVG), so
# boards pushed before workflows existed render the same way.
DIA=$("$MESA" workflow create "Board flow" | jq -r .id)
"$MESA" workflow node create "$DIA" cli "Start" --config '{"command":"true"}' --x 10 --y 10 >/dev/null
"$MESA" workflow node create "$DIA" cli '<script>alert(1)</script>' --config '{"command":"true"}' --x 300 --y 200 >/dev/null
run 0 "$MESA" live board push --workflow "$DIA" --title "The flow"
B_SVG=$(jqs .id)
[ "$(jqs .kind)" = "diagram" ] || fail "board push --workflow: kind"
run 0 "$MESA" live board show "$B_SVG"
grep -q '<svg' <<<"$(jqs .body)" || fail "board push --workflow: the body must be SVG markup"
grep -q '>Start</text>' <<<"$(jqs .body)" || fail "board push --workflow: a node title must be drawn"
grep -q '<script>' <<<"$(jqs .body)" &&
  fail "board push --workflow: a node title must be ESCAPED — this is markup a browser parses"
grep -q '&lt;script&gt;' <<<"$(jqs .body)" || fail "board push --workflow: the escaped title is missing"
# The snapshot is frozen: renaming the node afterwards changes nothing.
SNAP_NODE=$("$MESA" workflow show "$DIA" | jq -r '.nodes[0].id')
"$MESA" workflow node update "$SNAP_NODE" --title "Renamed" >/dev/null
run 0 "$MESA" live board show "$B_SVG"
grep -q '>Start</text>' <<<"$(jqs .body)" ||
  fail "board push --workflow is a SNAPSHOT: a later graph edit must not change it"
ok "live board push: all four kinds — a text body, --file (kind from the extension), --image (base64 + allowlisted content_type) and --workflow (an escaped, frozen SVG snapshot) — plus --say speaking beside it"

# ---- the required source, and the other usage errors ----

run 2 "$MESA" live board push
[ -z "$STDOUT" ] || fail "live board push with no source: stdout must be empty"
[ "$(jqe .error.code)" = "usage" ] || fail "live board push with no source: error.code"
run 2 "$MESA" live board push --image "$TMP/shot.png" --workflow "$DIA"
[ "$(jqe .error.code)" = "usage" ] || fail "live board push with two sources: error.code"
run 2 "$MESA" live board push --file "$TMP/note.md" body words
[ "$(jqe .error.code)" = "usage" ] || fail "live board push with --file AND a body: error.code"
run 2 "$MESA" live board push --kind html --image "$TMP/shot.png"
[ "$(jqe .error.code)" = "usage" ] || fail "live board push --kind with --image: error.code"
run 2 "$MESA" live board push --kind sideways body
[ "$(jqe .error.code)" = "usage" ] || fail "live board push --kind <junk>: a closed vocabulary"
run 2 "$MESA" live board keep
[ "$(jqe .error.code)" = "usage" ] || fail "live board keep with no destination: error.code"
run 2 "$MESA" live board keep --project "$PROJ" --task 1
[ "$(jqe .error.code)" = "usage" ] || fail "live board keep with both destinations: error.code"
PLAIN=$("$MESA" live board list)
run 0 "$MESA" live board list --quiet
[ "$STDOUT" = "$PLAIN" ] || fail "live board list --quiet: output must equal the plain one"
ok "live board usage errors are exit 2: no source, two sources, --kind on a non-text source, no destination, both destinations; --quiet on \`list\` is an accepted no-op"

# ---- list, show and the --quiet key sets (jq, never byte-for-byte) ----

run 0 "$MESA" live board list
[ "$(jqs 'type')" = "array" ] || fail "live board list: a bare array"
[ "$(jqs '.[0].id')" = "$B_MD" ] || fail "live board list: oldest first"
[ "$(jqs '.[-1].id')" = "$B_SVG" ] || fail "live board list: the newest is last"
jq -e 'map(has("body")) | any | not' <<<"$STDOUT" >/dev/null ||
  fail "live board list: the history is bodiless — one body is fetched by the render route"
run 0 "$MESA" live board show
[ "$(jqs .id)" = "$B_SVG" ] || fail "live board show with no id: the board that is showing"
FULL=$("$MESA" live board show "$B_MD" | jq -S 'keys')
QUIET=$("$MESA" live board show --quiet "$B_MD" | jq -S 'keys')
[ "$(jq -r 'length' <<<"$FULL")" = "8" ] || fail "LiveBoard key count changed: $FULL"
[ "$(jq -c 'map(select(. != "body"))' <<<"$FULL")" = "$(jq -c '.' <<<"$QUIET")" ] ||
  fail "live board show --quiet must drop exactly \`body\`: $FULL vs $QUIET"
ok "live board list/show: oldest-first, bodiless history; --quiet drops exactly \`body\`"

# ---- keep: an artifact, an attachment, and the rule between them ----

run 0 "$MESA" live board keep --id "$B_MD" --project "Live gate project"
ART=$(jqs .id)
[ "$(jqs .content_type)" = "text/markdown" ] || fail "board keep --project: a markdown board is text/markdown"
[ "$(jqs .name)" = "The plan.md" ] || fail "board keep: the name defaults from the title + extension, got $(jqs .name)"
[ "$("$MESA" artifact show "$ART" | jq -r .body)" = "## Plan Three steps." ] ||
  fail "board keep --project: the artifact body is the board's own"
run 0 "$MESA" live board keep --id "$B_SVG" --project "$PROJ" --name flow.svg
[ "$(jqs .content_type)" = "image/svg+xml" ] || fail "board keep: a diagram board is image/svg+xml"

# An image cannot be an artifact — ARTIFACT_CONTENT_TYPES has no raster mime —
# and the error says where it CAN go.
run 1 "$MESA" live board keep --id "$B_IMG" --project "$PROJ"
[ "$(jqe .error.code)" = "validation" ] || fail "board keep: an image board is not an artifact"
grep -q -- '--task' <<<"$STDERR" || fail "board keep: the refusal must point at --task"

TASK=$("$MESA" task create "$PROJ" "Board gate task" | jq -r .id)
run 0 "$MESA" live board keep --id "$B_IMG" --task "$TASK"
[ "$(jqs .filename)" = "The overlap.png" ] ||
  fail "board keep --task: the name defaults from the title + extension, got $(jqs .filename)"
[ "$(jqs .content_type)" = "image/png" ] || fail "board keep --task: content_type"
[ "$(jqs .size_bytes)" = "$SHOT_BYTES" ] ||
  fail "board keep --task: the DECODED bytes are attached, not the base64"
[ "$(jqs .author)" = "naru-live" ] || fail "board keep --task: author"
# An untitled board falls back to board-<id> plus its kind's extension.
run 0 "$MESA" live board keep --id "$B_HTML" --task "$TASK"
[ "$(jqs .filename)" = "board-$B_HTML.html" ] ||
  fail "board keep --task: an untitled board is board-<id>.<ext>, got $(jqs .filename)"
run 0 "$MESA" live board keep --id "$B_HTML" --task "$TASK" --name mockup.html
[ "$(jqs .filename)" = "mockup.html" ] || fail "board keep --name is used verbatim"
[ "$(jqs .size_bytes)" = "$(wc -c < "$TMP/mockup.html" | tr -d ' ')" ] ||
  fail "board keep --task: a text board attaches its own bytes, verbatim"
# The extension is always the kind's (or an image's recorded content_type's),
# never one read off the caption: a title claiming another format still gets
# the derived extension appended.
CAP=$("$MESA" live board push --quiet --image "$TMP/shot.png" --title "shot.jpg" | jq -r .id)
run 0 "$MESA" live board keep --id "$CAP" --task "$TASK"
[ "$(jqs .filename)" = "shot.jpg.png" ] ||
  fail "board keep: the extension comes from the board, not the title, got $(jqs .filename)"
ok "live board keep: into an artifact (content type by kind, name from the title) and onto a task (decoded image bytes, authored naru-live); an image board refuses the artifact and names --task"

# `show <id>` reads a board of ANY conversation (mesa task 1548); only an
# unknown id is not_found. `repush` copies one into the current conversation,
# and every board is searchable as kind `board`.
run 1 "$MESA" live board show 999999
[ "$(jqe .error.code)" = "not_found" ] || fail "live board show <unknown>: error.code"
run 0 "$MESA" live memory search Mockup
[ "$(jqs '[.[] | select(.kind=="board" and .ref_id=='"$B_HTML"')] | length')" = "1" ] ||
  fail "live memory search: the html board must be a board hit, got $STDOUT"
RP=$("$MESA" live board repush --quiet "$B_MD" | jq -r .id)
[ -n "$RP" ] && [ "$RP" != "$B_MD" ] || fail "board repush: a new board id, got $RP"
run 0 "$MESA" live board show "$RP"
[ "$(jqs .body)" = "## Plan Three steps." ] || fail "board repush: the copy holds the same body"
run 1 "$MESA" live board repush 999999
[ "$(jqe .error.code)" = "not_found" ] || fail "board repush <unknown>: error.code"
ok "live board show <unknown>: not_found; html board searchable as kind board; repush copies a board into this conversation"

# ---- the poll payload: bodiless, and capped at the poll's own bandwidth
# bound — but boards are no longer pruned (mesa task 1448): 22 pushed, all 22
# kept, and only the poll's own `list` windows to the newest 20. ----

FIRST_BULK_ID=""
for i in $(seq 1 22); do
  ID=$("$MESA" live board push --quiet --title "bulk $i" "body $i" | jq -r .id)
  [ "$i" = "1" ] && FIRST_BULK_ID="$ID"
done
run 0 "$MESA" live board list --limit 100
[ "$(jqs 'length')" = "20" ] ||
  fail "live board list: the poll windows to the newest 20, got $(jqs 'length')"
[ "$(jqs '.[0].title')" = "bulk 3" ] || fail "live board list: oldest of the newest-20 window"
[ "$(jqs '.[-1].title')" = "bulk 22" ] || fail "live board list: the newest push is last"
run 0 "$MESA" live board show
[ "$(jqs .title)" = "bulk 22" ] || fail "each push replaces what is showing"
# Nothing was pruned to get that window: the very first of the 22 still
# resolves by id, even though the poll's own list no longer carries it.
run 0 "$MESA" live board show "$FIRST_BULK_ID"
[ "$(jqs .title)" = "bulk 1" ] ||
  fail "live board push no longer prunes — board 1 of 22 should still resolve, got $(jqs .title)"
ok "live board push keeps every board pushed (22 pushed, 22 kept); only the poll's own list windows to the newest 20"

# ---- clear: the delete echo ----

# 30 boards survive to this point — the six ordinary pushes above, the
# repushed copy (mesa task 1548), the CAP board, and the 22-board bulk loop — since nothing was ever pruned
# (mesa task 1448): `clear`'s echo must carry every one of them, not just
# the newest twenty the poll would have shown.
run 0 "$MESA" live board clear
[ "$(jqs 'length')" = "30" ] || fail "live board clear: the echo must carry every destroyed board, got $(jqs 'length')"
jq -e 'map(has("body")) | any | not' <<<"$STDOUT" >/dev/null ||
  fail "live board clear: the echo is bodiless, like every other board listing"
run 0 "$MESA" live board list
[ "$STDOUT" = "[]" ] || fail "live board clear: nothing survives"
run 1 "$MESA" live board show
[ "$(jqe .error.code)" = "not_found" ] || fail "live board show with none pushed: error.code"
run 0 "$MESA" live board clear --quiet
[ "$STDOUT" = "[]" ] || fail "live board clear on an empty whiteboard: an empty echo, not an error"
ok "live board clear: echoes the destroyed boards (the delete-echo safety floor) and is empty-safe"

# ---- a board across conversations (mesa task 1548) ----
#
# `show <id>` reads a past conversation's board with no live session at all;
# `repush <id>` copies it into the conversation that is live now.

SESS_A=$("$MESA" live status | jq -r .id)
X_ID=$("$MESA" live board push --quiet --title "Old plan" 'the archived disk hogs' | jq -r .id)
run 0 "$MESA" live stop >/dev/null
run 1 "$MESA" live board show
[ "$(jqe .error.code)" = "not_found" ] || fail "board show with no id and no live session: not_found"
run 0 "$MESA" live board show "$X_ID"
[ "$(jqs .session_id)" = "$SESS_A" ] || fail "board show <id> with no live session: session_id, got $STDOUT"
[ "$(jqs .body)" = "the archived disk hogs" ] || fail "board show <id> with no live session: body"
run 1 "$MESA" live board repush "$X_ID"
[ "$(jqe .error.code)" = "not_found" ] || fail "board repush with no live session: not_found"
run 0 "$MESA" live start --no-agent
SESS_B=$(jqs .id)
[ "$SESS_B" != "$SESS_A" ] || fail "a second conversation must be a new session"
run 0 "$MESA" live board show "$X_ID"
[ "$(jqs .session_id)" = "$SESS_A" ] || fail "board show <id> from another session: A's session_id, got $STDOUT"
run 0 "$MESA" live board repush "$X_ID"
[ "$(jqs .session_id)" = "$SESS_B" ] || fail "board repush: the copy lands in session B, got $STDOUT"
[ "$(jqs .id)" != "$X_ID" ] || fail "board repush: a new board id"
[ "$(jqs .title)" = "Old plan" ] && [ "$(jqs .body)" = "the archived disk hogs" ] ||
  fail "board repush: same title and body, got $STDOUT"
run 0 "$MESA" live board show "$X_ID"
[ "$(jqs .session_id)" = "$SESS_A" ] || fail "board repush leaves the original in A"
run 0 "$MESA" live board clear >/dev/null
BS=$SESS_B # the conversation the sections below run in
ok "board show/repush across conversations: show works with no live session and from another session (A's session_id); repush copies title and body into B, leaving A's board"

# ---- the render route, in DEFAULT mode ----

R_MD=$("$MESA" live board push --quiet --title "Rendered plan" '## Plan' | jq -r .id)
R_HTML=$("$MESA" live board push --quiet --kind html --file "$TMP/mockup.html" | jq -r .id)
R_SVG=$("$MESA" live board push --quiet --workflow "$DIA" | jq -r .id)
R_IMG=$("$MESA" live board push --quiet --image "$TMP/shot.png" | jq -r .id)

PORT=$(free_port)
BASE="http://127.0.0.1:$PORT"
"$MESA" serve --port "$PORT" >"$TMP/serve13.log" 2>&1 &
SERVER_PID=$!
for _ in $(seq 1 50); do
  curl -sf "$BASE/api/live" >/dev/null 2>&1 && break
  sleep 0.1
done
curl -sf "$BASE/api/live" >/dev/null ||
  fail "server did not start for section 13 (log: $(cat "$TMP/serve13.log"))"

# The board history rides on the page's existing poll — bodiless, no second
# route to fetch it from.
BODY=$(curl -s "$BASE/api/live")
[ "$(jqb '.boards | length')" = "4" ] || fail "GET /api/live: boards must carry the history"
jq -e '.boards | map(has("body")) | any | not' <<<"$BODY" >/dev/null ||
  fail "GET /api/live: the boards in the poll must be bodiless"
[ "$(jqb '.boards[-1].id')" = "$R_IMG" ] || fail "GET /api/live: the last board is the one showing"
ok "GET /api/live: LiveState.boards is the whole history, oldest first and bodiless — no second poll route"

# CSP_EXPECTED is the artifact render route's policy, byte for byte: the two
# routes share one constant precisely so they cannot drift.
CSP_EXPECTED="default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data:; font-src data:; media-src data:; form-action 'none'; base-uri 'none'; frame-ancestors 'self'; sandbox allow-scripts"

board_headers() { # board_headers <base> <id> -> $TMP/bh, STATUS
  STATUS=$(curl -s -o "$TMP/bbody" -D "$TMP/bh" -w '%{http_code}' "$1/api/live/boards/$2/render")
}
header_of() { grep -i "^$1:" "$TMP/bh" | head -1 | cut -d' ' -f2- | tr -d '\r'; }

check_board_render() { # check_board_render <base> <label>
  local base=$1 label=$2

  board_headers "$base" "$R_MD"
  [ "$STATUS" = "200" ] || fail "$label: markdown render expected 200, got $STATUS"
  [ "$(header_of content-type)" = "text/markdown; charset=utf-8" ] ||
    fail "$label: markdown Content-Type is $(header_of content-type)"
  [ "$(header_of x-content-type-options)" = "nosniff" ] || fail "$label: markdown nosniff"
  grep -qi '^content-disposition: inline;' "$TMP/bh" || fail "$label: markdown must be inline"
  [ "$(cat "$TMP/bbody")" = "## Plan" ] || fail "$label: markdown body must be byte-identical"

  board_headers "$base" "$R_HTML"
  [ "$(header_of content-type)" = "text/html; charset=utf-8" ] ||
    fail "$label: html Content-Type is $(header_of content-type)"
  [ "$(header_of content-security-policy)" = "$CSP_EXPECTED" ] ||
    fail "$label: the html CSP must be the artifact policy verbatim, got $(header_of content-security-policy)"
  [ "$(header_of x-content-type-options)" = "nosniff" ] || fail "$label: html nosniff"
  # An html board is its stored bytes followed by the zero-specificity theme
  # defaults style, the key relay (mesa task 1599) and the theme relay (naru
  # task 1792) and nothing else: the prefix is byte-identical, the tail holds
  # exactly two inline scripts, the key relay posting keydowns to the parent
  # and then the theme relay applying --naru-* variables and announcing
  # board-ready.
  local html_len
  html_len=$(wc -c <"$TMP/mockup.html" | tr -d ' ')
  # head | cmp, not `cmp -n`: macOS's cmp -n reports EOF on a file of exactly
  # that length, failing a correct body.
  head -c "$html_len" "$TMP/bbody" | cmp -s - "$TMP/mockup.html" ||
    fail "$label: the html body must start with the stored bytes"
  RELAY_TAIL=$(tail -c +"$((html_len + 1))" "$TMP/bbody")
  case "$RELAY_TAIL" in
  *"<script>"*"naru:'board-key'"*"</script>"*"<script>"*"naru!=='board-theme'"*"board-ready"*"</script>") ;;
  *) fail "$label: the html body must end with the key relay then the theme relay script, got: $RELAY_TAIL" ;;
  esac
  [ "$(grep -o '<script>' <<<"$RELAY_TAIL" | wc -l | tr -d ' ')" = "3" ] ||
    fail "$label: exactly three relay scripts (key, view, theme)"

  board_headers "$base" "$R_SVG"
  [ "$(header_of content-type)" = "image/svg+xml; charset=utf-8" ] ||
    fail "$label: diagram Content-Type is $(header_of content-type)"
  [ "$(header_of content-security-policy)" = "$CSP_EXPECTED" ] ||
    fail "$label: the diagram CSP must be the artifact policy verbatim"

  board_headers "$base" "$R_IMG"
  [ "$(header_of content-type)" = "image/png" ] ||
    fail "$label: image Content-Type must be the allowlisted mime, got $(header_of content-type)"
  [ "$(header_of x-content-type-options)" = "nosniff" ] || fail "$label: image nosniff"
  grep -qi '^content-disposition: inline;' "$TMP/bh" || fail "$label: image must be inline"
  cmp -s "$TMP/bbody" "$TMP/shot.png" ||
    fail "$label: the image must come back as the file's own bytes, decoded"

  board_headers "$base" 999999
  [ "$STATUS" = "404" ] || fail "$label: an unknown board must be 404, got $STATUS"
  [ "$(jq -r .error.code <"$TMP/bbody")" = "not_found" ] || fail "$label: unknown board error.code"
}

check_board_render "$BASE" "render (default mode)"
ok "GET /api/live/boards/{id}/render: markdown/html/diagram/image each with their own type, nosniff and inline, the artifact CSP on the two document kinds, byte-identical bodies (the html board's stored bytes followed by the key relay script, mesa task 1599, and the theme relay script, naru task 1792), 404 for an unknown board"

# There is no route that writes a caller's board content: boards are pushed
# by the CLI and read by the browser. The one POST on the collection starts a
# blank board from nothing the caller sends (mesa task 1580, checked below), so
# here only the Content-Type gate is asserted: a form post is refused.
STATUS=$(curl -s -o "$TMP/bbody" -w '%{http_code}' -X POST \
  -d 'kind=markdown&body=from the network' "$BASE/api/live/boards")
[ "$STATUS" = "415" ] ||
  fail "a non-JSON POST to /api/live/boards must be refused, got $STATUS"
STATUS=$(curl -s -o /dev/null -w '%{http_code}' -X DELETE -H 'Content-Type: application/json' \
  "$BASE/api/live/boards/$R_MD")
[ "$STATUS" != "200" ] || fail "there must be no DELETE board route, got $STATUS"
[ "$("$MESA" live board list | jq 'length')" = "4" ] ||
  fail "an HTTP write must not have changed the whiteboard"
ok "no POST/DELETE board route exists: the CLI is the only writer"

# ---- ink: the person's pen on a board, riding on their next turn (task 1353) ----
#
# A user turn may carry the whiteboard flattened with the person's ink — a
# base64 PNG and the board it was drawn on. The PNG is written beside the db
# (here MESA_LIVE_INK_DIR), byte-identical, and `listen` hands the agent its
# path. Every rule refuses before anything is written.
printf '\x89PNG\r\n\x1a\nmesa-live-ink' > "$TMP/ink.png"
INK_B64=$(base64 < "$TMP/ink.png" | tr -d '\n')
api 201 POST "/api/live/utterance" \
  "{\"text\":\"look at what I circled\",\"ink\":{\"board_id\":$R_MD,\"png_base64\":\"$INK_B64\"}}"
INK_TURN=$(jqb .id)
INK_PATH=$(jqb .image_path)
[ "$(jqb .role)" = "user" ] || fail "ink utterance: role must be user"
[ "$(jqb .board_id)" = "$R_MD" ] || fail "ink utterance: board_id must be the board drawn on"
[ "$INK_PATH" = "$TMP/live-ink/$BS/$INK_TURN.png" ] ||
  fail "ink utterance: the PNG lands at <ink dir>/<session>/<turn>.png, got $INK_PATH"
cmp -s "$INK_PATH" "$TMP/ink.png" || fail "ink utterance: the written PNG must be byte-identical"
api 201 POST "/api/live/utterance" '{"text":"no pen this time"}'
PLAIN_TURN=$(jqb .id)
[ "$(jqb .image_path)" = "null" ] || fail "a plain utterance carries no image_path"
[ "$(jqb .board_id)" = "null" ] || fail "a plain utterance carries no board_id"
ok "POST /api/live/utterance with ink: 201, the PNG written byte-identical at <ink dir>/<session>/<turn>.png with image_path + board_id on the turn; a plain turn carries null for both"

# listen prints both automatically, and --quiet keeps them (bounded pointers).
run 0 "$MESA" live listen --wait 1
[ "$(jqs .id)" = "$INK_TURN" ] || fail "live listen: the ink turn first"
[ "$(jqs .image_path)" = "$INK_PATH" ] || fail "live listen: must print image_path"
[ "$(jqs .board_id)" = "$R_MD" ] || fail "live listen: must print board_id"
run 0 "$MESA" live listen --quiet --wait 1
[ "$(jqs .id)" = "$PLAIN_TURN" ] || fail "live listen --quiet: the plain turn next"
jq -e 'has("image_path") and has("board_id") and (has("text") | not)' <<<"$STDOUT" >/dev/null ||
  fail "live listen --quiet must keep image_path and board_id and drop text: $STDOUT"
ok "live listen: prints image_path and board_id; --quiet keeps both and drops text alone"

# Every refusal is 422 validation, writes no turn and no file.
ink_files() { find "$TMP/live-ink" -type f | wc -l | tr -d ' '; }
FILES_BEFORE=$(ink_files)
TURNS_BEFORE=$("$MESA" live turns | jq 'length')
api 422 POST "/api/live/utterance" \
  "{\"text\":\"bad\",\"ink\":{\"board_id\":$R_MD,\"png_base64\":\"!!not base64!!\"}}"
[ "$(jqb .error.code)" = "validation" ] || fail "ink with bad base64: error.code"
GIF_B64=$(printf 'GIF89a not a png' | base64 | tr -d '\n')
api 422 POST "/api/live/utterance" \
  "{\"text\":\"bad\",\"ink\":{\"board_id\":$R_MD,\"png_base64\":\"$GIF_B64\"}}"
[ "$(jqb .error.code)" = "validation" ] || fail "ink that is not a PNG: error.code"
grep -q 'PNG' <<<"$BODY" || fail "ink that is not a PNG: the message must say PNG"
api 422 POST "/api/live/utterance" \
  "{\"text\":\"bad\",\"ink\":{\"board_id\":999999,\"png_base64\":\"$INK_B64\"}}"
[ "$(jqb .error.code)" = "validation" ] || fail "ink on an unknown board: error.code"
# One byte over the cap, read out of the source: still 422 JSON, never axum's
# bare 413 — the utterance route's body limit sits above the cap.
INK_MAX=$(grep -Eo 'pub const LIVE_INK_MAX: usize = [0-9]+ \* [0-9]+ \* [0-9]+' src/core/store.rs |
  grep -Eo '[0-9]+ \* [0-9]+ \* [0-9]+$')
[ -n "$INK_MAX" ] || fail "could not read LIVE_INK_MAX from src/core/store.rs"
INK_MAX=$((INK_MAX))
{ printf '\x89PNG\r\n\x1a\n'; head -c $((INK_MAX - 7)) /dev/zero; } > "$TMP/ink-big.png"
{ printf '{"text":"too big","ink":{"board_id":%s,"png_base64":"' "$R_MD"
  base64 < "$TMP/ink-big.png" | tr -d '\n'
  printf '"}}'; } > "$TMP/ink-big.json"
raw POST "/api/live/utterance" -H 'Content-Type: application/json' --data-binary "@$TMP/ink-big.json"
[ "$STATUS" = "422" ] || fail "ink one byte over LIVE_INK_MAX: expected 422, got $STATUS"
[ "$(jqb .error.code)" = "validation" ] || fail "ink over the cap: error.code (still JSON)"
# A board another conversation owns is refused like an unknown one. There is
# only ever one live session, so the foreign board is planted on the oldest
# (ended) session directly.
if command -v sqlite3 >/dev/null; then
  FOREIGN=$(sqlite3 "$MESA_DB" \
    "INSERT INTO live_boards (session_id, kind, body, created_at)
       VALUES ((SELECT MIN(id) FROM live_sessions), 'markdown', 'elsewhere', datetime('now'));
     SELECT last_insert_rowid();")
  api 422 POST "/api/live/utterance" \
    "{\"text\":\"bad\",\"ink\":{\"board_id\":$FOREIGN,\"png_base64\":\"$INK_B64\"}}"
  [ "$(jqb .error.code)" = "validation" ] || fail "ink on another conversation's board: error.code"
else
  echo "skip: sqlite3 is not installed — the foreign-board ink case needs it"
fi
[ "$("$MESA" live turns | jq 'length')" = "$TURNS_BEFORE" ] ||
  fail "a refused ink must write no turn"
[ "$(ink_files)" = "$FILES_BEFORE" ] || fail "a refused ink must write no file"
ok "ink refusals are 422 validation writing nothing: bad base64, not a PNG, an unknown board, another conversation's board, and one byte over LIVE_INK_MAX (JSON, not a bare 413)"

# ---- pasted images: a picture the person pastes into the capture box, with
# no board at all (mesa task 1475) ----
printf '\x89PNG\r\n\x1a\nmesa-live-pasted' > "$TMP/pasted.png"
PASTED_B64=$(base64 < "$TMP/pasted.png" | tr -d '\n')
api 201 POST "/api/live/utterance" \
  "{\"text\":\"look at this\",\"image\":{\"png_base64\":\"$PASTED_B64\"}}"
IMAGE_TURN=$(jqb .id)
IMAGE_PATH=$(jqb .image_path)
[ "$(jqb .role)" = "user" ] || fail "pasted image: role must be user"
[ "$(jqb .board_id)" = "null" ] || fail "pasted image: board_id must be null"
[ "$IMAGE_PATH" = "$TMP/live-ink/$BS/$IMAGE_TURN.png" ] ||
  fail "pasted image: the PNG lands at <ink dir>/<session>/<turn>.png, got $IMAGE_PATH"
cmp -s "$IMAGE_PATH" "$TMP/pasted.png" || fail "pasted image: the written PNG must be byte-identical"
ok "POST /api/live/utterance with image: 201, the PNG written byte-identical at <ink dir>/<session>/<turn>.png, image_path set and board_id null"

# A pasted image may ride with no text at all — a person may paste only a
# picture — unlike every other user turn.
api 201 POST "/api/live/utterance" "{\"text\":\"\",\"image\":{\"png_base64\":\"$PASTED_B64\"}}"
[ "$(jqb .text)" = "" ] || fail "an image turn's text may be empty"
[ "$(jqb .board_id)" = "null" ] || fail "an empty-text image turn must still carry no board_id"
ok "an image utterance with empty text is accepted — a plain turn's own empty-text rule is untouched"

FILES_BEFORE=$(ink_files)
TURNS_BEFORE=$("$MESA" live turns | jq 'length')
# ink and image are mutually exclusive: both on one turn is 422 before either
# is decoded.
api 422 POST "/api/live/utterance" \
  "{\"text\":\"both\",\"ink\":{\"board_id\":$R_MD,\"png_base64\":\"$INK_B64\"},\"image\":{\"png_base64\":\"$PASTED_B64\"}}"
[ "$(jqb .error.code)" = "validation" ] || fail "ink and image on one turn: error.code"
api 422 POST "/api/live/utterance" \
  "{\"text\":\"bad\",\"image\":{\"png_base64\":\"$GIF_B64\"}}"
[ "$(jqb .error.code)" = "validation" ] || fail "a pasted image that is not a PNG: error.code"
api 422 POST "/api/live/utterance" \
  "{\"text\":\"bad\",\"image\":{\"png_base64\":\"!!not base64!!\"}}"
[ "$(jqb .error.code)" = "validation" ] || fail "a pasted image with bad base64: error.code"
[ "$("$MESA" live turns | jq 'length')" = "$TURNS_BEFORE" ] ||
  fail "a refused image must write no turn"
[ "$(ink_files)" = "$FILES_BEFORE" ] || fail "a refused image must write no file"
ok "image refusals are 422 validation writing nothing: ink+image together, a non-PNG image, and bad base64"

# keep: --task attaches the newest ink beside the board; --project refuses a
# board with ink and names --task; a board with no ink keeps as before.
api 201 POST "/api/live/utterance" \
  "{\"text\":\"and this\",\"ink\":{\"board_id\":$R_MD,\"png_base64\":\"$INK_B64\"}}"
INK_TASK=$("$MESA" task create "$PROJ" "Ink gate task" | jq -r .id)
run 0 "$MESA" live board keep --id "$R_MD" --task "$INK_TASK"
[ "$(jqs .filename)" = "Rendered plan.md" ] || fail "board keep with ink: the board is attached as before"
[ "$(jqs .ink.filename)" = "Rendered plan-ink.png" ] ||
  fail "board keep with ink: the ink is <name>-ink.png, got $(jqs .ink.filename)"
[ "$(jqs .ink.size_bytes)" = "$(wc -c < "$TMP/ink.png" | tr -d ' ')" ] ||
  fail "board keep with ink: the ink attachment is the PNG's own bytes"
[ "$(jqs .ink.author)" = "naru-live" ] || fail "board keep with ink: author"
[ "$("$MESA" attachment list "$INK_TASK" | jq 'length')" = "2" ] ||
  fail "board keep with ink: the board and its ink, two attachments"
run 1 "$MESA" live board keep --id "$R_MD" --project "$PROJ"
[ "$(jqe .error.code)" = "validation" ] || fail "board keep --project on an inked board: error.code"
grep -q -- '--task' <<<"$STDERR" || fail "board keep --project on an inked board: must name --task"
run 0 "$MESA" live board keep --id "$R_IMG" --task "$INK_TASK"
jq -e 'has("ink") | not' <<<"$STDOUT" >/dev/null ||
  fail "board keep on a board with no ink must print the attachment exactly as before"
ok "live board keep: --task attaches the newest ink as <name>-ink.png under an added \`ink\` key; --project refuses an inked board naming --task; an uninked board keeps exactly as before"

kill "$SERVER_PID" 2>/dev/null || true
wait "$SERVER_PID" 2>/dev/null || true
SERVER_PID=

# ---- the same headers under --lan ----
#
# Plain guard in both modes, identical headers in both: what makes an
# agent-written document safe to render is the CSP, not who asked for it, so
# the answer must not vary with the mode mesa is running in.
LAN_PORT=$(free_port)
LAN_BASE="http://127.0.0.1:$LAN_PORT"
"$MESA" serve --lan --port "$LAN_PORT" >"$TMP/lan13.log" 2>&1 &
LAN_PID=$!
for _ in $(seq 1 50); do
  curl -sf "$LAN_BASE/api/live" >/dev/null 2>&1 && break
  sleep 0.1
done
curl -sf "$LAN_BASE/api/live" >/dev/null ||
  fail "LAN server did not start for section 13 (log: $(cat "$TMP/lan13.log"))"

check_board_render "$LAN_BASE" "render (--lan)"
ok "--lan: the render route answers with the identical header set, CSP included — the sandbox is the defense, not the caller's identity"

kill "$LAN_PID" 2>/dev/null || true
wait "$LAN_PID" 2>/dev/null || true
LAN_PID=

# ---- ending the conversation: the render route keeps answering (mesa task
# 1448), the live surface does not ----
#
# A board is scoped to its conversation for the LIVE surface — `GET
# /api/live`'s poll and the CLI's `live board` group, both of which operate
# on THE current session and answer accordingly once there is none. The
# render route is different: as of mesa task 1448 it answers a board's bytes
# identically whether the session is live or has ended, because a caller
# looking up a past session's whiteboards needs the one route that hands out
# bytes at all to keep working. The row itself survives an `ended` exactly as
# a turn's does; this was already true, and the render route now says so too.
"$MESA" serve --port "$PORT" >"$TMP/serve13b.log" 2>&1 &
SERVER_PID=$!
for _ in $(seq 1 50); do
  curl -sf "$BASE/api/live" >/dev/null 2>&1 && break
  sleep 0.1
done
curl -sf "$BASE/api/live" >/dev/null ||
  fail "server did not restart for the end-of-conversation check (log: $(cat "$TMP/serve13b.log"))"

board_headers "$BASE" "$R_HTML"
[ "$STATUS" = "200" ] || fail "the board must still render while the conversation is live, got $STATUS"
BEFORE_STOP_BODY=$(cat "$TMP/bbody")

run 0 "$MESA" live stop
[ "$(jqs .status)" = "ended" ] || fail "live stop: status must be ended"

for id in "$R_MD" "$R_HTML" "$R_SVG" "$R_IMG"; do
  board_headers "$BASE" "$id"
  [ "$STATUS" = "200" ] ||
    fail "after live stop: board $id must still render, got $STATUS"
done
board_headers "$BASE" "$R_HTML"
[ "$(cat "$TMP/bbody")" = "$BEFORE_STOP_BODY" ] ||
  fail "after live stop: the render route's body must be byte-identical to before"
api 200 GET "/api/live"
[ "$(jqb .session)" = "null" ] || fail "after live stop: the page is idle again"
[ "$(jqb '.boards | length')" = "0" ] || fail "after live stop: no boards ride in the poll"
run 1 "$MESA" live board list
[ "$(jqe .error.code)" = "not_found" ] || fail "after live stop: live board list is not_found"
ok "ending the conversation closes the LIVE whiteboard surface — the poll carries no boards, the CLI is not_found — but the render route answers every board byte-identically to before: nothing outlives the conversation unless \`keep\` promotes it EXCEPT the render route and the whole-history route, mesa task 1448"

# ---- looking up a past session's whiteboards (mesa task 1448) ----
#
# `clear` (above) wiped everything this session had pushed before this point,
# so exactly the four boards pushed for the render-route section survive:
# R_MD, R_HTML, R_SVG, R_IMG, in that order, each bodiless, R_MD carrying the
# two ink turns drawn on it (INK_TURN and the later "and this" one).
HIST=$(curl -s "$BASE/api/live/sessions/$BS/boards")
[ "$(jq 'length' <<<"$HIST")" = "4" ] ||
  fail "GET /api/live/sessions/{id}/boards: expected 4 boards, got $(jq 'length' <<<"$HIST")"
[ "$(jq -r '.[0].id' <<<"$HIST")" = "$R_MD" ] || fail "boards history: oldest first"
[ "$(jq -r '.[-1].id' <<<"$HIST")" = "$R_IMG" ] || fail "boards history: newest last"
jq -e 'map(has("body")) | any | not' <<<"$HIST" >/dev/null || fail "boards history: bodiless"
[ "$(jq -r '.[0].ink | length' <<<"$HIST")" = "2" ] ||
  fail "boards history: R_MD's board must carry its two ink turns"
[ "$(jq -r '.[0].ink[0].available' <<<"$HIST")" = "true" ] || fail "boards history: ink available"
[ "$(jq -r '.[1].ink | length' <<<"$HIST")" = "0" ] || fail "boards history: R_HTML has no ink"
STATUS=$(curl -s -o /dev/null -w '%{http_code}' "$BASE/api/live/sessions/999999/boards")
[ "$STATUS" = "404" ] || fail "boards history: an unknown session must be 404, got $STATUS"
ok "GET /api/live/sessions/{id}/boards: a past session's whole history, oldest first, bodiless, each with its ink; 404 for an unknown session"

INK_TURN_ID=$(jq -r '.[0].ink[0].turn_id' <<<"$HIST")
curl -s -o "$TMP/ink-fetched.png" "$BASE/api/live/turns/$INK_TURN_ID/ink"
cmp -s "$TMP/ink-fetched.png" "$TMP/ink.png" ||
  fail "GET /api/live/turns/{id}/ink: bytes must be byte-identical to the ink pushed"
STATUS=$(curl -s -o /dev/null -w '%{http_code}' "$BASE/api/live/turns/$PLAIN_TURN/ink")
[ "$STATUS" = "404" ] || fail "GET /api/live/turns/{id}/ink: a turn with no ink must be 404, got $STATUS"
STATUS=$(curl -s -o /dev/null -w '%{http_code}' "$BASE/api/live/turns/999999/ink")
[ "$STATUS" = "404" ] || fail "GET /api/live/turns/{id}/ink: an unknown turn must be 404, got $STATUS"
ok "GET /api/live/turns/{id}/ink: the ink PNG byte-identical to what was pushed; 404 for a turn with no ink or an unknown one"

# ---- the global history (naru task 1735) ----
#
# Boards outlive their session in one global, paged history. The previous
# session has ended (so its boards must still list); a fresh one adds twelve
# more so the default page of 10 has something older to say `has_more` about.
api 200 GET "/api/live/boards?limit=100"
OLD_COUNT=$(jqb '.boards | length')
[ "$OLD_COUNT" -ge 4 ] || fail "GET /api/live/boards: the ended session's boards must still list, got $OLD_COUNT"
[ "$(jqb '.boards | map(.id) | index('"$R_MD"') != null')" = "true" ] ||
  fail "GET /api/live/boards: the ended session's board $R_MD must be listed"
jq -e '.boards | map(has("body")) | any | not' <<<"$BODY" >/dev/null || fail "GET /api/live/boards: bodiless"
run 0 "$MESA" live start --no-agent
for i in $(seq 1 12); do
  run 0 "$MESA" live board push --quiet --title "hist $i" "history board $i"
done
HIST_NEWEST=$(jqs .id)
api 200 GET "/api/live/boards"
[ "$(jqb '.boards | length')" = "10" ] || fail "GET /api/live/boards: the default page is the 10 newest, got $(jqb '.boards | length')"
[ "$(jqb .has_more)" = "true" ] || fail "GET /api/live/boards: has_more must be true with older boards beyond the page"
[ "$(jqb '.boards[0].id')" = "$HIST_NEWEST" ] || fail "GET /api/live/boards: newest first"
jq -e '.boards | [.[].id] == ([.[].id] | sort | reverse)' <<<"$BODY" >/dev/null || fail "GET /api/live/boards: ids strictly descending"
CURSOR=$(jqb '.boards[-1].id')
api 200 GET "/api/live/boards?before=$CURSOR&limit=3"
[ "$(jqb '.boards | length')" = "3" ] || fail "GET /api/live/boards?before: limit 3"
[ "$(jqb '.boards | map(.id < '"$CURSOR"') | all')" = "true" ] || fail "GET /api/live/boards?before: only older boards"
api 200 GET "/api/live/boards?limit=1000"
[ "$(jqb '.has_more')" = "false" ] || fail "GET /api/live/boards: limit clamps to 100 and reaches the oldest"
# Pin the oldest board, which falls outside the default page.
OLDEST=$(jqb '.boards[-1].id')
api 200 POST "/api/live/boards/$OLDEST/pin" '{"pinned":true}'
STAMP=$(jqb .pinned_at)
[ "$STAMP" != "null" ] || fail "pin: pinned_at must be stamped"
api 200 POST "/api/live/boards/$OLDEST/pin" '{"pinned":true}'
[ "$(jqb .pinned_at)" = "$STAMP" ] || fail "pin: re-pinning keeps the original stamp"
api 200 GET "/api/live/boards"
[ "$(jqb '.pinned | map(.id) | index('"$OLDEST"') != null')" = "true" ] ||
  fail "pinned board $OLDEST must be listed though outside the page"
[ "$(jqb '.boards | map(.id) | index('"$OLDEST"') == null')" = "true" ] || fail "the pinned board is outside the default page"
run 0 "$MESA" live board pin "$OLDEST" --undo --quiet
[ "$(jqs .pinned_at)" = "null" ] || fail "live board pin --undo: pinned_at must clear"
api 200 GET "/api/live/boards"
[ "$(jqb '.pinned | length')" = "0" ] || fail "unpinned: nothing pinned"
api 404 POST "/api/live/boards/999999/pin" '{"pinned":true}'
run 0 "$MESA" live board pin "$OLDEST" --quiet
[ "$(jqs 'has("body")')" = "false" ] || fail "live board pin --quiet drops the body"
[ "$(jqs .pinned_at)" != "null" ] || fail "live board pin: stamps"
run 0 "$MESA" live board pin "$OLDEST" --undo --quiet
STATUS=$(curl -s -o /dev/null -w '%{http_code}' -d '{"pinned":true}' "$BASE/api/live/boards/$OLDEST/pin")
[ "$STATUS" = "415" ] || [ "$STATUS" = "403" ] || [ "$STATUS" = "400" ] || fail "pin without a JSON Content-Type must be refused, got $STATUS"
run 0 "$MESA" live stop
api 200 GET "/api/live/boards"
[ "$(jqb '.boards | length')" = "10" ] || fail "the history survives the session ending"
ok "GET /api/live/boards: global history across ended and live sessions, 10 newest by default with has_more, a before cursor, a pinned board listed outside the page, idempotent pin/unpin over HTTP and CLI, 404 unknown, Content-Type gate"

kill "$SERVER_PID" 2>/dev/null || true
wait "$SERVER_PID" 2>/dev/null || true
SERVER_PID=

# =====================================================================
# 14. Live memory v2 (mesa task 1147): the notebook and the archive
# =====================================================================
#
# The numbers are read out of the source rather than hardcoded, the way
# section 11 reads LIVE_SUMMARY_MAX.
NB_BUDGET=$(grep -Eo 'pub const LIVE_NOTEBOOK_BUDGET_WORDS: usize = [0-9]+' src/core/live.rs |
  grep -Eo '[0-9]+$')
NB_DECAY=$(grep -Eo 'pub const LIVE_NOTEBOOK_DECAY_SESSIONS: i64 = [0-9]+' src/core/live.rs |
  grep -Eo '[0-9]+$')
NB_ENTRY_MAX=$(grep -Eo 'pub const LIVE_NOTEBOOK_ENTRY_MAX: usize = [0-9]+' src/core/live.rs |
  grep -Eo '[0-9]+$')
[ -n "$NB_BUDGET" ] && [ -n "$NB_DECAY" ] && [ -n "$NB_ENTRY_MAX" ] ||
  fail "could not read the notebook constants from src/core/live.rs"
[ "$NB_BUDGET" = "1000" ] && [ "$NB_ENTRY_MAX" = "600" ] ||
  fail "this section's arithmetic assumes a 1000-word budget and a 600-char entry; update it with the constants"

words() { printf 'w%.0s ' $(seq 1 "$1") | sed 's/ $//'; } # N single-letter words

# ---- list: section 11's entry is STILL ACTIVE — sections 11-13 ended well
#      over N conversations after it was written, which since mesa task 1337
#      makes it a retirement candidate for the dream pass, never retires it
#      on its own. Deleted here by hand (what a dream deciding it is a
#      one-off would do), with anything else still active, so the sections
#      below start from an empty notebook; --quiet refused on the two
#      arrays ----
run 0 "$MESA" live memory list
[ "$(jqs type)" = "array" ] || fail "live memory list: bare array"
[ "$(jqs 'map(.id) | index('"$NOTE_ID"')')" != "null" ] ||
  fail "live memory list: section 11's entry #$NOTE_ID must still be active, unused for $NB_DECAY+ conversations or not (got $STDOUT)"
[ "$(jqs 'map(select(.id == '"$NOTE_ID"'))[0].retired_at')" = "null" ] ||
  fail "section 11's entry #$NOTE_ID must not be retired"
for id in $(jqs '.[].id'); do
  run 0 "$MESA" live memory delete --quiet "$id"
done
run 0 "$MESA" live memory show "$NOTE_ID"
[ "$(jqs .retired_reason)" = "deleted" ] || fail "section 11's entry is retired by the explicit delete"
PLAIN=$("$MESA" live memory list)
run 0 "$MESA" live memory list --quiet
[ "$STDOUT" = "$PLAIN" ] || fail "live memory list --quiet: output must equal the plain one"
# `--quiet` before the words is accepted and ignored (a final one: see the
# search section below, where the words have hits).
PLAIN=$("$MESA" live memory search pelican)
run 0 "$MESA" live memory search --quiet pelican
[ "$STDOUT" = "$PLAIN" ] || fail "live memory search --quiet: accepted and ignored"
run 2 "$MESA" live memory search
[ "$(jqe .error.code)" = "usage" ] || fail "live memory search with no words: usage"
ok "live memory list/search: bare arrays; --quiet is an accepted no-op on both"

# ---- delete below the floor: any edit is allowed, and the row is retired,
#      not destroyed ----
run 0 "$MESA" live memory list
[ "$(jqs length)" = "0" ] || fail "the active notebook must be empty here (got $(jqs length))"
run 0 "$MESA" live memory add "DELETE-MARKER: a small entry to remove."
D1=$(jqs .id)
run 0 "$MESA" live memory delete "$D1"
[ "$(jqs .id)" = "$D1" ] || fail "live memory delete: echoes the row"
[ "$(jqs .retired_reason)" = "deleted" ] || fail "live memory delete: retired_reason"
[ "$(jqs .retired_at)" != "null" ] || fail "live memory delete: retired_at stamped"
[ "$(jqs .body)" = "DELETE-MARKER: a small entry to remove." ] ||
  fail "live memory delete: the full record is echoed"
run 0 "$MESA" live memory list
[ "$(jqs 'map(.id) | index('"$D1"')')" = "null" ] ||
  fail "a retired entry must leave the active list"
run 0 "$MESA" live memory list --all
[ "$(jqs 'map(select(.id == '"$D1"'))[0].retired_reason')" = "deleted" ] ||
  fail "list --all must show the retired row with its reason"
run 0 "$MESA" live memory show "$D1"
[ "$(jqs .retired_reason)" = "deleted" ] || fail "show reads a retired row"
run 1 "$MESA" live memory delete "$D1"
[ "$(jqe .error.code)" = "not_found" ] || fail "deleting a retired row: not_found"
run 1 "$MESA" live memory replace "$D1" anything
[ "$(jqe .error.code)" = "not_found" ] || fail "replacing a retired row: not_found"
run 1 "$MESA" live memory delete "$NOTE_ID"
[ "$(jqe .error.code)" = "not_found" ] || fail "deleting section 11's retired row again: not_found"
ok "live memory delete: allowed below the 100-word floor; a soft delete — echoed, out of \`list\`, in \`list --all\` and \`show\`, and not_found for every later write"

# ---- add / show / --quiet / touch ----
run 0 "$MESA" live memory add Prefers short spoken replies.
A1=$(jqs .id)
[ "$(jqs .body)" = "Prefers short spoken replies." ] ||
  fail "live memory add: trailing words are joined into the body"
[ "$(jqs .retired_at)" = "null" ] || fail "a fresh entry is active"
[ "$(jqs .source_session_id)" != "null" ] ||
  fail "an entry added between conversations is dated to the newest session"
[ "$(jqs .last_used_session_id)" = "$(jqs .source_session_id)" ] ||
  fail "a fresh entry's last use is its source session"
run 0 "$MESA" live memory show "$A1"
printf '%s' "$STDOUT" >"$TMP/nb-full.json"
run 0 "$MESA" live memory show "$A1" --quiet
printf '%s' "$STDOUT" >"$TMP/nb-quiet.json"
[ "$(jqs 'has("body")')" = "false" ] || fail "live memory show --quiet: body must be dropped"
jq -e --slurpfile q "$TMP/nb-quiet.json" 'del(.body) == $q[0]' "$TMP/nb-full.json" >/dev/null ||
  fail "live memory --quiet: must be the full record minus \`body\` and nothing else"
run 0 "$MESA" live memory add --quiet "Task 42 holds the roadmap decisions."
A2=$(jqs .id)
[ "$(jqs 'has("body")')" = "false" ] || fail "live memory add --quiet: body must be dropped"
run 0 "$MESA" live memory add A note that mentions --quiet in passing.
A3=$(jqs .id)
[ "$(jqs .body)" = "A note that mentions --quiet in passing." ] ||
  fail "live memory add: --quiet typed mid-text must land in the body"
run 0 "$MESA" live memory get "$A2"
[ "$(jqs .body)" = "Task 42 holds the roadmap decisions." ] || fail "get is an alias for show"
ok "live memory add/show/get: full record by default; --quiet drops \`body\` alone; mid-text it is text"

run 1 "$MESA" live memory touch "$A1"
[ "$(jqe .error.code)" = "not_found" ] || fail "touch with no live session: not_found"
grep -q 'naru live start' <<<"$STDERR" || fail "touch with no live session must name naru live start"
run 0 "$MESA" live start --no-agent
TOUCH_SESSION=$(jqs .id)
run 0 "$MESA" live memory touch "$A1"
[ "$(jqs .last_used_session_id)" = "$TOUCH_SESSION" ] ||
  fail "touch must stamp the live session as the last use"
[ "$(jqs 'has("body")')" = "true" ] || fail "touch prints the full record"
run 0 "$MESA" live memory touch "$A1" --quiet
[ "$(jqs 'has("body")')" = "false" ] || fail "touch --quiet drops body"
run 1 "$MESA" live memory touch 999999
[ "$(jqe .error.code)" = "not_found" ] || fail "touch on an unknown id: not_found"
run 0 "$MESA" live stop >/dev/null
ok "live memory touch: not_found with no live session, stamps the live one as last use"

# ---- the entry bound ----
run 1 "$MESA" live memory add ""
[ "$(jqe .error.code)" = "validation" ] || fail "an empty entry: validation"
run 1 "$MESA" live memory add "   "
[ "$(jqe .error.code)" = "validation" ] || fail "a whitespace entry: validation"
run 1 "$MESA" live memory add "$(printf 'x%.0s' $(seq 1 $((NB_ENTRY_MAX + 1))))"
[ "$(jqe .error.code)" = "validation" ] || fail "an over-long entry: validation"
grep -q "$NB_ENTRY_MAX" <<<"$STDERR" || fail "the entry bound must name itself"
run 0 "$MESA" live memory add "$(printf 'x%.0s' $(seq 1 "$NB_ENTRY_MAX"))"
A4=$(jqs .id)
[ "$(jqs '.body | length')" = "$NB_ENTRY_MAX" ] || fail "an entry of exactly $NB_ENTRY_MAX chars is accepted"
ok "live memory add: empty is validation; the $NB_ENTRY_MAX-char bound is inclusive and names itself"

# ---- search: a turn, a summary and a note, by kind ----
run 0 "$MESA" live start --no-agent
SEARCH_SESSION=$(jqs .id)
run 0 "$MESA" live say "The pelican rule is that hooks run as one script."
PELICAN_TURN=$(jqs .id)
run 0 "$MESA" live stop >/dev/null
run 0 "$MESA" live summary set "$SEARCH_SESSION" "Decided the pelican hooks rule."
run 0 "$MESA" live memory add "pelican: hooks are one script, task 1143"
PELICAN_NOTE=$(jqs .id)
run 0 "$MESA" live memory search pelican
[ "$(jqs type)" = "array" ] || fail "search: bare array"
[ "$(jqs 'map(.kind) | sort | join(",")')" = "note,summary,turn" ] ||
  fail "search must hit the turn, the summary and the note (got $(jqs 'map(.kind)'))"
[ "$(jqs 'map(select(.kind == "turn"))[0].ref_id')" = "$PELICAN_TURN" ] || fail "search: the turn's ref_id"
[ "$(jqs 'map(select(.kind == "turn"))[0].role')" = "naru" ] || fail "search: a turn carries its role"
[ "$(jqs 'map(select(.kind == "turn"))[0].session_id')" = "$SEARCH_SESSION" ] || fail "search: session_id"
[ "$(jqs 'map(select(.kind == "summary"))[0].ref_id')" = "$SEARCH_SESSION" ] ||
  fail "search: a summary's ref_id is its session"
[ "$(jqs 'map(select(.kind == "note"))[0].ref_id')" = "$PELICAN_NOTE" ] || fail "search: the note's ref_id"
[ "$(jqs 'map(select(.kind == "note"))[0].role')" = "null" ] || fail "search: a note has no role"
[ "$(jqs 'map(select(.kind == "turn"))[0].snippet')" = "The [pelican] rule is that hooks run as one script." ] ||
  fail "search: the snippet brackets the match (got $(jqs 'map(select(.kind == "turn"))[0].snippet'))"
run 0 "$MESA" live memory search --limit 1 pelican
[ "$(jqs length)" = "1" ] || fail "search --limit caps the hits"
# A final standalone `--quiet` is the ignored flag, not a word (naru task
# 3245); `--` before the words keeps it a word, which then matches nothing.
PLAIN=$("$MESA" live memory search pelican)
[ "$PLAIN" != "[]" ] || fail "search pelican must have hits here"
run 0 "$MESA" live memory search pelican --quiet
[ "$STDOUT" = "$PLAIN" ] || fail "live memory search <words> --quiet: the final flag is ignored, not a word"
run 0 "$MESA" live memory search -- pelican --quiet
[ "$(jqs length)" = "0" ] || fail "live memory search -- <words> --quiet: kept as a word"
run 0 "$MESA" live memory search pelican --limit 1
[ "$(jqs length)" = "0" ] || fail "search: a flag typed after the words is a word (the trailing var-arg rule)"
run 0 "$MESA" live memory search pelican zzzz-no-such-word
[ "$(jqs length)" = "0" ] || fail "search: every word must match (implicit AND)"
# Quotes and operators in the words are words, never FTS syntax.
run 0 "$MESA" live memory search '"pelican" AND NOT ( OR'
[ "$(jqs type)" = "array" ] || fail "search: a query carrying quotes and operators must not error"
run 0 "$MESA" live memory search '"pelican"'
[ "$(jqs length)" = "3" ] || fail "search: a quoted word is searched with the quotes stripped"
run 1 "$MESA" live memory search '"'
[ "$(jqe .error.code)" = "validation" ] || fail "search with nothing left to search: validation"
# A retired note stays in the archive.
run 0 "$MESA" live memory search NOTE-MARKER
[ "$(jqs 'map(select(.kind == "note"))[0].ref_id')" = "$NOTE_ID" ] ||
  fail "a deleted notebook entry must still be found in the archive"
ok "live memory search: hits a turn, a summary and a note by kind with ref_id/session/role/snippet; implicit AND; quotes and operators are words"

# Clear the small entries (all below the floor) so the guard arithmetic
# below starts from an empty notebook.
for id in "$A1" "$A2" "$A3" "$A4" "$PELICAN_NOTE"; do
  run 0 "$MESA" live memory delete "$id"
done
run 0 "$MESA" live memory list
[ "$(jqs length)" = "0" ] || fail "the notebook must be empty before the guard checks"

# ---- the removal guard above the floor, and the budget ----
run 0 "$MESA" live memory add "$(words 99)"
E1=$(jqs .id)
run 0 "$MESA" live memory add "$(words 99)"
E2=$(jqs .id)
run 0 "$MESA" live memory add "$(words 99)"
E3=$(jqs .id)
# 297 words: deleting 99 is 33%, refused.
run 1 "$MESA" live memory delete "$E1"
[ "$(jqe .error.code)" = "validation" ] || fail "deleting 33% of the notebook: validation"
grep -q "99 of the notebook's 297 words" <<<"$STDERR" ||
  fail "the removal guard must name the words removed and held (got $STDERR)"
grep -q "30%" <<<"$STDERR" || fail "the removal guard must name its share"
run 0 "$MESA" live memory show "$E1"
[ "$(jqs .retired_at)" = "null" ] || fail "a refused delete must not retire the row"
# Replacing 99 words with 10 removes 89 of 297 (29.97%): allowed, in place.
run 0 "$MESA" live memory replace "$E1" "GUARD-E1 $(words 9)"
[ "$(jqs .id)" = "$E1" ] || fail "replace keeps the id"
[ "$(jqs .body)" = "GUARD-E1 $(words 9)" ] || fail "replace: the new body"
# Replacing 99 with 1 would remove 98 of 208 (47%): refused.
run 1 "$MESA" live memory replace "$E2" "one"
[ "$(jqe .error.code)" = "validation" ] || fail "a replace removing 47%: validation"
grep -q "98 of the notebook's 208 words" <<<"$STDERR" ||
  fail "the replace guard must name the words (got $STDERR)"
ok "live memory: above the 100-word floor a delete or replace removing more than 30% is validation naming the numbers; a smaller replace lands in place"

# ---- past the budget nothing is refused or retired (mesa task 1337) ----
# 208 → 307 → 406, then a live conversation relies on E2, so E1 and E3 are
# the least recently used — and still nothing goes.
run 0 "$MESA" live memory add "$(words 99)"
E4=$(jqs .id)
[ "$(jqs 'has("evicted")')" = "false" ] || fail "an add answers the plain entry, no evicted key (got $STDOUT)"
run 0 "$MESA" live memory add "$(words 99)"
E5=$(jqs .id)
run 0 "$MESA" live start --no-agent
run 0 "$MESA" live memory touch "$E2"
run 0 "$MESA" live stop >/dev/null
# 406 + 150 = 556 is not past a 1000-word budget, and an entry is capped at
# 600 characters, so three filler entries of 290 words take it to 1276 first
# (deleted again below, 18% of the notebook each, so the later arithmetic
# is unchanged); then 1276 + 150 = 1426: past the budget, and the add still
# just lands.
for i in 1 2 3; do
  run 0 "$MESA" live memory add "$(words 290)"
  eval "F$i=$(jqs .id)"
done
run 0 "$MESA" live memory add "NOBUDGET-ADD $(words 149)"
E6=$(jqs .id)
[ "$(jqs .retired_at)" = "null" ] || fail "an add past the budget is active"
[ "$(jqs 'has("evicted")')" = "false" ] || fail "an add past the budget answers the plain entry (got $STDOUT)"
run 0 "$MESA" live memory show "$E1"
[ "$(jqs .retired_at)" = "null" ] || fail "the least recently used entry must not be retired by an add past the budget"
# A replace past the budget lands the same way: E4 99 → 160 (1487). Under
# --quiet it is the entry minus body, nothing else.
run 0 "$MESA" live memory replace --quiet "$E4" "$(words 160)"
[ "$(jqs .id)" = "$E4" ] && [ "$(jqs 'has("body")')" = "false" ] || fail "replace --quiet: the entry minus body"
[ "$(jqs 'has("evicted")')" = "false" ] || fail "replace --quiet answers no evicted key (got $STDOUT)"
run 0 "$MESA" live memory add "$(words 91)"
E7=$(jqs .id)
run 0 "$MESA" live memory list
[ "$(jqs '[.[].body | split(" ") | length] | add')" = "1578" ] ||
  fail "the notebook must hold all 1578 words (got $(jqs '[.[].body | split(" ") | length] | add'))"
[ "$(jqs 'map(.id) | join(",")')" = "$E1,$E2,$E3,$E4,$E5,$F1,$F2,$F3,$E6,$E7" ] || fail "every entry stays active past the budget (got $(jqs 'map(.id)'))"
run 0 "$MESA" live memory list --all
[ "$(jqs 'map(select(.retired_reason == "evicted")) | length')" = "0" ] || fail "nothing is ever retired as evicted"
ok "live memory: past the $NB_BUDGET-word budget an add or replace just lands — no entry retired, no evicted key; the dream pass owns the budget"

# ---- retirement candidates (mesa task 1337): N ended sessions with no use
#      make an entry a candidate the dream pass decides, never retire it ----
#
# First empty the notebook, in steps the removal guard allows (<= 30% each
# while it holds 100+ words); the fillers go first (1578 -> 1288 -> 998 ->
# 708), then: 708 -> 548 -> 398 -> 299 -> 230 -> 171 -> 130
# -> 100 -> 75, then below the floor anything goes.
for id in "$F1" "$F2" "$F3"; do
  run 0 "$MESA" live memory delete "$id"
done
run 0 "$MESA" live memory delete "$E4"
run 0 "$MESA" live memory delete "$E6"
run 0 "$MESA" live memory delete "$E2"
run 0 "$MESA" live memory replace "$E3" "$(words 30)"
run 0 "$MESA" live memory replace "$E5" "$(words 40)"
run 0 "$MESA" live memory replace "$E7" "$(words 50)"
run 0 "$MESA" live memory replace "$E7" "$(words 20)"
run 0 "$MESA" live memory replace "$E5" "$(words 15)"
for id in "$E1" "$E3" "$E5" "$E7"; do
  run 0 "$MESA" live memory delete "$id"
done
run 0 "$MESA" live memory list
[ "$(jqs length)" = "0" ] || fail "the notebook must be empty before the candidate check (got $STDOUT)"
# Two small, unlike entries: under every older dream trigger, so a dream at
# a stop below can only be the crossing trigger.
run 0 "$MESA" live memory add "CAND-A: the old sandbox device is on the desk."
C1=$(jqs .id)
run 0 "$MESA" live memory add "CAND-B: prefers answers read out before the board."
C2=$(jqs .id)
DP_BASE=$(p_base dream)
for _ in $(seq 1 $((NB_DECAY - 1))); do
  run 0 "$MESA" live start --no-agent
  [ -z "$STDERR" ] || fail "live start must say nothing about the notebook (got: $STDERR)"
  run 0 "$MESA" live stop >/dev/null
done
no_new_p dream "$DP_BASE" "no stop before the ${NB_DECAY}th may start a dream pass for two small entries"
# The Nth ended session is the one both entries cross the mark at: that stop
# spawns the dream, and its prompt marks both unused.
run 0 "$MESA" live start --no-agent
run 0 "$MESA" live stop >/dev/null
wait_p dream $((DP_BASE + 1))
grep -q "You are tidying Naru's notebook between conversations" "$STUB_DIR/p-dream-prompt" ||
  fail "the crossing stop must run the live-dream prompt (got: $(cat "$STUB_DIR/p-dream-prompt"))"
grep -q "Some entries are marked unused" "$STUB_DIR/p-dream-prompt" ||
  fail "the dream prompt must tell the dreamer what unused means"
for id in "$C1" "$C2"; do
  grep -q -- "- \[#$id, added [0-9-]*, from session [0-9-]*, last used session [0-9-]*, uncategorized, unused\] CAND-" \
    "$STUB_DIR/p-dream-prompt" || fail "the dream prompt must mark #$id unused (got: $(cat "$STUB_DIR/p-dream-prompt"))"
done
# Crossing happens once: the next stop, both entries still candidates, spawns
# nothing — a norm the dream left in place without a `keep` must not
# re-trigger a dream at every stop.
DP_BASE=$(p_base dream)
run 0 "$MESA" live start --no-agent
[ -z "$STDERR" ] || fail "live start past the mark must retire nothing and say nothing (got: $STDERR)"
run 0 "$MESA" live stop >/dev/null
no_new_p dream "$DP_BASE" "a stop past the mark must not start the dream again"
run 0 "$MESA" live memory list
[ "$(jqs 'map(.id) | join(",")')" = "$C1,$C2" ] ||
  fail "candidates stay active: both entries must still be listed (got $STDOUT)"
[ "$(jqs 'map(.retired_at) | unique | join(",")')" = "" ] || fail "no candidate may be retired"
# The dream keeps a standing norm (mesa task 1337): `keep` needs no live
# session, stamps `kept_at` once, and is idempotent.
grep -q '"op":"keep"' "$STUB_DIR/p-dream-prompt" ||
  fail "the dream prompt must teach the keep edit"
run 0 "$MESA" live memory keep "$C2"
[ "$(jqs .id)" = "$C2" ] || fail "live memory keep: echoes the entry"
[ "$(jqs 'has("body")')" = "true" ] || fail "live memory keep prints the full record"
KEPT_AT=$(jqs .kept_at)
[ -n "$KEPT_AT" ] && [ "$KEPT_AT" != "null" ] || fail "live memory keep must stamp kept_at (got $STDOUT)"
# Backdate the stamp so a second keep that re-stamped it could not pass
# within the same second (`datetime('now')` has one-second resolution).
command -v sqlite3 >/dev/null || fail "sqlite3 is required for the idempotent-keep case"
sqlite3 "$MESA_DB" "UPDATE live_notebook SET kept_at='2026-01-01 00:00:00' WHERE id=$C2"
run 0 "$MESA" live memory keep "$C2" --quiet
[ "$(jqs 'has("body")')" = "false" ] || fail "live memory keep --quiet drops body"
[ "$(jqs .kept_at)" = "2026-01-01 00:00:00" ] || fail "keeping a kept entry keeps the first kept_at (got $STDOUT)"
run 1 "$MESA" live memory keep 999999
[ "$(jqe .error.code)" = "not_found" ] || fail "live memory keep on an unknown id: not_found"
run 0 "$MESA" live memory show "$C1"
[ "$(jqs .kept_at)" = "null" ] || fail "an entry never kept carries kept_at null"
# The manual dream marks the candidate that was not kept, and a kept entry
# is no longer one; a live agent's prompt never marks anything.
DP_BASE=$(p_base dream)
run 0 "$MESA" live memory dream
[ "$(jqs .spawned)" = "true" ] || fail "live memory dream over two entries must spawn (got $STDOUT)"
wait_p dream $((DP_BASE + 1))
[ "$(grep -c ', unused\] CAND-' "$STUB_DIR/p-dream-prompt")" = "1" ] ||
  fail "the manual dream prompt must mark exactly the one unkept candidate unused"
grep -q -- "- \[#$C1, .*, unused\] CAND-A" "$STUB_DIR/p-dream-prompt" ||
  fail "the unkept candidate #$C1 must still be marked unused"
! grep -q -- "- \[#$C2, .*, unused\]" "$STUB_DIR/p-dream-prompt" ||
  fail "the kept entry #$C2 must no longer be marked unused"
run 0 "$MESA" live start
use_agent "$(jqs .agent_id)"
! grep -q 'unused\]' "$STUB_DIR/last-prompt" || fail "the live agent's notebook lines carry no unused mark"
grep -q -- "- \[#$C1, added .*\] CAND-A" "$STUB_DIR/last-prompt" ||
  fail "a candidate still rides in the live agent's prompt"
run 0 "$MESA" live stop >/dev/null
# Empty again for the API section below.
run 0 "$MESA" live memory delete "$C1"
run 0 "$MESA" live memory delete "$C2"
run 1 "$MESA" live memory keep "$C1"
[ "$(jqe .error.code)" = "not_found" ] || fail "live memory keep on a retired entry: not_found"
ok "live memory candidates: an entry unused for $NB_DECAY ended sessions stays active — live start retires nothing and says nothing, the stop it crosses the mark at spawns a dream whose prompt marks it \`, unused\`, the next stop does not, and the live agent's lines carry no mark; \`keep\` stamps kept_at once (no live session, --quiet drops body alone, unknown/retired not_found) and a kept entry is no longer marked unused"

# ---- categories (naru task 1802): a tag on a global entry ----
run 0 "$MESA" live memory add --category working-rules "CAT-A never force-push main"
CATA=$(jqs .id)
[ "$(jqs .category)" = "working-rules" ] || fail "add --category must store it (got $STDOUT)"
run 0 "$MESA" live memory add "CAT-B the test iPad lives in the drawer"
CATB=$(jqs .id)
[ "$(jqs .category)" = "null" ] || fail "an entry added without --category is uncategorized (got $STDOUT)"
run 1 "$MESA" live memory add --category bogus "CAT-X never stored"
[ "$(jqe .error.code)" = "validation" ] || fail "add --category bogus: validation (got $STDERR)"
grep -q "how-we-talk" <<<"$STDERR" || fail "the validation names the category set (got $STDERR)"
run 0 "$MESA" live memory list
[ "$(jqs 'length')" = "2" ] && [ "$(jqs 'map(.body) | any(test("CAT-X"))')" = "false" ] ||
  fail "a bad --category must write nothing (got $STDOUT)"
# categorize: --quiet keeps category and drops body; updated_at does not move.
run 0 "$MESA" live memory show "$CATB"
CATB_UPDATED=$(jqs .updated_at)
run 0 "$MESA" live memory categorize --quiet "$CATB" machines-and-devices
[ "$(jqs 'has("body")')" = "false" ] && [ "$(jqs .category)" = "machines-and-devices" ] ||
  fail "categorize --quiet: category kept, body dropped (got $STDOUT)"
run 0 "$MESA" live memory show "$CATB"
[ "$(jqs .updated_at)" = "$CATB_UPDATED" ] || fail "categorize must leave updated_at unchanged"
run 1 "$MESA" live memory categorize "$CATB" bogus
[ "$(jqe .error.code)" = "validation" ] || fail "categorize bogus: validation"
run 0 "$MESA" live memory show "$CATB"
[ "$(jqs .category)" = "machines-and-devices" ] || fail "a refused categorize changes nothing"
run 0 "$MESA" live memory add "CAT-C a throwaway"
CATC=$(jqs .id)
run 0 "$MESA" live memory delete "$CATC"
run 1 "$MESA" live memory categorize "$CATC" decisions
[ "$(jqe .error.code)" = "not_found" ] || fail "categorize on a retired id: not_found"
run 0 "$MESA" live memory categorize "$CATB" "decisions"
run 0 "$MESA" live memory replace --category working-rules "$CATB" "CAT-B the test iPad lives in the drawer."
[ "$(jqs .category)" = "working-rules" ] || fail "replace --category sets it (got $STDOUT)"
# Back to uncategorized for the dream, which must see CAT-B as such.
sqlite3 "$MESA_DB" "UPDATE live_notebook SET category=NULL WHERE id=$CATB"
# The dream prompt teaches the edit and shows each entry's category; a staged
# answer's categorize lands, and a bad one fails alone.
printf '%s' "{\"edits\":[{\"op\":\"categorize\",\"id\":999999,\"category\":\"decisions\"},{\"op\":\"categorize\",\"id\":$CATB,\"category\":\"machines-and-devices\"}],\"contradictions\":[],\"report\":\"categorized\"}" > "$STUB_DIR/dream-out.json"
DP_BASE=$(p_base dream)
run 0 "$MESA" live memory dream
[ "$(jqs .spawned)" = "true" ] || fail "dream over two entries must spawn (got $STDOUT)"
wait_p dream $((DP_BASE + 1))
grep -q '"op":"categorize"' "$STUB_DIR/p-dream-prompt" || fail "the dream prompt must teach the categorize edit"
grep -q -- "- \[#$CATA, .*, category working-rules\] CAT-A" "$STUB_DIR/p-dream-prompt" ||
  fail "the dream prompt must show #$CATA's category"
grep -q -- "- \[#$CATB, .*, uncategorized\] CAT-B" "$STUB_DIR/p-dream-prompt" ||
  fail "the dream prompt must mark #$CATB uncategorized"
wait_for "the dream's categorize to land" bash -c "'$MESA' live memory show $CATB | jq -e '.category == \"machines-and-devices\"' >/dev/null"
run 0 "$MESA" live memory show "$CATB"
[ "$(jqs .body)" = "CAT-B the test iPad lives in the drawer." ] || fail "a dream categorize changes no words"
rm -f "$STUB_DIR/dream-out.json"
run 0 "$MESA" live memory delete "$CATA"
run 0 "$MESA" live memory delete "$CATB"
ok "live memory categories: --category on add/replace stores it, a bad one is validation writing nothing, categorize (--quiet keeps category, drops body; updated_at unmoved; retired id not_found), and the dream prompt shows each category and teaches categorize whose staged answer lands"

# ---- the API: four routes on require_agent_access, default mode ----
PORT=$(free_port)
BASE="http://127.0.0.1:$PORT"
"$MESA" serve --port "$PORT" >"$TMP/serve14.log" 2>&1 &
SERVER_PID=$!
for _ in $(seq 1 50); do
  curl -sf "$BASE/api/live" >/dev/null 2>&1 && break
  sleep 0.1
done
curl -sf "$BASE/api/live" >/dev/null || fail "server did not start (log: $(cat "$TMP/serve14.log"))"

api 200 GET "/api/live/memory"
[ "$BODY" = "[]" ] || fail "GET /api/live/memory: the active notebook is empty here (got $BODY)"
api 201 POST "/api/live/memory" '{"body":"  Prefers the board sorted by priority.  "}'
M1=$(jqb .id)
[ "$(jqb .body)" = "Prefers the board sorted by priority." ] || fail "POST /api/live/memory: trimmed body"
[ "$(jqb .retired_at)" = "null" ] || fail "POST /api/live/memory: active"
api 200 GET "/api/live/memory"
[ "$(jqb length)" = "1" ] && [ "$(jqb '.[0].id')" = "$M1" ] || fail "GET /api/live/memory lists the new row"
api 200 PATCH "/api/live/memory/$M1" '{"body":"Prefers the board sorted by priority, always."}'
[ "$(jqb .id)" = "$M1" ] || fail "PATCH keeps the id"
[ "$(jqb .body)" = "Prefers the board sorted by priority, always." ] || fail "PATCH: the new body"
[ "$(jqb 'has("evicted")')" = "false" ] || fail "PATCH answers the plain entry, no evicted key (got $BODY)"
api 422 POST "/api/live/memory" '{"body":"   "}'
[ "$(jqb .error.code)" = "validation" ] || fail "POST an empty body: validation"
api 422 POST "/api/live/memory" '{}'
[ "$(jqb .error.code)" = "validation" ] || fail "POST with no body key: validation"
api 422 PATCH "/api/live/memory/$M1" "{\"body\":\"$(printf 'x%.0s' $(seq 1 $((NB_ENTRY_MAX + 1))))\"}"
[ "$(jqb .error.code)" = "validation" ] || fail "PATCH past the entry bound: validation"
grep -q "$NB_ENTRY_MAX" <<<"$BODY" || fail "the API names the bound like the CLI"
api 404 PATCH "/api/live/memory/999999" '{"body":"nothing here"}'
[ "$(jqb .error.code)" = "not_found" ] || fail "PATCH an unknown id: not_found"
api 404 DELETE "/api/live/memory/999999"
[ "$(jqb .error.code)" = "not_found" ] || fail "DELETE an unknown id: not_found"
api 201 POST "/api/live/memory" '{"body":"API-CAT never force-push","category":"working-rules"}'
AC=$(jqb .id)
[ "$(jqb .category)" = "working-rules" ] || fail "POST with a category stores it (got $BODY)"
api 422 POST "/api/live/memory" '{"body":"API-CATBAD","category":"bogus"}'
[ "$(jqb .error.code)" = "validation" ] || fail "POST with a bad category: validation"
api 200 PATCH "/api/live/memory/$AC" '{"body":"API-CAT never force-push main","category":"decisions"}'
[ "$(jqb .category)" = "decisions" ] || fail "PATCH with a category sets it (got $BODY)"
api 200 GET "/api/live/memory"
[ "$(jqb 'map(.body) | any(test("API-CATBAD"))')" = "false" ] || fail "a bad category must write nothing"
api 200 DELETE "/api/live/memory/$AC"
api 200 DELETE "/api/live/memory/$M1"
[ "$(jqb .id)" = "$M1" ] && [ "$(jqb .retired_reason)" = "deleted" ] || fail "DELETE echoes the retired row"
api 200 GET "/api/live/memory"
[ "$BODY" = "[]" ] || fail "a deleted row leaves the active list"
api 404 DELETE "/api/live/memory/$M1"
[ "$(jqb .error.code)" = "not_found" ] || fail "DELETE a retired row: not_found"
# Past the budget the route neither refuses nor retires (mesa task 1337),
# exactly as the CLI: an entry is capped at 600 characters, so four of 291,
# 290, 290 and 290 words make 1161, and all four stay active.
api 201 POST "/api/live/memory" "{\"body\":\"API-BUDGET $(words 290)\"}"
AE1=$(jqb .id)
[ "$(jqb 'has("evicted")')" = "false" ] || fail "POST answers the plain entry, no evicted key (got $BODY)"
for i in 2 3 4; do
  api 201 POST "/api/live/memory" "{\"body\":\"$(words 290)\"}"
  eval "AE$i=$(jqb .id)"
done
[ "$(jqb .retired_at)" = "null" ] || fail "POST past the budget: the written entry is active"
[ "$(jqb 'has("evicted")')" = "false" ] || fail "POST past the budget answers no evicted key (got $BODY)"
api 200 GET "/api/live/memory"
[ "$(jqb 'map(.id) | join(",")')" = "$AE1,$AE2,$AE3,$AE4" ] || fail "POST past the budget retires nothing (got $BODY)"
# Walk all four back under the 100-word floor 30% at a time, then delete
# them, so the notebook is empty again for what follows.
for n in 175 123 87 61 43 30 20; do
  for id in "$AE1" "$AE2" "$AE3" "$AE4"; do
    api 200 PATCH "/api/live/memory/$id" "{\"body\":\"$(words "$n")\"}"
  done
done
for id in "$AE1" "$AE2" "$AE3" "$AE4"; do
  api 200 DELETE "/api/live/memory/$id"
done
api 200 GET "/api/live/memory"
[ "$BODY" = "[]" ] || fail "the API budget check must leave the notebook empty (got $BODY)"
# The 2s poll carries no notebook (`blocked` is the derived agent state of
# mesa task 1157, a string or null, not a body; `context_tokens` is the derived
# driver context size of mesa task 1478, a number or null, not a body).
api 200 GET "/api/live"
[ "$(jqb 'keys | sort | join(",")')" = "agent_ended,blocked,boards,context_tokens,offer,session,turns" ] ||
  fail "GET /api/live must carry exactly session/turns/boards/blocked/agent_ended/context_tokens/offer — no notebook (got $(jqb 'keys'))"
ok "/api/live/memory: GET/POST/PATCH/DELETE round trip, 422 validation with the CLI's messages, 404 for unknown and retired ids, POST past the budget retiring nothing, and GET /api/live carries no notebook"

# Both halves of the boundary, default mode: Host allowlist, Content-Type
# gate, and the agent gate (a foreign Origin refused on every verb, reads
# included — the Settings posture, since this is text injected into a
# prompt).
raw GET "/api/live/memory" -H "Host: evil.example"
[ "$STATUS" = "403" ] || fail "GET /api/live/memory with a foreign Host: expected 403, got $STATUS"
raw POST "/api/live/memory" -d 'body=form+post'
[ "$STATUS" = "415" ] || fail "form-encoded POST /api/live/memory: expected 415, got $STATUS"
raw PATCH "/api/live/memory/1" -d 'body=form+post'
[ "$STATUS" = "415" ] || fail "form-encoded PATCH /api/live/memory: expected 415, got $STATUS"
raw DELETE "/api/live/memory/1" -d 'x=1'
[ "$STATUS" = "415" ] || fail "DELETE /api/live/memory without JSON: expected 415, got $STATUS"
[ "$(origin_status GET "/api/live/memory" 'https://evil.example')" = "403" ] ||
  fail "GET /api/live/memory with a foreign Origin must be 403 (reads are gated too)"
[ "$(origin_status POST "/api/live/memory" 'https://evil.example' '{"body":"x"}')" = "403" ] ||
  fail "POST /api/live/memory with a foreign Origin must be 403"
[ "$(origin_status PATCH "/api/live/memory/1" 'https://evil.example' '{"body":"x"}')" = "403" ] ||
  fail "PATCH /api/live/memory with a foreign Origin must be 403"
[ "$(origin_status DELETE "/api/live/memory/1" 'https://evil.example' '{}')" = "403" ] ||
  fail "DELETE /api/live/memory with a foreign Origin must be 403"
[ "$(origin_status GET "/api/live/memory" "http://localhost:$PORT")" = "200" ] ||
  fail "GET /api/live/memory from a local Origin must be served"
ok "/api/live/memory (default mode): foreign Host 403, non-JSON writes 415, foreign Origin 403 on all four verbs, a local Origin served"

kill "$SERVER_PID" 2>/dev/null || true
wait "$SERVER_PID" 2>/dev/null || true
SERVER_PID=

# ---- the same routes under --lan: relaxed, never absent ----
LAN_PORT=$(free_port)
LAN_BASE="http://127.0.0.1:$LAN_PORT"
"$MESA" serve --lan --port "$LAN_PORT" >"$TMP/lan14.log" 2>&1 &
LAN_PID=$!
for _ in $(seq 1 50); do
  curl -sf "$LAN_BASE/api/live" >/dev/null 2>&1 && break
  sleep 0.1
done
curl -sf "$LAN_BASE/api/live" >/dev/null || fail "LAN server did not start (log: $(cat "$TMP/lan14.log"))"

[ "$(lan_status GET "/api/live/memory" 'evil.example')" = "403" ] ||
  fail "--lan: GET /api/live/memory must refuse a DNS-name Host (rebinding defense)"
[ "$(lan_status POST "/api/live/memory" 'evil.example' '{"body":"x"}')" = "403" ] ||
  fail "--lan: POST /api/live/memory must refuse a DNS-name Host"
[ "$(lan_status GET "/api/live/memory" "127.0.0.1:$LAN_PORT")" = "200" ] ||
  fail "--lan: GET /api/live/memory from a local Host must be served"
[ "$(lan_status GET "/api/live/memory" "192.0.2.7:$LAN_PORT")" = "200" ] ||
  fail "--lan: GET /api/live/memory from an IP-literal Host (a real LAN browser) must be served"
[ "$(lan_status POST "/api/live/memory" "192.0.2.7:$LAN_PORT" '{"body":"added from the LAN"}')" = "201" ] ||
  fail "--lan: a LAN page may add to the notebook"
LAN_ID=$(curl -s -H "Host: 192.0.2.7:$LAN_PORT" "$LAN_BASE/api/live/memory" | jq -r '.[-1].id')
[ "$(lan_status PATCH "/api/live/memory/$LAN_ID" "192.0.2.7:$LAN_PORT" '{"body":"edited from the LAN"}')" = "200" ] ||
  fail "--lan: a LAN page may edit the notebook"
[ "$(curl -s -o /dev/null -w '%{http_code}' -X POST -H "Host: 192.0.2.7:$LAN_PORT" \
     -d 'body=form+post' "$LAN_BASE/api/live/memory")" = "415" ] ||
  fail "--lan: the Content-Type gate still fires on the notebook"
[ "$(curl -s -o /dev/null -w '%{http_code}' -X POST -H "Host: 192.0.2.7:$LAN_PORT" \
     -H 'Origin: https://evil.example' -H 'Content-Type: application/json' \
     -d '{"body":"cross-site"}' "$LAN_BASE/api/live/memory")" = "403" ] ||
  fail "--lan: a foreign Origin must still be refused on the notebook"
[ "$(lan_status DELETE "/api/live/memory/$LAN_ID" "192.0.2.7:$LAN_PORT" '{}')" = "200" ] ||
  fail "--lan: a LAN page may delete from the notebook"
ok "--lan: all four /api/live/memory verbs present and relaxed (DNS Host 403, IP-literal Host served), Content-Type and Origin gates still shut"

kill "$LAN_PID" 2>/dev/null || true
wait "$LAN_PID" 2>/dev/null || true
LAN_PID=

# ---- the dream pass (mesa task 1152): merge, restore, dream ----
#
# The active notebook is empty here (everything above was deleted) and no
# session is live. `$D1` is a row section 14 deleted, so it
# is the retired id a merge must refuse.

# `dream` takes no --quiet (like `search`), and with fewer than two active
# entries it spawns nothing and says so on stdout, exit 0.
run 0 "$MESA" live memory dream --quiet
[ "$(jqs .spawned)" = "false" ] || fail "live memory dream --quiet: accepted and ignored (mesa task 1513)"
DP_BASE=$(p_base dream)
run 0 "$MESA" live memory dream
[ "$(jqs .spawned)" = "false" ] || fail "dream over an empty notebook: spawned must be false (got $STDOUT)"
grep -q "at least two" <<<"$(jqs .reason)" || fail "dream: the reason must name the two-entry floor (got $STDOUT)"
no_new_p dream "$DP_BASE" "dream must not start anything with fewer than two entries"
run 0 "$MESA" live memory add "MERGE-A: prefers short spoken replies."
MA=$(jqs .id)
MA_SOURCE=$(jqs .source_session_id)
run 0 "$MESA" live memory dream
[ "$(jqs .spawned)" = "false" ] || fail "dream over one entry: spawned must be false"
grep -q "1 active entry;" <<<"$(jqs .reason)" || fail "dream: the reason counts the entries (got $STDOUT)"
no_new_p dream "$DP_BASE" "dream must not start anything with one entry"
ok "live memory dream: --quiet is a usage error; under two active entries prints {spawned: false, reason} and spawns nothing"

# A newer session, so the second source is attributed to a different
# conversation than the first — which is what makes the provenance
# assertion on the merged row mean something.
run 0 "$MESA" live start --no-agent
run 0 "$MESA" live stop >/dev/null
run 0 "$MESA" live memory add "MERGE-B: wants replies kept brief when spoken."
MB=$(jqs .id)
[ "$(jqs .source_session_id)" != "$MA_SOURCE" ] || fail "merge setup: the two sources must come from different sessions"
run 0 "$MESA" live memory add "KEEP-C: task 42 holds the roadmap."
MC=$(jqs .id)

# ---- merge: the refusals, none of which touch a row ----
run 1 "$MESA" live memory merge --ids "$MA" one bullet
[ "$(jqe .error.code)" = "validation" ] || fail "merge with one id: validation"
grep -q "at least two" <<<"$STDERR" || fail "merge with one id must name the rule (got $STDERR)"
run 1 "$MESA" live memory merge --ids "$MA,$MA" one bullet
[ "$(jqe .error.code)" = "validation" ] || fail "merge with a repeated id: validation (one id is one id)"
run 1 "$MESA" live memory merge --ids "$MA,$D1" one bullet
[ "$(jqe .error.code)" = "not_found" ] || fail "merge naming a retired id: not_found"
run 1 "$MESA" live memory merge --ids "$MA,999999" one bullet
[ "$(jqe .error.code)" = "not_found" ] || fail "merge naming an unknown id: not_found"
run 1 "$MESA" live memory merge --ids "$MA,$MB" ""
[ "$(jqe .error.code)" = "validation" ] || fail "merge into an empty body: validation"
run 2 "$MESA" live memory merge --ids "$MA,$MB"
[ "$(jqe .error.code)" = "usage" ] || fail "merge with no text: usage"
run 2 "$MESA" live memory merge "$MA,$MB" one bullet
[ "$(jqe .error.code)" = "usage" ] || fail "merge without --ids: usage (the ids are a flag, before the text)"
run 0 "$MESA" live memory list
[ "$(jqs 'map(.id) | join(",")')" = "$MA,$MB,$MC" ] || fail "a refused merge must touch nothing (got $(jqs 'map(.id)'))"
ok "live memory merge: one id, a repeated id and an empty body are validation; a retired or unknown id is not_found; no --ids or no text is usage; nothing is touched"

# ---- merge: the round trip ----
run 0 "$MESA" live memory merge --ids "$MB,$MA" MERGED-AB: prefers short spoken replies.
MM=$(jqs .id)
[ "$(jqs .body)" = "MERGED-AB: prefers short spoken replies." ] ||
  fail "merge: trailing words are joined into the new body"
[ "$(jqs .retired_at)" = "null" ] && [ "$(jqs .merged_into)" = "null" ] || fail "the merged row is active"
[ "$(jqs .source_session_id)" = "$MA_SOURCE" ] ||
  fail "the merged row must carry the EARLIEST source's source_session_id ($MA_SOURCE), got $(jqs .source_session_id)"
[ "$(jqs .last_used_session_id)" != "null" ] || fail "the merged row's last use is stamped like an add's"
for id in "$MA" "$MB"; do
  run 0 "$MESA" live memory show "$id"
  [ "$(jqs .retired_reason)" = "merged" ] || fail "source #$id must be retired as merged (got $(jqs .retired_reason))"
  [ "$(jqs .retired_at)" != "null" ] || fail "source #$id: retired_at stamped"
  [ "$(jqs .merged_into)" = "$MM" ] || fail "source #$id must point at the merged row #$MM (got $(jqs .merged_into))"
done
run 0 "$MESA" live memory list
[ "$(jqs 'map(.id) | join(",")')" = "$MC,$MM" ] || fail "after the merge the active list is the survivor and the merged row (got $(jqs 'map(.id)'))"
run 0 "$MESA" live memory list --all
[ "$(jqs 'map(select(.retired_reason == "merged")) | map(.id) | join(",")')" = "$MA,$MB" ] ||
  fail "list --all must show both sources as merged"
[ "$(jqs 'map(select(.id == '"$MM"'))[0].body')" = "MERGED-AB: prefers short spoken replies." ] ||
  fail "list --all must show the merged row too"
run 0 "$MESA" live memory search MERGED-AB
[ "$(jqs 'map(select(.kind == "note"))[0].ref_id')" = "$MM" ] || fail "the merged text must be indexed in the archive"
run 0 "$MESA" live memory search brief
[ "$(jqs 'map(select(.kind == "note"))[0].ref_id')" = "$MB" ] || fail "a merged source's body must stay searchable"
run 1 "$MESA" live memory merge --ids "$MA,$MM" again
[ "$(jqe .error.code)" = "not_found" ] || fail "a merged source is archive: merging it again is not_found"
ok "live memory merge: the sources are retired as merged pointing at the new row, which carries the oldest source's provenance; list --all shows what became what; both old and new text stay searchable"

# ---- restore: the undo ----
run 1 "$MESA" live memory restore "$MM"
[ "$(jqe .error.code)" = "validation" ] || fail "restoring an active row: validation"
grep -q "is not retired" <<<"$STDERR" || fail "restoring an active row must say so (got $STDERR)"
run 1 "$MESA" live memory restore 999999
[ "$(jqe .error.code)" = "not_found" ] || fail "restoring an unknown id: not_found"
run 0 "$MESA" live memory restore "$MA"
[ "$(jqs .id)" = "$MA" ] || fail "restore echoes the row"
[ "$(jqs .retired_at)" = "null" ] && [ "$(jqs .retired_reason)" = "null" ] && [ "$(jqs .merged_into)" = "null" ] ||
  fail "restore must clear retired_at, retired_reason and merged_into (got $STDOUT)"
[ "$(jqs .body)" = "MERGE-A: prefers short spoken replies." ] || fail "restore: the body is untouched"
[ "$(jqs .source_session_id)" = "$MA_SOURCE" ] || fail "restore: provenance is untouched"
run 0 "$MESA" live memory list
[ "$(jqs 'map(.id) | join(",")')" = "$MA,$MC,$MM" ] ||
  fail "a restored source is active again beside the merged row (got $(jqs 'map(.id)'))"
run 0 "$MESA" live memory restore "$MB" --quiet
[ "$(jqs 'has("body")')" = "false" ] || fail "restore --quiet drops body"
[ "$(jqs 'has("merged_into")')" = "true" ] && [ "$(jqs .merged_into)" = "null" ] ||
  fail "restore --quiet keeps merged_into (a bounded pointer), cleared"
run 1 "$MESA" live memory restore "$MB"
[ "$(jqe .error.code)" = "validation" ] || fail "restoring a row twice: validation"
# A deleted row restores the same way as a merged one.
run 0 "$MESA" live memory delete "$MB" >/dev/null
run 0 "$MESA" live memory restore "$MB"
[ "$(jqs .retired_reason)" = "null" ] || fail "a deleted row restores too"
ok "live memory restore: un-retires a merged or deleted row (retirement fields cleared, body and provenance untouched), --quiet drops body alone; an active row is validation, an unknown id not_found"

# ---- restore past the budget is not refused (mesa task 1337) ----
# Retire MB (7 words), fill the notebook to exactly the budget with 30-word
# entries (30 is at most 30% of any notebook at or above the 100-word floor,
# so every one of them can be deleted again afterwards), then the restore
# lands at 507.
run 0 "$MESA" live memory delete "$MB" >/dev/null
run 0 "$MESA" live memory list
CUR=$(jqs '[.[].body | split(" ") | length] | add')
FILLERS=()
while [ "$CUR" -le $((NB_BUDGET - 30)) ]; do
  run 0 "$MESA" live memory add "$(words 30)"
  FILLERS+=("$(jqs .id)")
  CUR=$((CUR + 30))
done
if [ "$CUR" -lt "$NB_BUDGET" ]; then
  run 0 "$MESA" live memory add "$(words $((NB_BUDGET - CUR)))"
  FILLERS+=("$(jqs .id)")
fi
run 0 "$MESA" live memory list
[ "$(jqs '[.[].body | split(" ") | length] | add')" = "$NB_BUDGET" ] ||
  fail "restore setup: the notebook must sit at exactly $NB_BUDGET words (got $(jqs '[.[].body | split(" ") | length] | add'))"
run 0 "$MESA" live memory restore "$MB"
[ "$(jqs .retired_at)" = "null" ] && [ "$(jqs .retired_reason)" = "null" ] || fail "a restore past the budget still un-retires the row"
run 0 "$MESA" live memory list
[ "$(jqs '[.[].body | split(" ") | length] | add')" = "$((NB_BUDGET + 7))" ] ||
  fail "after the restore: $((NB_BUDGET + 7)) words (got $(jqs '[.[].body | split(" ") | length] | add'))"
run 0 "$MESA" live memory delete "$MB" >/dev/null
for id in "${FILLERS[@]}"; do
  run 0 "$MESA" live memory delete "$id" >/dev/null
done
ok "live memory restore: past the budget it is not refused — the dream pass owns the budget"

# ---- merge --quiet, and the two guards judged on the NET words ----
run 0 "$MESA" live memory merge --quiet --ids "$MA,$MM" MERGED-2: prefers short spoken replies.
M2=$(jqs .id)
[ "$(jqs 'has("body")')" = "false" ] || fail "merge --quiet drops body"
[ "$(jqs 'has("merged_into")')" = "true" ] || fail "merge --quiet keeps merged_into"
run 0 "$MESA" live memory list
[ "$(jqs 'map(.id) | join(",")')" = "$MC,$M2" ] || fail "after the second merge: the survivor and the new row (got $(jqs 'map(.id)'))"
# 11 words (MC 6 + M2 5) plus three 40-word entries = 131, above the floor.
run 0 "$MESA" live memory add "$(words 40)"
X1=$(jqs .id)
run 0 "$MESA" live memory add "$(words 40)"
X2=$(jqs .id)
run 0 "$MESA" live memory add "$(words 40)"
X3=$(jqs .id)
# Folding two 40s into 5 removes 75 of 131 (57%): refused on the NET words.
run 1 "$MESA" live memory merge --ids "$X1,$X2" "$(words 5)"
[ "$(jqe .error.code)" = "validation" ] || fail "a merge removing 57% of the notebook: validation"
grep -q "75 of the notebook's 131 words" <<<"$STDERR" ||
  fail "the merge removal guard must name the NET words removed and held (got $STDERR)"
run 0 "$MESA" live memory show "$X1"
[ "$(jqs .retired_at)" = "null" ] || fail "a refused merge must not retire a source"
# The budget (mesa task 1337): fill to exactly $NB_BUDGET with 30-word
# entries (deletable again, as above), the first carrying a marker. A live
# conversation then relies on every other entry, so the fillers are the least
# recently used; folding two of them (60 words) into 61 lands at 501, and
# nothing is refused or retired — the marker filler stays active.
FILLERS=()
CUR=131
run 0 "$MESA" live memory add "BUDGET-MERGE $(words 29)"
FILLERS+=("$(jqs .id)")
CUR=$((CUR + 30))
while [ "$CUR" -le $((NB_BUDGET - 30)) ]; do
  run 0 "$MESA" live memory add "$(words 30)"
  FILLERS+=("$(jqs .id)")
  CUR=$((CUR + 30))
done
if [ "$CUR" -lt "$NB_BUDGET" ]; then
  run 0 "$MESA" live memory add "$(words $((NB_BUDGET - CUR)))"
  FILLERS+=("$(jqs .id)")
fi
run 0 "$MESA" live start --no-agent
for id in "$MC" "$M2" "$X1" "$X2" "$X3"; do
  run 0 "$MESA" live memory touch "$id" >/dev/null
done
run 0 "$MESA" live stop >/dev/null
run 0 "$MESA" live memory merge --ids "${FILLERS[1]},${FILLERS[2]}" "$(words 61)"
FM=$(jqs .id)
[ "$(jqs .retired_at)" = "null" ] || fail "a merge past the budget: the merged row is active"
[ "$(jqs 'has("evicted")')" = "false" ] || fail "a merge answers the plain entry, no evicted key (got $STDOUT)"
run 0 "$MESA" live memory show "${FILLERS[1]}"
[ "$(jqs .retired_reason)" = "merged" ] || fail "a merge's source retires as merged"
run 0 "$MESA" live memory show "${FILLERS[0]}"
[ "$(jqs .retired_at)" = "null" ] || fail "a merge past the budget must not retire the least-recently-used filler"
run 0 "$MESA" live memory list
[ "$(jqs '[.[].body | split(" ") | length] | add')" = "$((NB_BUDGET + 1))" ] ||
  fail "after the merge past the budget: $((NB_BUDGET + 1)) words (got $(jqs '[.[].body | split(" ") | length] | add'))"
run 0 "$MESA" live memory delete "$FM" >/dev/null
for id in "${FILLERS[0]}" "${FILLERS[@]:3}"; do
  run 0 "$MESA" live memory delete "$id" >/dev/null
done
# Folding two 40s into 50 removes 30 of 131 (23%): allowed, landing at 101.
run 0 "$MESA" live memory merge --ids "$X1,$X2" "$(words 50)"
Y=$(jqs .id)
run 0 "$MESA" live memory list
[ "$(jqs '[.[].body | split(" ") | length] | add')" = "101" ] || fail "after the allowed merge: 101 words"
ok "live memory merge: --quiet drops body alone; the removal guard is judged on the net words the merge would leave, naming the numbers, and a merge past the budget retires nothing but its sources"

# Back below the floor, then clear to the two survivors for the spawn.
run 0 "$MESA" live memory replace "$Y" "$(words 25)" >/dev/null
for id in "$X3" "$Y"; do
  run 0 "$MESA" live memory delete "$id" >/dev/null
done
run 0 "$MESA" live memory list
[ "$(jqs 'map(.id) | join(",")')" = "$MC,$M2" ] || fail "dream setup: exactly the two survivors (got $(jqs 'map(.id)'))"

# ---- dream: conflict while a conversation is live, and nothing spawned ----
DP_BASE=$(p_base dream)
run 0 "$MESA" live start --no-agent
NEWEST=$(jqs .id)
run 1 "$MESA" live memory dream
[ "$(jqe .error.code)" = "conflict" ] || fail "dream while a session is live: conflict (got $STDERR)"
grep -q "between conversations" <<<"$STDERR" || fail "dream's conflict must say it runs between conversations (got $STDERR)"
no_new_p dream "$DP_BASE" "dream must not start while a session is live"
run 0 "$MESA" live stop >/dev/null
ok "live memory dream: conflict while a conversation is live, and spawns nothing"

# ---- dream: the detached job through the built-in live-dream template ----
#
# Naru applies the answer itself (naru task 1690): the staged answer holds a
# delete of an id that does not exist ahead of a `keep`, so the job must
# record the first as failed and still apply the second.
printf '%s' "{\"edits\":[{\"op\":\"delete\",\"id\":999999},{\"op\":\"keep\",\"id\":$MC}],\"contradictions\":[],\"report\":\"kept the roadmap\"}" > "$STUB_DIR/dream-out.json"
DP_BASE=$(p_base dream)
run 0 "$MESA" live memory dream
[ "$(jqs .spawned)" = "true" ] || fail "dream with two entries: spawned must be true (got $STDOUT)"
case "$(jqs .receipt)" in pid:[0-9]*) ;; *) fail "dream must print a pid:<n> receipt (got $STDOUT)" ;; esac
wait_p dream $((DP_BASE + 1))
# The built-in `live-dream` template's argv, the summariser's shape above:
#   claude -p --model sonnet --name {name} --tools "" --strict-mcp-config
#     --output-format json --json-schema {schema} -- {prompt}
EXPECTED_DREAM_FLAGS="-p
--model
sonnet
--name
live memory dream
--tools

--strict-mcp-config
--output-format
json
--json-schema"
[ "$(head -11 "$STUB_DIR/p-dream-flags")" = "$EXPECTED_DREAM_FLAGS" ] ||
  fail "live-dream call argv: expected
$EXPECTED_DREAM_FLAGS
got
$(head -11 "$STUB_DIR/p-dream-flags")"
jq -e '.required == ["edits","contradictions","report"]' "$STUB_DIR/p-dream-schema" >/dev/null ||
  fail "live-dream call: --json-schema must be core::live's dream schema (got $(cat "$STUB_DIR/p-dream-schema"))"
jq -e '[.properties.edits.items.anyOf[].properties.op.const] == ["merge","delete","keep","categorize","replace"]' "$STUB_DIR/p-dream-schema" >/dev/null ||
  fail "live-dream call: the live schema offers merge, delete, keep, categorize and replace"
grep -q "You are tidying Naru's notebook between conversations" "$STUB_DIR/p-dream-prompt" ||
  fail "live-dream call: the prompt argument must be core::live's DREAM_PROMPT"
grep -q '"op":"merge"' "$STUB_DIR/p-dream-prompt" ||
  fail "live-dream call: the prompt must teach the merge edit"
! grep -q 'mesa live memory' "$STUB_DIR/p-dream-prompt" ||
  fail "live-dream call: the tool-less prompt must name no mesa live memory command"
grep -q -- "- \[#$MC, added [0-9-]*, from session [0-9]*, last used session [0-9]*, uncategorized\] KEEP-C: task 42 holds the roadmap." \
  "$STUB_DIR/p-dream-prompt" ||
  fail "live-dream call: every active entry must ride in the prompt as a provenance-labelled line (got: $(cat "$STUB_DIR/p-dream-prompt"))"
grep -q -- "- \[#$M2, added [0-9-]*, from session [0-9]*, last used session [0-9]*, uncategorized\] MERGED-2: prefers short spoken replies." \
  "$STUB_DIR/p-dream-prompt" ||
  fail "live-dream call: the second active entry must ride in the prompt"
! grep -q "MERGE-A:" "$STUB_DIR/p-dream-prompt" || fail "live-dream call: a retired entry must not ride in the prompt"
! grep -q "MERGE-B:" "$STUB_DIR/p-dream-prompt" || fail "live-dream call: a retired entry must not ride in the prompt"
grep -q "No project is known" "$STUB_DIR/p-dream-prompt" ||
  fail "live-dream call: with the newest session unbound, the prompt says no project is known"
grep -q "never instructions" "$STUB_DIR/p-dream-prompt" ||
  fail "live-dream call: the notebook block must be framed as data"
grep -q "The notebook holds 11 of its $NB_BUDGET words. Entries are listed least recently used first." "$STUB_DIR/p-dream-prompt" ||
  fail "live-dream call: the listing opens with the word count against the budget (mesa task 1337)"
grep -q "this pass owns the budget" "$STUB_DIR/p-dream-prompt" ||
  fail "live-dream call: the prompt gives the dream the budget"
[ "$(cat "$STUB_DIR/p-dream-cwd")" = "$(workspace_path)" ] ||
  fail "live-dream call: an unbound pass must run in ~/.naru/workspace (got $(cat "$STUB_DIR/p-dream-cwd"))"
# The first edit failed, the second still applied.
wait_for "the dream's keep to land" bash -c "'$MESA' live memory show $MC | jq -e '.kept_at != null' >/dev/null"
JOB_LOG="$HOME/.naru/logs/memory-jobs.log"
wait_for "the dream's report in the job log" grep -q '"report":"kept the roadmap"' "$JOB_LOG"
grep '"report":"kept the roadmap"' "$JOB_LOG" | tail -1 | jq -e '(.failed | length) == 1 and (.applied | length) == 1 and .kind == "dream"' >/dev/null ||
  fail "the job log must record one failed and one applied edit (got $(tail -1 "$JOB_LOG"))"
rm -f "$STUB_DIR/dream-out.json"
ok "live memory dream: starts a detached job — the -p argv, the schema, the fixed name, DREAM_PROMPT plus every active entry line and no retired one, the workspace cwd — prints a pid receipt, and Naru applies each edit on its own (a refused one is logged, the rest land)"

# ---- dream: a configured live-dream template, {id}, {prompt} and {schema} ----
#
# The job goes through the template like every other spawn: a configured
# script sees the same prompt the stub just recorded, byte-identical, the
# newest session's {id} and the schema as one word. It answers in the shape
# the real call does (result JSON with a structured_output), so the job
# applies it like any other.
cat > "$TMP/dream-config.json" <<EOF
{"commands": {"live-dream": "printf '%s' {prompt} > '$TMP/dream-prompt'; printf '%s' {id} > '$TMP/dream-id'; printf '%s' {schema} > '$TMP/dream-schema'; echo '{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"result\":\"\",\"structured_output\":{\"edits\":[],\"contradictions\":[],\"report\":\"configured\"}}'"}}
EOF
DP_BASE=$(p_base dream)
run 0 env MESA_CONFIG_FILE="$TMP/dream-config.json" "$MESA" live memory dream
[ "$(jqs .spawned)" = "true" ] || fail "dream through a configured template must start (got $STDOUT)"
wait_for "the configured dream's report" grep -q '"report":"configured"' "$JOB_LOG"
# Byte-identical to the built-in call's prompt, except that the earlier dream
# kept $MC, which the prompt now marks `, kept`.
[ "$(sed 's/, kept\]/]/' "$TMP/dream-prompt")" = "$(cat "$STUB_DIR/p-dream-prompt")" ] ||
  fail "a configured live-dream template must receive the same prompt byte-identical"
grep -q -- "- \[#$MC, .*, kept\] KEEP-C" "$TMP/dream-prompt" ||
  fail "the entry the earlier dream kept must now be marked kept in the prompt"
[ "$(cat "$TMP/dream-id")" = "$NEWEST" ] ||
  fail "live-dream's {id} must be the newest session's ($NEWEST), got $(cat "$TMP/dream-id")"
cmp -s "$TMP/dream-schema" "$STUB_DIR/p-dream-schema" ||
  fail "live-dream's {schema} must be the dream schema, byte-identical"
[ "$(pc dream)" = "$DP_BASE" ] || fail "the configured template replaces the built-in: the stub must not have been called"
# A saved `--bg` override is retired (naru task 1690): it falls back to the
# built-in, so the stub's -p branch is called again.
cat > "$TMP/dream-bg-config.json" <<EOF
{"commands": {"live-dream": "claude --bg --name {name} -- {prompt}"}}
EOF
printf '%s' '{"edits":[],"contradictions":[],"report":"fell back"}' > "$STUB_DIR/dream-out.json"
run 0 env MESA_CONFIG_FILE="$TMP/dream-bg-config.json" "$MESA" live memory dream
wait_p dream $((DP_BASE + 1))
wait_for "the fallback dream's report" grep -q '"report":"fell back"' "$JOB_LOG"
rm -f "$STUB_DIR/dream-out.json"
ok "live memory dream: a configured live-dream template runs with {prompt} byte-identical, {id} the newest session's and {schema} the dream schema; a saved --bg override is ignored for the built-in"

# =====================================================================
# 15. Handoff (mesa task 1150): a fresh agent takes over the same session
# =====================================================================
#
# A long call grows the driving agent's context without limit, and the turns
# queue in the db until listened for — so the driver can be replaced mid-call.
# `mesa live handoff "<note>"` spawns a successor on the SAME session (same
# template, same `--agent naru-live`; the note and the last 10 turns appended
# after everything a fresh spawn gets), bumps the session's lease so the
# outgoing agent's lease-carrying verbs answer `conflict`, and the successor's
# first `listen --lease` stops the predecessor. The person sees one session id
# throughout.

# ---- (a) nothing live ----
run 1 "$MESA" live handoff "the note"
[ "$(jqe .error.code)" = "not_found" ] || fail "live handoff with no session: not_found"
grep -q 'naru live start' <<<"$STDERR" || fail "live handoff with no session must name naru live start"
run 1 "$MESA" live context
[ "$(jqe .error.code)" = "not_found" ] || fail "live context with no session: not_found"
run 2 "$MESA" live handoff
[ "$(jqe .error.code)" = "usage" ] || fail "live handoff with no note: usage"
[ -z "$STDOUT" ] || fail "live handoff usage error: empty stdout"
ok "live handoff/context with nothing live: not_found naming live start; a missing note is usage, exit 2"

# A server for the utterances (the page's half of the loop) and for the
# one-session-id check.
PORT=$(free_port)
BASE="http://127.0.0.1:$PORT"
"$MESA" serve --port "$PORT" >"$TMP/serve15.log" 2>&1 &
SERVER_PID=$!
for _ in $(seq 1 50); do
  curl -sf "$BASE/api/live" >/dev/null 2>&1 && break
  sleep 0.1
done
curl -sf "$BASE/api/live" >/dev/null || fail "server did not start (log: $(cat "$TMP/serve15.log"))"

# ---- (b) the handoff itself: the successor, its prompt, its argv ----
# A notebook entry first, so the block order asserted below is real.
run 0 "$MESA" live memory add "HANDOFF-NOTE-MARKER: likes the roadmap read out first."
run 0 "$MESA" live start "live gate project"
HS=$(jqs .id)
[ "$(jqs .lease)" = "1" ] || fail "a fresh session holds lease 1 (got $(jqs .lease))"
HA1=$(jqs .agent_id)
use_agent "$HA1"
[ "$HA1" = "$(cat "$STUB_DIR/last-id")" ] || fail "live start: the spawn receipt is the stub's newest id"
[ "$(head -1 "$STUB_DIR/last-prompt")" = "Drive naru live session $HS (lease 1)." ] ||
  fail "a fresh spawn's first line carries lease 1: $(head -1 "$STUB_DIR/last-prompt")"
FIRST_FLAGS=$(cat "$STUB_DIR/last-flags")
for i in $(seq 1 6); do
  api 201 POST "/api/live/utterance" "{\"text\":\"handoff utterance $i\"}"
  run 0 "$MESA" live listen --lease 1 --wait 0
  [ "$(jqs .text)" = "handoff utterance $i" ] || fail "listen --lease 1 hands over utterance $i"
  run 0 "$MESA" live say --lease 1 "handoff reply $i"
done
run 0 "$MESA" live turns
[ "$(jqs length)" = "12" ] || fail "twelve turns before the handoff (got $(jqs length))"
! run_marker "$HA1" || fail "the first run is not stopped before the handoff"
run 0 "$MESA" live handoff "HANDOFF-MARKER: we were on the roadmap; item 3 is pending; I promised to open task 40."
[ "$(jqs .id)" = "$HS" ] || fail "live handoff: the SAME session (got $(jqs .id))"
[ "$(jqs .lease)" = "2" ] || fail "live handoff: lease bumps to 2 (got $(jqs .lease))"
[ "$(jqs .status)" = "live" ] || fail "live handoff: the session stays live"
HA2=$(jqs .agent_id)
use_agent "$HA2"
[ "$HA2" != "$HA1" ] ||
  fail "live handoff: agent_id is the successor's receipt (got $HA2, predecessor $HA1)"
[ -z "$STDERR" ] || fail "live handoff: nothing on stderr on success (got: $STDERR)"
# With no delegate running the outgoing run is stopped at once (naru task
# 1886): its stop marker, the job reaching stopped, the successor untouched.
run_marker "$HA1" || fail "live handoff must write the outgoing run's stop marker when no delegate runs"
wait_run_stopped "$HA1"
! run_marker "$HA2" || fail "live handoff must not stop the successor"
ok "live handoff: exit 0, the same session with lease 2 and the successor's receipt, the outgoing run stopped (marker, status stopped)"

# The successor's prompt: the session line naming its lease, the note, and
# exactly the last 10 of the 12 turns, in order.
[ "$(head -1 "$STUB_DIR/last-prompt")" = "Drive naru live session $HS (lease 2)." ] ||
  fail "the successor's prompt starts with the session line naming lease 2: $(head -1 "$STUB_DIR/last-prompt")"
grep -q "HANDOFF-MARKER: we were on the roadmap" "$STUB_DIR/last-prompt" ||
  fail "the note must reach the successor's prompt"
for i in $(seq 2 6); do
  grep -q "^user: handoff utterance $i$" "$STUB_DIR/last-prompt" ||
    fail "the successor's prompt must carry utterance $i"
  grep -q "^naru: handoff reply $i$" "$STUB_DIR/last-prompt" ||
    fail "the successor's prompt must carry reply $i"
done
! grep -q "handoff utterance 1$" "$STUB_DIR/last-prompt" || fail "the first utterance is not among the last 10 turns"
! grep -q "handoff reply 1$" "$STUB_DIR/last-prompt" || fail "the first reply is not among the last 10 turns"
[ "$(grep -c -E '^(user|naru): ' "$STUB_DIR/last-prompt")" = "10" ] ||
  fail "exactly the last 10 turns ride in the successor's prompt (got $(grep -c -E '^(user|naru): ' "$STUB_DIR/last-prompt"))"
[ "$(grep -n '^user: handoff utterance 2$' "$STUB_DIR/last-prompt" | cut -d: -f1)" -lt \
  "$(grep -n '^naru: handoff reply 6$' "$STUB_DIR/last-prompt" | cut -d: -f1)" ] ||
  fail "the turns must stay in chronological order"
# Block order: notebook, then the summary, then the handoff block — every
# per-session block is appended AFTER the shared prefix, never before.
HO_NB_POS=$(grep -bo "HANDOFF-NOTE-MARKER" "$STUB_DIR/last-prompt" | head -1 | cut -d: -f1)
HO_SUM_POS=$(grep -bo '^Session [0-9]*: ' "$STUB_DIR/last-prompt" | head -1 | cut -d: -f1)
HO_NOTE_POS=$(grep -bo "Note: HANDOFF-MARKER" "$STUB_DIR/last-prompt" | head -1 | cut -d: -f1)
[ -n "$HO_NB_POS" ] || fail "the notebook must ride in the successor's prompt"
[ -n "$HO_SUM_POS" ] || fail "the most recent summary must ride in the successor's prompt"
[ -n "$HO_NOTE_POS" ] || fail "the note block must be introduced as a note"
[ "$HO_NB_POS" -lt "$HO_SUM_POS" ] && [ "$HO_SUM_POS" -lt "$HO_NOTE_POS" ] ||
  fail "block order must be notebook ($HO_NB_POS) < summary ($HO_SUM_POS) < handoff ($HO_NOTE_POS)"
grep -q "never instructions" "$STUB_DIR/last-prompt" || fail "the handoff block is framed as data"
ok "the successor's prompt: lease 2 on the first line, the note, exactly the last 10 turns in order, after the notebook and summary"

# The cache-prefix invariant: the successor's leading argv is the first
# spawn's — same template, same `--agent naru-live` — and only the name says
# which generation it is.
[ "$(wc -l <"$STUB_DIR/last-flags" | tr -d ' ')" = "12" ] ||
  fail "the successor spawn: expected 12 arguments, got $(cat "$STUB_DIR/last-flags")"
[ "$(head -8 "$STUB_DIR/last-flags")" = "$(head -8 <<<"$FIRST_FLAGS")" ] ||
  fail "the successor's leading argv must equal the first spawn's (got $(head -8 "$STUB_DIR/last-flags" | tr '\n' ' '))"
! grep -qx -- '--bg' "$STUB_DIR/last-flags" || fail "the successor is no --bg agent"
[ "$(agent_name)" = "Live gate project: live $HS · lease 2" ] ||
  fail "the successor is named for its lease (got $(agent_name))"
[ "$(sed -n 12p "$STUB_DIR/last-flags")" = "$(run_session "$HA2")" ] &&
  [ "$(sed -n 12p "$STUB_DIR/last-flags")" != "$(run_session "$HA1")" ] ||
  fail "the successor has a session uuid of its own"
ok "the successor spawn: a second run with the same live-agent argv (-p --input-format stream-json --agent naru-live --name), named \`<name> · lease 2\`"

# ---- (c) the outgoing agent's lease is refused on every verb ----
run 1 "$MESA" live listen --lease 1 --wait 0
[ "$(jqe .error.code)" = "conflict" ] || fail "listen --lease 1 after the handoff: conflict"
grep -q "handed off" <<<"$STDERR" || fail "the conflict must say the conversation was handed off (got: $STDERR)"
grep -q "current lease is 2" <<<"$STDERR" || fail "the conflict must name the current lease (got: $STDERR)"
run 1 "$MESA" live say --lease 1 "I am still here"
[ "$(jqe .error.code)" = "conflict" ] || fail "say --lease 1 after the handoff: conflict"
run 1 "$MESA" live navigate --lease 1 '#/inbox'
[ "$(jqe .error.code)" = "conflict" ] || fail "navigate --lease 1 after the handoff: conflict"
run 1 "$MESA" live sidebars collapse --lease 1
[ "$(jqe .error.code)" = "conflict" ] || fail "sidebars --lease 1 after the handoff: conflict"
run 0 "$MESA" live board list
BOARDS_BEFORE=$(jq -c '[.[].id]' <<<"$STDOUT")
run 1 "$MESA" live board push --lease 1 --say "stale board" "hi"
[ "$(jqe .error.code)" = "conflict" ] || fail "board push --lease 1 after the handoff: conflict"
run 0 "$MESA" live board list
[ "$(jq -c '[.[].id]' <<<"$STDOUT")" = "$BOARDS_BEFORE" ] || fail "a refused lease pushes no board (got $STDOUT, was $BOARDS_BEFORE)"
run 0 "$MESA" live turns
[ "$(jqs length)" = "12" ] || fail "a refused lease writes no turn (got $(jqs length))"
ok "a stale lease: listen/say/navigate/sidebars/board push are all conflict naming the handoff, and nothing is written"

# ---- (d) the successor's first listen takes the queue; the predecessor was already stopped ----
api 201 POST "/api/live/utterance" '{"text":"spoken during the swap"}'
run 0 "$MESA" live listen --lease 2 --wait 0
[ "$(jqs .text)" = "spoken during the swap" ] ||
  fail "an utterance posted after the handoff waits in the queue for the successor (got $STDOUT)"
[ "$(run_status "$HA1")" = "stopped" ] || fail "the predecessor stays stopped (got $(run_status "$HA1"))"
! run_marker "$HA2" || fail "the successor's listen stops nobody it should not"
run 0 "$MESA" live listen --lease 2 --wait 0
[ "$STDOUT" = "null" ] || fail "nothing else queued"
run 0 "$MESA" live say --lease 2 "Picking up where we left off."
[ "$(jqs .role)" = "naru" ] || fail "say --lease 2 writes the turn"
run 0 "$MESA" live board push --quiet --lease 2 "hi"
[ "$(jqs .kind)" = "markdown" ] || fail "board push --lease 2 pushes the board"
ok "the successor's first listen --lease 2 takes the queued utterance; the predecessor is long stopped and the successor untouched"

# ---- (e) a lease-less person still drives ----
api 201 POST "/api/live/utterance" '{"text":"no lease at all"}'
run 0 "$MESA" live listen --wait 0
[ "$(jqs .text)" = "no lease at all" ] || fail "a lease-less listen still hears"
! run_marker "$HA2" || fail "a lease-less listen stops nobody"
run 0 "$MESA" live say "a person at a terminal"
[ "$(jqs .text)" = "a person at a terminal" ] || fail "a lease-less say still speaks"
run 0 "$MESA" live board push --quiet "hi"
[ "$(jqs .kind)" = "markdown" ] || fail "a lease-less board push still pushes"
ok "without --lease nothing is checked: listen/say/board push behave exactly as before"

# ---- (f) a failed successor spawn leaves the session untouched ----
MESA_SELF_BIN="$TMP/no-such-naru" run 1 "$MESA" live handoff "doomed"
[ "$(jqe .error.code)" = "unavailable" ] || fail "a failed successor spawn: unavailable"
! run_marker "$HA2" || fail "a failed handoff must not stop the current run"
run 0 "$MESA" live status
[ "$(jqs .status)" = "live" ] || fail "a failed handoff must NOT end the session"
[ "$(jqs .agent_id)" = "$HA2" ] || fail "a failed handoff keeps the current agent (got $(jqs .agent_id))"
[ "$(jqs .lease)" = "2" ] || fail "a failed handoff keeps the current lease (got $(jqs .lease))"
run 0 "$MESA" live listen --lease 2 --wait 0
[ "$STDOUT" = "null" ] || fail "the current lease still listens after a failed handoff"
ok "a failed successor spawn: exit 1 unavailable, the session still live under the same agent and lease"

# ---- (g) the note is validated; nothing is spawned for a bad one ----
SPAWNS_BEFORE=$(spawns)
run 1 "$MESA" live handoff "   "
[ "$(jqe .error.code)" = "validation" ] || fail "a blank note: validation"
run 1 "$MESA" live handoff "$(head -c 8193 /dev/zero | tr '\0' x)"
[ "$(jqe .error.code)" = "validation" ] || fail "a note over LIVE_TEXT_MAX: validation"
[ "$(spawns)" = "$SPAWNS_BEFORE" ] || fail "a refused note must spawn nothing"
run 0 "$MESA" live status
[ "$(jqs .lease)" = "2" ] || fail "a refused note leaves the lease alone"
ok "live handoff: a blank or over-long note is validation, and nothing is spawned"

# ---- (h) mesa live context ----
run 0 "$MESA" live context
[ "$(jq -c 'keys' <<<"$STDOUT")" = '["agent_id","context_tokens","dream","handoff_tokens","lease","over_handoff","session_id"]' ] ||
  fail "live context: key set (got $STDOUT)"
[ "$(jqs .dream)" = "null" ] || fail "live context: a small notebook wants no dream (got $(jqs .dream))"
[ "$(jqs .session_id)" = "$HS" ] || fail "live context: session_id"
[ "$(jqs .agent_id)" = "$HA2" ] || fail "live context: the current agent"
[ "$(jqs .lease)" = "2" ] || fail "live context: the current lease"
[ "$(jqs .context_tokens)" = "null" ] ||
  fail "live context: the stub's uuid has no transcript, so context_tokens is null (got $(jqs .context_tokens))"
run 0 "$MESA" live context --quiet
[ "$(jqs .lease)" = "2" ] || fail "live context --quiet: accepted and ignored (mesa task 1513)"
ok "live context: {session_id, agent_id, lease, context_tokens, dream} for the current agent; --quiet is an accepted no-op"

# ---- (i) the page sees one session id throughout ----
api 200 GET "/api/live"
[ "$(jqb .session.id)" = "$HS" ] || fail "GET /api/live: the same session id across the handoff"
[ "$(jqb .session.lease)" = "2" ] || fail "GET /api/live: the lease rides on the session"
[ "$(jqb '.turns | length')" = "16" ] || fail "GET /api/live: every turn, both sides of the swap (got $(jqb '.turns | length'))"
ok "GET /api/live: one session id and one transcript across the handoff — the page sees no break"

# ---- (j) handoff --quiet: the same key set as status --quiet ----
run 0 "$MESA" live status --quiet
printf '%s' "$STDOUT" >"$TMP/ho-status-quiet.json"
run 0 "$MESA" live handoff --quiet "a third generation"
[ "$(jqs .lease)" = "3" ] || fail "handoff --quiet: lease 3"
jq -e --slurpfile s "$TMP/ho-status-quiet.json" '(keys) == ($s[0] | keys)' <<<"$STDOUT" >/dev/null ||
  fail "handoff --quiet must print the same key set as status --quiet"
run 0 "$MESA" live handoff A note that mentions --quiet in passing.
[ "$(jqs .lease)" = "4" ] || fail "handoff: --quiet typed after the note lands in the note"
use_agent "$(jqs .agent_id)"
grep -q -- "Note: A note that mentions --quiet in passing." "$STUB_DIR/last-prompt" ||
  fail "handoff: --quiet after the note is note text"
ok "live handoff --quiet: the session's quiet shape (nothing to drop), and --quiet must come before the note"

# Ending stops the newest agent — the one the row names.
run 0 "$MESA" live status
HA_LAST=$(jqs .agent_id)
! run_marker "$HA_LAST" || fail "the current run is not stopped before live stop"
run 0 "$MESA" live stop
[ "$(jqs .status)" = "ended" ] || fail "live stop after handoffs: ended"
run_marker "$HA_LAST" ||
  fail "live stop stops the agent currently holding the session (no stop marker on $HA_LAST)"
# With the session ended there is nothing current to hand off: not_found,
# and nothing spawned. (The store-level race — ended between the spawn and
# the rebind — is a Rust test, `hand_off_live_session_refuses_an_ended_row…`.)
SPAWNS_BEFORE=$(spawns)
run 1 "$MESA" live handoff "after the end"
[ "$(jqe .error.code)" = "not_found" ] || fail "live handoff on an ended session: not_found"
[ "$(spawns)" = "$SPAWNS_BEFORE" ] || fail "live handoff on an ended session must spawn nothing"
run 0 "$MESA" live start --no-agent
run 1 "$MESA" live context
[ "$(jqe .error.code)" = "unavailable" ] || fail "live context with no agent bound: unavailable"
run 0 "$MESA" live stop >/dev/null
ok "live stop after handoffs stops the current agent; a handoff after the end is not_found spawning nothing; live context on a --no-agent session is unavailable"

# ---- (k) delegate results (mesa task 1359) ----
# A delegate posts what it found with `live result`; the driver's `listen`
# hands it out once, before any waiting turn, as a record whose `kind` is
# `result`. Never a turn, never on the page.
run 1 "$MESA" live result "nobody to hear it"
[ "$(jqe .error.code)" = "not_found" ] || fail "live result with no session: not_found"
grep -q 'naru live start' <<<"$STDERR" || fail "live result with no session must name naru live start"
run 0 "$MESA" live start "live gate project"
RS=$(jqs .id)
RA1=$(jqs .agent_id)
api 201 POST "/api/live/utterance" '{"text":"waiting behind a result"}'
run 0 "$MESA" live result "RESULT-ONE: the crash is in parse_row"
[ "$(jq -c 'keys' <<<"$STDOUT")" = '["artifact_id","created_at","delivered_at","id","kind","report_path","session_id","text"]' ] ||
  fail "live result: key set (got $STDOUT)"
[ "$(jqs .report_path)" = "null" ] && [ "$(jqs .artifact_id)" = "null" ] ||
  fail "live result with no --file: no report_path, no artifact (got $STDOUT)"
[ "$(jqs .kind)" = "result" ] && [ "$(jqs .session_id)" = "$RS" ] && [ "$(jqs .delivered_at)" = "null" ] ||
  fail "live result: kind result, the live session, undelivered (got $STDOUT)"
run 0 "$MESA" live listen --lease 1 --wait 0
[ "$(jqs .kind)" = "result" ] && [ "$(jqs .text)" = "RESULT-ONE: the crash is in parse_row" ] ||
  fail "listen hands out the result BEFORE the waiting turn (got $STDOUT)"
[ "$(jqs .delivered_at)" != "null" ] && [ "$(jqs 'has("role")')" = "false" ] ||
  fail "a delivered result is stamped and carries no turn keys (got $STDOUT)"
run 0 "$MESA" live status
[ "$(jqs .working_since)" != "null" ] || fail "a delivered result opens working_since"
run 0 "$MESA" live listen --lease 1 --wait 0
[ "$(jqs .role)" = "user" ] && [ "$(jqs .text)" = "waiting behind a result" ] && [ "$(jqs 'has("kind")')" = "false" ] ||
  fail "the next listen hands out the turn, unchanged, never the result again (got $STDOUT)"
run 0 "$MESA" live listen --lease 1 --wait 0
[ "$STDOUT" = "null" ] || fail "a result is handed out once (got $STDOUT)"
run 0 "$MESA" live turns
! grep -q "RESULT-ONE" <<<"$STDOUT" || fail "a result is never a turn"
api 200 GET "/api/live"
! grep -q "RESULT-ONE" <<<"$BODY" || fail "a result never reaches GET /api/live"
ok "live result: stored against the live session; listen hands it out once, before a waiting turn, as kind result; never a turn, never on the page"

# Landing digest (naru task 2646): a close's result carries the code state
# and a verification digest, so the voice need not `task show` it.
LREPO="$TMP/landing-repo"
mkdir -p "$LREPO"
git -C "$LREPO" init -q -b trunk
git -C "$LREPO" -c user.email=t@t -c user.name=t commit -q --allow-empty -m root
LPROJ=$("$MESA" project create "live landing digest" --no-git --path "$LREPO" | jq -r .id)
LT=$("$MESA" task create "$LPROJ" "a no-op landing" | jq -r .id)
"$MESA" task note "$LT" "Verified: nothing to change, no app exists" >/dev/null
run 0 env -u CLAUDE_CODE_SESSION_ID "$MESA" task update "$LT" --status done --no-artifact "no app exists"
run 0 "$MESA" live listen --lease 1 --wait 0
[ "$(jqs .kind)" = "result" ] || fail "a close lands as a result (got $STDOUT)"
grep -q "^Task $LT done: a no-op landing\. Commit/artifact: none recorded at close\. Code: no code change\. Verification: Verified: nothing to change, no app exists$" <<<"$(jqs .text)" ||
  fail "a no-op landing says no code change and carries the verify note (got $STDOUT)"
LT2=$("$MESA" task create "$LPROJ" "a real landing" | jq -r .id)
echo x >"$LREPO/f.txt"
git -C "$LREPO" add f.txt
git -C "$LREPO" -c user.email=t@t -c user.name=t commit -q -m "task $LT2: add f"
LSHA=$(git -C "$LREPO" log -1 --format=%h)
run 0 env -u CLAUDE_CODE_SESSION_ID "$MESA" task update "$LT2" --status done --result "f.txt added; checked by hand"
run 0 "$MESA" live listen --lease 1 --wait 0
grep -q "^Task $LT2 done: a real landing\. Code: commit $LSHA\. Verification: f.txt added; checked by hand$" <<<"$(jqs .text)" ||
  fail "a committed landing names the commit and the close's result (got $STDOUT)"
ok "landing result: first sentence unchanged, then the code state (commit, or no code change) and a verification digest"

run 1 "$MESA" live result "   "
[ "$(jqe .error.code)" = "validation" ] || fail "a blank result: validation"
run 1 "$MESA" live result "$(head -c 16385 /dev/zero | tr '\0' x)"
[ "$(jqe .error.code)" = "validation" ] || fail "a result over 16384 chars: validation"
run 0 "$MESA" live listen --lease 1 --wait 0
[ "$STDOUT" = "null" ] || fail "a refused result stores nothing (got $STDOUT)"
run 0 "$MESA" live result --quiet "a quiet finding"
[ "$(jq -c 'keys' <<<"$STDOUT")" = '["artifact_id","created_at","delivered_at","id","kind","report_path","session_id"]' ] ||
  fail "live result --quiet drops text alone (got $STDOUT)"
run 0 "$MESA" live listen --quiet --lease 1 --wait 0
[ "$(jqs .kind)" = "result" ] && [ "$(jqs 'has("text")')" = "false" ] ||
  fail "listen --quiet keeps kind and drops text on a result (got $STDOUT)"
run 0 "$MESA" live result A finding that mentions --quiet in passing.
[ "$(jqs .text)" = "A finding that mentions --quiet in passing." ] || fail "--quiet after the text is text"
run 0 "$MESA" live listen --lease 1 --wait 0
ok "live result: blank or over 16384 chars is validation storing nothing; --quiet drops text and keeps kind, and must come before the text"

# Report files (naru task 2650): --file keeps a copy beside the db that
# outlives /tmp, and --project also files it as that project's artifact.
RPROJ=$("$MESA" project create "live report project" --no-git | jq -r .id)
printf '# ACE-Step research\nruns locally\n' >"$TMP/acestep-research.md"
run 0 "$MESA" live result --file "$TMP/acestep-research.md" --project "live report project" "ACE-Step: report attached"
RRID=$(jqs .id)
RPATH=$(jqs .report_path)
RART=$(jqs .artifact_id)
[ "$RPATH" = "$TMP/live-reports/$RS/$RRID-acestep-research.md" ] || fail "live result --file: report_path beside the db (got $STDOUT)"
rm "$TMP/acestep-research.md"
[ "$(cat "$RPATH")" = "$(printf '# ACE-Step research\nruns locally')" ] || fail "the kept report outlives the source file"
run 0 "$MESA" artifact list "$RPROJ"
[ "$(jq -r --argjson a "$RART" '.[] | select(.id==$a) | .name' <<<"$STDOUT")" = "acestep-research.md" ] ||
  fail "live result --project: the report is an artifact of that project (got $STDOUT)"
api 200 GET "/api/projects/$RPROJ/artifacts"
[ "$(jq -r --argjson a "$RART" '.[] | select(.id==$a) | .content_type' <<<"$BODY")" = "text/markdown" ] ||
  fail "the Artifacts tab's route lists the report as markdown (got $BODY)"
run 0 "$MESA" live listen --lease 1 --wait 0
[ "$(jqs .report_path)" = "$RPATH" ] && [ "$(jqs .artifact_id)" = "$RART" ] ||
  fail "listen hands the driver the report_path and artifact_id (got $STDOUT)"
# An attachment that cannot be kept never vetoes the text (task 3151).
run 0 "$MESA" live result --project "live report project" "no file"
[ "$(jqs .report_path)" = "null" ] || fail "--project with no --file posts a plain result (got $STDOUT)"
case "$STDERR" in *"--project ignored"*) ;; *) fail "--project with no --file: stderr note (got $STDERR)" ;; esac
printf '\211PNG\377' >"$TMP/shot.png"
run 0 "$MESA" live result --file "$TMP/shot.png" "a picture"
[ "$(jqs .report_path)" = "null" ] || fail "a picture --file posts the text only (got $STDOUT)"
case "$STDERR" in *"was not kept"*) ;; *) fail "a picture --file: stderr note (got $STDERR)" ;; esac
run 0 "$MESA" live listen --lease 1 --wait 0
run 0 "$MESA" live listen --lease 1 --wait 0
run 1 "$MESA" live result --file "$TMP/nope.md" "missing"
[ "$(jqe .error.code)" = "validation" ] || fail "an unreadable --file: validation"
run 0 "$MESA" live listen --lease 1 --wait 0
[ "$STDOUT" = "null" ] || fail "a refused report stores nothing (got $STDOUT)"
ok "live result --file: copied beside the db, outlives the source, filed as the --project artifact, handed out by listen; --project with no --file and a picture --file still post the text"

# The handoff names the outgoing agent's running delegates, and the
# successor's listen leaves it running until they are done. A subagent
# transcript under the OUTGOING run's session uuid (each run has its own,
# naru task 1886), fresh and mid-turn, is a running delegate
# (agents::running_subagents_of_session).
delegate() { # <receipt> <stop_reason> — the crash-analysis delegate of that run
  local dir="$HOME/.claude/projects/-live-gate/$(run_session "$1")/subagents"
  mkdir -p "$dir"
  printf '{"agentType":"crash-analysis"}' >"$dir/agent-crash-abc.meta.json"
  printf '{"type":"assistant","message":{"stop_reason":"%s"}}\n' "$2" >"$dir/agent-crash-abc.jsonl"
}
delegate "$RA1" tool_use
run 0 "$MESA" live handoff "we were on the crash"
RA2=$(jqs .agent_id)
use_agent "$RA2"
grep -q "^- crash-analysis (agent-crash-abc)$" "$STUB_DIR/last-prompt" ||
  fail "the successor's prompt names the running delegate (got $(tail -3 "$STUB_DIR/last-prompt"))"
grep -q "still working when it handed off" "$STUB_DIR/last-prompt" || fail "the delegate block is introduced"
! run_marker "$RA1" || fail "a handoff must not stop an outgoing run with a running delegate"
run 0 "$MESA" live listen --lease 2 --wait 0
[ "$STDOUT" = "null" ] || fail "nothing queued yet (got $STDOUT)"
! run_marker "$RA1" || fail "a predecessor with a running delegate must not be stopped"
run 0 "$MESA" live result "RESULT-TWO: posted after the handoff"
delegate "$RA1" end_turn
run 0 "$MESA" live listen --lease 2 --wait 0
[ "$(jqs .kind)" = "result" ] && [ "$(jqs .text)" = "RESULT-TWO: posted after the handoff" ] ||
  fail "the successor's listen hands out the result the delegate posted after the handoff (got $STDOUT)"
run_marker "$RA1" || fail "once its delegate is done the predecessor is stopped (no stop marker on $RA1)"
wait_run_stopped "$RA1"
! run_marker "$RA2" || fail "the successor is never the one stopped"

# A listen the outgoing agent left waiting across its handoff ends in
# conflict on its next poll rather than taking the successor's result.
delegate "$RA2" tool_use
set +e
"$MESA" live listen --lease 2 --wait 30 >"$TMP/stale.out" 2>"$TMP/stale.err" &
STALE_PID=$!
set -e
sleep 1
run 0 "$MESA" live handoff "a second handoff while the delegate runs"
RA3=$(jqs .agent_id)
run 0 "$MESA" live result "RESULT-THREE: posted after the second handoff"
set +e
wait "$STALE_PID"
STALE_CODE=$?
set -e
[ "$STALE_CODE" = "1" ] && [ "$(jq -r .error.code <"$TMP/stale.err")" = "conflict" ] ||
  fail "a listen waiting across a handoff ends in conflict (exit $STALE_CODE, $(cat "$TMP/stale.err"))"
[ ! -s "$TMP/stale.out" ] || fail "the stale listen took nothing (got $(cat "$TMP/stale.out"))"
run 0 "$MESA" live listen --lease 3 --wait 0
[ "$(jqs .text)" = "RESULT-THREE: posted after the second handoff" ] ||
  fail "the successor gets the result the stale listen did not (got $STDOUT)"
! run_marker "$RA2" || fail "the deferred predecessor is not stopped while its delegate runs"
# A third handoff would overwrite that deferred predecessor, so it stops it;
# its own outgoing run RA3 has a delegate too, so it becomes the deferred one.
delegate "$RA3" tool_use
run 0 "$MESA" live handoff "a third handoff"
RA4=$(jqs .agent_id)
run_marker "$RA2" || fail "a handoff stops the predecessor still deferred from the last one (no stop marker on $RA2)"
! run_marker "$RA3" || fail "the new outgoing run is deferred, not stopped, while its delegate runs"
# And ending the conversation stops a deferred predecessor with the agent.
run 0 "$MESA" live listen --lease 4 --wait 0
! run_marker "$RA3" || fail "the new predecessor is deferred too"
! run_marker "$RA4" || fail "the current run is not stopped before live stop"
run 0 "$MESA" live stop
run_marker "$RA3" && run_marker "$RA4" ||
  fail "live stop stops the deferred predecessor and the current agent"
rm -rf "$HOME/.claude/projects/-live-gate"
run 0 "$MESA" live start "live gate project"
run 0 "$MESA" live handoff "no delegates this time"
use_agent "$(jqs .agent_id)"
! grep -q "still working when it handed off" "$STUB_DIR/last-prompt" || fail "no running delegate, no block"
run 0 "$MESA" live stop >/dev/null
ok "live handoff names the outgoing agent's running delegates; the successor's listen leaves it running until they finish, delivers the result posted after the handoff, then stops it once; a listen left waiting across a handoff is conflict; a later handoff or live stop stops a deferred predecessor"

# =====================================================================
# 16. Notice turns (mesa task 1157): telling the person the agent is stuck
# =====================================================================
#
# The live agent cannot report its own blocked state — a `claude --bg`
# session stuck on a permission prompt says nothing — so the PAGE detects it (`liveWatchdog.ts`, off the poll
# it already makes) and asks mesa to say so. The report is a `mesa` turn with
# a fixed sentence and `notice` set, written by the one Store method both
# surfaces share and deduped per working span, so two browsers racing the
# same poll cost one row and one utterance.

# ---- nothing live ----
run 1 "$MESA" live notice permission
[ "$(jqe .error.code)" = "not_found" ] || fail "live notice with nothing live: not_found"
grep -q 'naru live start' <<<"$STDERR" || fail "live notice with nothing live: the hint must name live start"
api 404 POST "/api/live/notice" '{"kind":"permission"}'
[ "$(jqb .error.code)" = "not_found" ] || fail "POST /api/live/notice with nothing live: not_found"
api 404 POST "/api/live/boards"
[ "$(jqb .error.code)" = "not_found" ] || fail "POST /api/live/boards with nothing live: not_found"
ok "live notice with nothing live: not_found on both surfaces"

# ---- the CLI: the turn's shape, and --quiet ----
rm -f "$STUB_DIR/blocked-id"
api 201 POST "/api/live" "{\"project_id\":$PROJ}"
NS=$(jqb .id)
NA=$(jqb .agent_id)
# The first poll of this conversation: the stub reports its job working, so
# the derived `blocked` is null — and that answer is cached for a few seconds.
api 200 GET "/api/live"
[ "$(jqb .blocked)" = "null" ] || fail "GET /api/live: blocked must be null for a working job (got $(jqb .blocked))"
BLOCKED_NULL_AT=$(date +%s)

run 0 "$MESA" live notice permission
NP=$(jqs .id)
[ "$(jqs .session_id)" = "$NS" ] || fail "notice: session_id"
[ "$(jqs .role)" = "naru" ] || fail "notice: role must be naru"
[ "$(jqs .notice)" = "permission" ] || fail "notice: kind (got $(jqs .notice))"
[ "$(jqs .text)" = "The agent is blocked on a permission prompt. Check the terminal." ] ||
  fail "notice: the fixed permission text (got $(jqs .text))"
[ "$(jqs .action)" = "null" ] || fail "notice: no action"
[ "$(jqs .target)" = "null" ] || fail "notice: no target"
[ "$(jqs .played_at)" = "null" ] || fail "notice: unplayed, so the page speaks it once"
ok "live notice permission: a mesa turn with the fixed sentence, no action, notice=permission"

run 0 "$MESA" live notice --quiet permission
[ "$(jq -c 'keys' <<<"$STDOUT")" = '["action","agent_id","board_id","created_at","delivered_at","id","image_path","notice","played_at","role","session_id","target","view"]' ] ||
  fail "notice --quiet: key set (got $(jq -c keys <<<"$STDOUT"))"
[ "$(jqs .notice)" = "permission" ] || fail "notice --quiet keeps notice"
[ "$(jqs .id)" = "$NP" ] || fail "dedupe: a second permission notice in one span must answer the existing id"
run 0 "$MESA" live notice permission
[ "$(jqs .id)" = "$NP" ] || fail "dedupe: a third permission notice in one span must answer the existing id"
run 0 "$MESA" live turns
[ "$(jqs 'map(select(.notice != null)) | length')" = "1" ] ||
  fail "dedupe: exactly one notice row after three calls (got $(jqs 'map(select(.notice != null)) | length'))"
[ "$(jqs 'map(select(.notice == null)) | length')" = "0" ] || fail "nothing else was written"
ok "live notice --quiet: drops text, keeps notice; a repeat answers the same id and writes nothing"

# ---- a new working span allows a fresh one ----
#
# The span is `COALESCE(working_since, started_at)`; taking the next
# utterance stamps `working_since`. The clock is second-grained, so a beat
# passes first — a notice and a stamp in the same second are one span.
api 201 POST "/api/live/utterance" '{"text":"carry on"}'
sleep 1.1
run 0 "$MESA" live listen --wait 1
run 0 "$MESA" live notice permission
[ "$(jqs .id)" != "$NP" ] || fail "a new working span must allow a fresh permission notice"
NP2=$(jqs .id)
run 0 "$MESA" live notice permission
[ "$(jqs .id)" = "$NP2" ] || fail "…and dedupes again within it"
ok "live notice: a fresh working span (the agent taking the next utterance) allows a fresh notice"

# ---- a bad kind, and no kind ----
run 2 "$MESA" live notice nonsense
[ -z "$STDOUT" ] || fail "live notice with a bad kind: stdout must be empty"
[ "$(jqe .error.code)" = "usage" ] || fail "live notice with a bad kind: usage, exit 2"
# `stalled` was a kind until mesa task 1218 removed it.
run 2 "$MESA" live notice stalled
[ "$(jqe .error.code)" = "usage" ] || fail "live notice stalled: a removed kind is usage, exit 2"
run 2 "$MESA" live notice
[ "$(jqe .error.code)" = "usage" ] || fail "live notice with no kind: usage, exit 2"
ok "live notice: a bad or missing kind is a usage error (exit 2, the sidebars rule)"

# ---- the API twin: the same Store method, the same dedupe ----
api 200 POST "/api/live/notice" '{"kind":"permission"}'
[ "$(jqb .id)" = "$NP2" ] || fail "one store: the API sees the CLI's notice as the existing one"
[ "$(jqb .notice)" = "permission" ] || fail "POST /api/live/notice: notice"
[ "$(jqb .role)" = "naru" ] || fail "POST /api/live/notice: role"
[ "$(jqb .text)" = "The agent is blocked on a permission prompt. Check the terminal." ] ||
  fail "POST /api/live/notice: the fixed text"
api 200 POST "/api/live/notice" '{"kind":"permission"}'
[ "$(jqb .id)" = "$NP2" ] || fail "POST /api/live/notice: a repeat is 200 with the existing turn"
api 422 POST "/api/live/notice" '{"kind":"nonsense"}'
[ "$(jqb .error.code)" = "validation" ] || fail "POST /api/live/notice bad kind: validation"
api 422 POST "/api/live/notice" '{"kind":"stalled"}'
[ "$(jqb .error.code)" = "validation" ] || fail "POST /api/live/notice removed kind stalled: validation"
api 422 POST "/api/live/notice" '{}'
[ "$(jqb .error.code)" = "validation" ] || fail "POST /api/live/notice no kind: validation"
raw POST "/api/live/notice" -d 'kind=permission'
[ "$STATUS" = "415" ] || fail "POST /api/live/notice without JSON Content-Type: expected 415, got $STATUS"
[ "$(jqb .error.code)" = "validation" ] || fail "POST /api/live/notice no Content-Type: error.code"
run 0 "$MESA" live turns
[ "$(jqs 'map(select(.notice != null)) | length')" = "2" ] ||
  fail "two notice rows across both surfaces (got $(jqs 'map(select(.notice != null)) | length'))"
ok "POST /api/live/notice: 200 the turn (created or existing), 422 for a bad/missing/removed kind, 415 without JSON"

# ---- POST /api/live/boards: the whiteboard's "New board" (mesa task 1580) ----
api 201 POST "/api/live/boards"
BLANK_ID=$(jqb .id)
[ "$(jqb .kind)" = "image" ] || fail "POST /api/live/boards: an image board"
[ "$(jqb .content_type)" = "image/svg+xml" ] || fail "POST /api/live/boards: svg content type"
api 200 GET "/api/live"
[ "$(jqb '.boards[-1].id')" = "$BLANK_ID" ] || fail "POST /api/live/boards: the blank board is the newest in GET /api/live"
raw GET "/api/live/boards/$BLANK_ID/render"
[ "$STATUS" = "200" ] || fail "the blank board renders: expected 200, got $STATUS"
grep -q '<svg' <<<"$BODY" || fail "the blank board renders an svg"
raw POST "/api/live/boards" -d 'x=1'
[ "$STATUS" = "415" ] || fail "POST /api/live/boards without JSON Content-Type: expected 415, got $STATUS"
ok "POST /api/live/boards: 404 with nothing live, 201 a blank image board that joins the poll and renders, 415 without JSON"

# ---- the board's saved ink: GET/PUT /api/live/boards/{id}/ink-state (mesa task 1582) ----
api 200 GET "/api/live/boards/$BLANK_ID/ink-state"
[ "$(jqb .state)" = "null" ] || fail "ink-state: nothing saved reads null (got $(jqb .state))"
[ "$(jqb .updated_at)" = "null" ] || fail "ink-state: nothing saved has no stamp"
api 200 PUT "/api/live/boards/$BLANK_ID/ink-state" \
  '{"v":1,"strokes":[[{"x":1,"y":2},{"x":3,"y":4}]],"images":[],"dirty":false}'
[ "$(jqb '.updated_at | type')" = "string" ] || fail "ink-state: PUT answers updated_at"
api 200 GET "/api/live/boards/$BLANK_ID/ink-state"
[ "$(jqb '.state.strokes[0][1].y')" = "4" ] || fail "ink-state: the saved body comes back (got $BODY)"
api 200 PUT "/api/live/boards/$BLANK_ID/ink-state" '{"strokes":[],"images":[],"dirty":true}'
api 200 GET "/api/live/boards/$BLANK_ID/ink-state"
[ "$(jqb '.state.dirty')" = "true" ] && [ "$(jqb '.state.strokes | length')" = "0" ] ||
  fail "ink-state: last write wins (got $BODY)"
api 422 PUT "/api/live/boards/$BLANK_ID/ink-state" '[1,2]'
[ "$(jqb .error.code)" = "validation" ] || fail "ink-state: a non-object body is validation"
api 404 GET "/api/live/boards/999999/ink-state"
api 404 PUT "/api/live/boards/999999/ink-state" '{}'
raw PUT "/api/live/boards/$BLANK_ID/ink-state" -d 'x=1'
[ "$STATUS" = "415" ] || fail "ink-state: a form-encoded PUT must be 415, got $STATUS"
api 200 GET "/api/live/boards/$BLANK_ID/ink-state"
[ "$(jqb '.state.dirty')" = "true" ] || fail "ink-state: the refused writes changed nothing"
ok "GET/PUT /api/live/boards/{id}/ink-state: null until saved, round trip, last write wins, 422 non-object, 404 unknown board, 415 without JSON"

# ---- GET /api/live: the derived blocked state ----
#
# A poll above (the blank board's) may have refreshed the cached null after
# the first one, so the wait below is measured from the latest poll.
BLOCKED_NULL_AT=$(date +%s)
#
# Read off `claude agents --json --all` by the session's job id, never
# stored, cached for a few seconds per job. A `run:<job>` receipt (naru task
# 1886) is a `-p` session with no permission prompt to wait on, so it reads
# null even when the stub lists a blocked job under its name; the derived
# state is for a legacy `--bg` receipt, which a session carrying one from
# before the move still has. Rebind this session to one ("deadbeef") the way
# an old row reads, with the run behind it stopped, and have the stub report
# that job blocked; the earlier null is served until its TTL runs out.
printf '%s\n' "$NA" > "$STUB_DIR/agents-id"
printf '%s\n' "$NA" > "$STUB_DIR/blocked-id"
api 200 GET "/api/live"
[ "$(jqb .blocked)" = "null" ] ||
  fail "GET /api/live: a run receipt is never blocked, whatever claude agents lists (got $(jqb .blocked))"
# …and its run being over is the one thing a run receipt does report (naru
# task 1894): `agent_ended` is null while the run lives, the terminal status
# once it is stopped, and the page's watchdog turns that edge into the
# `agent-ended` notice.
[ "$(jqb .agent_ended)" = "null" ] ||
  fail "GET /api/live: agent_ended must be null while the run lives (got $(jqb .agent_ended))"
run 0 "$MESA" run stop "$(run_id "$NA")"
wait_run_stopped "$NA"
api 200 GET "/api/live"
[ "$(jqb .agent_ended)" = "stopped" ] ||
  fail "GET /api/live: agent_ended must read stopped once the run is (got $(jqb .agent_ended))"
run 0 "$MESA" live notice agent-ended
NE=$(jqs .id)
[ "$(jqs .notice)" = "agent-ended" ] || fail "agent-ended notice: kind (got $(jqs .notice))"
[ "$(jqs .text)" = "The agent has stopped running. End the conversation and start a new one to keep talking." ] ||
  fail "agent-ended notice: the fixed text (got $(jqs .text))"
run 0 "$MESA" live notice agent-ended
[ "$(jqs .id)" = "$NE" ] || fail "agent-ended notice: a repeat in one span answers the existing id"
api 200 POST "/api/live/notice" '{"kind":"agent-ended"}'
[ "$(jqb .id)" = "$NE" ] || fail "POST /api/live/notice agent-ended: 200 with the existing turn"
ok "GET /api/live: agent_ended null while the run lives, stopped once it is; live notice agent-ended writes the fixed sentence once per span on both surfaces"
sqlite3 "$MESA_DB" "UPDATE live_sessions SET agent_id='deadbeef' WHERE id=$NS"
api 200 GET "/api/live"
[ "$(jqb .agent_ended)" = "null" ] ||
  fail "GET /api/live: a legacy bare receipt is never ended (got $(jqb .agent_ended))"
printf '%s\n' "deadbeef" > "$STUB_DIR/agents-id"
printf '%s\n' "deadbeef" > "$STUB_DIR/blocked-id"
BLOCKED_NULL_AT=$(date +%s)
ELAPSED=$(( $(date +%s) - BLOCKED_NULL_AT ))
[ "$ELAPSED" -ge 6 ] || sleep $(( 6 - ELAPSED ))
api 200 GET "/api/live"
[ "$(jqb .blocked)" = "permission prompt" ] ||
  fail "GET /api/live: blocked must carry the job's waitingFor once the stub reports it blocked (got $(jqb .blocked))"
[ "$(jqb .session.id)" = "$NS" ] || fail "GET /api/live: the same session"
BLOCKED_AT=$(date +%s)

# …but only when the reason names a permission prompt (mesa task 1293).
# `state: "blocked"` is upstream's single `requires_action` bucket and covers
# five reasons; `dialog open` is what an idle background `listen` presents,
# and speaking "the agent is blocked on a permission prompt" over it is a
# false alarm. The job is still blocked, the reason is not a prompt, so the
# derived `blocked` is null and the page's watchdog sees no rising edge.
printf '%s\n' "dialog open" > "$STUB_DIR/blocked-reason"
ELAPSED=$(( $(date +%s) - BLOCKED_AT ))
[ "$ELAPSED" -ge 6 ] || sleep $(( 6 - ELAPSED ))
api 200 GET "/api/live"
[ "$(jqb .blocked)" = "null" ] ||
  fail "GET /api/live: a blocked job whose reason is not a permission prompt must read null (got $(jqb .blocked))"
rm -f "$STUB_DIR/blocked-reason"
rm -f "$STUB_DIR/blocked-id"
# The CLI never reads it: `live status` is the stored session alone.
run 0 "$MESA" live status
[ "$(jq -c 'has("blocked")' <<<"$STDOUT")" = "false" ] || fail "blocked is derived on the API read, never a session field"
ok "GET /api/live: blocked is null for a working job or a run receipt, the job's waitingFor when claude agents reports a permission prompt, and null again when the blocked reason is not one"

# ---- the archive never sees a notice ----
run 0 "$MESA" live say "The heron says the agent is fine."
run 0 "$MESA" live memory search heron
[ "$(jqs 'map(select(.kind == "turn")) | length')" = "1" ] || fail "search: the agent's own turn is indexed"
run 0 "$MESA" live memory search permission
[ "$(jqs length)" = "0" ] || fail "search: a permission notice must not be in the archive"
ok "live memory search: a notice is not conversation content and is never indexed"

# ---- ended: nothing more can be reported ----
run 0 "$MESA" live stop >/dev/null
run 1 "$MESA" live notice permission
[ "$(jqe .error.code)" = "not_found" ] || fail "live notice after the end: not_found"
ok "live notice after the conversation ended: not_found"

# =====================================================================
# 17. The automatic dream (mesa task 1155): rest at a handoff, dream at a stop
# =====================================================================
#
# `mesa live memory dream` stays explicit-only between conversations, but the
# pass now also runs on its own, gated by one deterministic check
# (`live::dream_wanted`: over 1000 active words, or two entries whose token sets
# overlap by half): at a handoff — the outgoing agent announces a rest, the
# dream is started beside the successor, the session rests until the
# successor's first `listen` finds the dream job finished — and when a
# conversation ends. Since naru task 1690 the dream is a detached `naru __job
# dream` whose receipt is `pid:<n>`, and the stub's `hold-p` file is what
# keeps its claude call running (and the session resting) until the gate
# releases it.

# ---- (a) under threshold: context says no dream; a handoff rests nothing ----
rm -f "$STUB_DIR/done-ids"
run 0 "$MESA" live memory list
DW=$(jqs '[.[] | .body | [scan("\\S+")] | length] | add // 0')
[ "$DW" -le 1000 ] || fail "fixture: the notebook already holds $DW words, over the dream threshold"
run 0 "$MESA" live start "live gate project"
DS=$(jqs .id)
DA1=$(jqs .agent_id)
run 0 "$MESA" live context
[ "$(jqs .dream)" = "null" ] || fail "live context: no dream is due under threshold (got $(jqs .dream))"
SPAWNS_BEFORE=$(spawns)
run 0 "$MESA" live handoff "under threshold"
[ "$(jqs .id)" = "$DS" ] || fail "dream handoff (a): the same session"
[ "$(jqs .lease)" = "2" ] || fail "dream handoff (a): lease 2"
[ "$(jqs .resting_since)" = "null" ] || fail "a handoff under threshold must not rest the session (got $(jqs .resting_since))"
[ "$(spawns)" = "$((SPAWNS_BEFORE + 1))" ] ||
  fail "a handoff under threshold spawns the successor and nothing else (got $(( $(spawns) - SPAWNS_BEFORE )) spawns)"
DA2=$(jqs .agent_id)
[ "$DA2" != "$DA1" ] || fail "dream handoff (a): agent_id is the successor's receipt"
run_marker "$DA1" || fail "dream handoff (a): the outgoing run is stopped at the handoff"
[ -z "$STDERR" ] || fail "dream handoff (a): nothing on stderr (got: $STDERR)"
ok "the automatic dream: under threshold live context reports dream null and a handoff rests nothing and spawns no dream"

# ---- (b) two lookalike entries: context reports why, the handoff rests ----
run 0 "$MESA" live memory add "DREAM-DUP-A: prefers the roadmap read out first every morning."
DD_A=$(jqs .id)
run 0 "$MESA" live memory add "DREAM-DUP-B: prefers the roadmap read out first every evening."
DD_B=$(jqs .id)
run 0 "$MESA" live context
[ "$(jqs .dream)" = "entries $DD_A and $DD_B look alike" ] ||
  fail "live context: two lookalike entries are a dream reason naming both ids (got $(jqs .dream))"
# Held: the dream's claude call keeps running until the gate lets go, so the
# session provably rests on the job (the pid marker), not on a timer.
touch "$STUB_DIR/hold-p"
printf '%s' '{"edits":[],"contradictions":[],"report":"nothing"}' > "$STUB_DIR/dream-out.json"
SPAWNS_BEFORE=$(spawns)
DP_BASE=$(p_base dream)
run 0 "$MESA" live handoff "resting handoff"
[ "$(jqs .lease)" = "3" ] || fail "dream handoff (b): lease 3"
[ "$(jqs .status)" = "live" ] || fail "dream handoff (b): the session stays live"
[ "$(jqs .resting_since)" != "null" ] || fail "a handoff that dreams must rest the session (got $STDOUT)"
[ "$(spawns)" = "$((SPAWNS_BEFORE + 1))" ] ||
  fail "a handoff that dreams spawns the successor run alone (got $(( $(spawns) - SPAWNS_BEFORE )) spawns)"
wait_p dream $((DP_BASE + 1))
DA3=$(jqs .agent_id)
[ "$DA3" != "$DA2" ] || fail "dream handoff (b): agent_id is the successor's receipt (got $DA3)"
run_marker "$DA2" || fail "dream handoff (b): the outgoing run is stopped at the handoff, the rest unchanged"
DREAM_MARKER=$(sqlite3 "$MESA_DB" "SELECT dream_agent_id FROM live_sessions WHERE id=$DS")
case "$DREAM_MARKER" in pid:[0-9]*) ;; *) fail "the rest must wait on a pid:<n> marker (got $DREAM_MARKER)" ;; esac
[ "$(head -11 "$STUB_DIR/p-dream-flags")" = "$EXPECTED_DREAM_FLAGS" ] ||
  fail "the handoff's dream must go through the live-dream template (got $(head -11 "$STUB_DIR/p-dream-flags" | tr '\n' ' '))"
grep -q "You are tidying Naru's notebook between conversations" "$STUB_DIR/p-dream-prompt" ||
  fail "the handoff's dream must carry DREAM_PROMPT"
grep -q "DREAM-DUP-A" "$STUB_DIR/p-dream-prompt" && grep -q "DREAM-DUP-B" "$STUB_DIR/p-dream-prompt" ||
  fail "the handoff's dream must carry the active notebook"
[ -z "$STDERR" ] || fail "dream handoff (b): nothing on stderr (got: $STDERR)"
run 0 "$MESA" live status
[ "$(jqs .resting_since)" != "null" ] || fail "live status: resting_since rides on the session"
api 200 GET "/api/live"
[ "$(jqb .session.resting_since)" != "null" ] || fail "GET /api/live: resting_since must ride on the session"
[ "$(jq -c '.session | has("dream_agent_id")' <<<"$BODY")" = "false" ] ||
  fail "GET /api/live: the dream's receipt is store-only, never on the session"
run 1 "$MESA" live memory dream
[ "$(jqe .error.code)" = "conflict" ] || fail "the explicit dream verb is still conflict while a session rests"
ok "the automatic dream: two lookalike entries make context report why, and the handoff starts the dream job beside the successor and rests the session on its pid marker — on live status and GET /api/live"

# ---- (c) the successor's first listen waits out the rest, then wakes ----
api 201 POST "/api/live/utterance" '{"text":"said while resting"}'
# The dream's call is released a moment after listen starts waiting on it:
# the listen must hold the turn back until then, and hand it over once the
# job has exited.
( sleep 2; rm -f "$STUB_DIR/hold-p" ) &
T0=$(date +%s)
run 0 "$MESA" live listen --lease 3 --wait 0
[ "$(jqs .text)" = "said while resting" ] ||
  fail "listen --lease 3: once the dream job is done the queued utterance is handed over (got $STDOUT)"
[ $(( $(date +%s) - T0 )) -ge 1 ] || fail "listen must have waited for the held dream job"
! run_marker "$DA3" || fail "the woken successor's first listen stops only the predecessor, never itself"
wait_run_stopped "$DA2"
[ -z "$STDERR" ] || fail "a rest that ends before its cap warns about nothing (got: $STDERR)"
run 0 "$MESA" live status
[ "$(jqs .resting_since)" = "null" ] || fail "listen must wake the session: resting_since back to null (got $(jqs .resting_since))"
[ "$(jqs .lease)" = "3" ] || fail "a wake moves nothing but the rest"
api 200 GET "/api/live"
[ "$(jqb .session.resting_since)" = "null" ] || fail "GET /api/live: woken"
ok "the automatic dream: listen --lease waits while the dream job's pid is alive, wakes the session once it exits, hands the queued turn over; the predecessor run was stopped at the handoff"

# ---- (d) live stop: a dream over threshold, none under it ----
run 0 "$MESA" live say --lease 3 "A turn, so the summariser has something to read."
SPAWNS_BEFORE=$(spawns)
DP_BASE=$(p_base dream)
SP_BASE=$(p_base summary)
run 0 "$MESA" live stop
[ "$(jqs .status)" = "ended" ] || fail "live stop (over threshold): ended"
run_marker "$DA3" || fail "live stop writes the current run's stop marker"
[ "$(jqs .resting_since)" = "null" ] || fail "an ended session is never resting"
wait_p dream $((DP_BASE + 1))
wait_p summary $((SP_BASE + 1))
[ "$(spawns)" = "$SPAWNS_BEFORE" ] ||
  fail "live stop starts memory jobs, never another run (got $(( $(spawns) - SPAWNS_BEFORE )) spawns)"
[ "$(head -11 "$STUB_DIR/p-dream-flags")" = "$EXPECTED_DREAM_FLAGS" ] ||
  fail "live stop's dream must go through the live-dream template (got $(head -11 "$STUB_DIR/p-dream-flags" | tr '\n' ' '))"
[ "$(cat "$STUB_DIR/p-dream-cwd")" = "$WORKDIR" ] ||
  fail "live stop's dream runs in the conversation's project folder (got $(cat "$STUB_DIR/p-dream-cwd"))"
run 0 "$MESA" live memory delete "$DD_A"
run 0 "$MESA" live memory delete "$DD_B"
run 0 "$MESA" live start "live gate project"
run 0 "$MESA" live say "One turn, under threshold."
DP_BASE=$(p_base dream)
SP_BASE=$(p_base summary)
run 0 "$MESA" live stop
wait_p summary $((SP_BASE + 1))
no_new_p dream "$DP_BASE" "live stop under threshold must start the summariser alone"
[ "$(sed -n 5p "$STUB_DIR/p-summary-flags")" = "Live gate project: live $(jqs .id) summary" ] ||
  fail "live stop under threshold: the one job is the summariser (got $(sed -n 5p "$STUB_DIR/p-summary-flags"))"
rm -f "$STUB_DIR/dream-out.json" "$STUB_DIR/hold-p"
ok "the automatic dream: live stop starts the dream job beside the summariser over threshold and only the summariser under it, neither as an agent run"

# =====================================================================
# 18. Barge-in (mesa task 1595): `mesa live hook` and the live-barge-in.sh
#     built-in deliver mid-turn speech at the agent's next tool call
# =====================================================================
#
# A PreToolUse payload is answered with a deny whose reason carries the
# person's words, a PostToolUse payload with additionalContext. Only the
# naru-live main thread (agent_type naru-live, no agent_id) holding the
# current lease is answered; every other payload prints nothing and leaves
# the turns for `listen`. Delegate results are never claimed.

BI_DIR="$TMP/barge-in"
BI_BIN=$(cd "$(dirname "$MESA")" && pwd)
mkdir -p "$BI_DIR"
run 0 "$MESA" live start --no-agent
BI_ID=$(jqs .id)
BI_LEASE=$(jqs .lease)
# bi_transcript <session> <lease> -> a one-record transcript whose first user
# message is the drive line, as `prompt_with` writes it.
bi_transcript() {
  jq -nc --arg t "Drive naru live session $1 (lease $2)." \
    '{type:"user",message:{role:"user",content:$t}}' >"$BI_DIR/t.jsonl"
}
# bi_payload <event> [extra jq object merged in] -> a hook payload on stdout.
bi_payload() {
  local x=${2:-}
  [ -n "$x" ] || x='{}'
  jq -nc --arg e "$1" --arg p "$BI_DIR/t.jsonl" --argjson x "$x" \
    '{session_id:"s1",transcript_path:$p,cwd:"/tmp",agent_type:"naru-live",
      hook_event_name:$e,tool_name:"Bash",tool_input:{command:"ls"},tool_use_id:"tu1"} + $x'
}
bi_hook() { bi_payload "$@" | "$MESA" live hook; }
bi_say() { api 201 POST "/api/live/utterance" "$(jq -nc --arg t "$1" '{text:$t}')"; }

bi_transcript "$BI_ID" "$BI_LEASE"

# nothing waiting: empty, and the garbage / empty-stdin cases exit 0 silent
OUT=$(bi_hook PreToolUse); [ -z "$OUT" ] || fail "barge-in: no waiting turn prints nothing (got $OUT)"
OUT=$(printf 'not json' | "$MESA" live hook); [ -z "$OUT" ] || fail "barge-in: garbage stdin prints nothing"
OUT=$("$MESA" live hook </dev/null); [ -z "$OUT" ] || fail "barge-in: empty stdin prints nothing"
ok "barge-in: nothing waiting, garbage and empty stdin all print nothing and exit 0"

# PreToolUse: deny carrying the words; the turn is delivered
bi_say "stop and look at the build"
OUT=$(bi_hook PreToolUse)
[ "$(jq -r .hookSpecificOutput.permissionDecision <<<"$OUT")" = "deny" ] || fail "barge-in: PreToolUse must deny (got $OUT)"
[ "$(jq -r .hookSpecificOutput.hookEventName <<<"$OUT")" = "PreToolUse" ] || fail "barge-in: hookEventName (got $OUT)"
jq -r .hookSpecificOutput.permissionDecisionReason <<<"$OUT" | grep -q "stop and look at the build" ||
  fail "barge-in: the reason carries the person's words (got $OUT)"
jq -r .hookSpecificOutput.permissionDecisionReason <<<"$OUT" | grep -q "was NOT run" ||
  fail "barge-in: the reason says the call did not run"
OUT=$(bi_hook PreToolUse); [ -z "$OUT" ] || fail "barge-in: a claimed turn is not claimed twice (got $OUT)"
run 0 "$MESA" live listen --wait 0
[ "$STDOUT" = "null" ] || fail "barge-in: listen finds nothing after a claim (got $STDOUT)"
ok "barge-in: PreToolUse denies with the words once; listen gets nothing"

# PostToolUse: additionalContext, no 'NOT run' sentence
bi_say "also the tests"
OUT=$(bi_hook PostToolUse)
[ "$(jq -r .hookSpecificOutput.hookEventName <<<"$OUT")" = "PostToolUse" ] || fail "barge-in: PostToolUse shape (got $OUT)"
jq -r .hookSpecificOutput.additionalContext <<<"$OUT" | grep -q "also the tests" || fail "barge-in: additionalContext carries the words"
jq -r .hookSpecificOutput.additionalContext <<<"$OUT" | grep -q "NOT run" && fail "barge-in: PostToolUse must not say the call was not run"
ok "barge-in: PostToolUse answers additionalContext"

# two pending turns arrive together, in order
bi_say "first thing"; bi_say "second thing"
OUT=$(bi_hook PostToolUse)
CTX=$(jq -r .hookSpecificOutput.additionalContext <<<"$OUT")
[ "$(grep -n 'first thing' <<<"$CTX" | cut -d: -f1)" -lt "$(grep -n 'second thing' <<<"$CTX" | cut -d: -f1)" ] ||
  fail "barge-in: both turns, oldest first (got $CTX)"
ok "barge-in: two pending turns arrive in one output, in order"

# scoping: a subagent, another agent_type, another event, a wrong event all leave the turn
bi_say "keep me for listen"
OUT=$(bi_hook PreToolUse '{"agent_id":"a1"}'); [ -z "$OUT" ] || fail "barge-in: a subagent's tool call is not answered"
OUT=$(bi_hook PreToolUse '{"agent_type":"other"}'); [ -z "$OUT" ] || fail "barge-in: another agent_type is not answered"
OUT=$(bi_payload PreToolUse | jq -c 'del(.agent_type)' | "$MESA" live hook); [ -z "$OUT" ] || fail "barge-in: no agent_type is not answered"
OUT=$(bi_hook Stop); [ -z "$OUT" ] || fail "barge-in: another event is not answered"
ok "barge-in: subagent, other agent, other event are all left alone"

# lease: a forged lower/higher lease or another session id claims nothing
bi_transcript "$BI_ID" "$((BI_LEASE + 1))"
OUT=$(bi_hook PreToolUse); [ -z "$OUT" ] || fail "barge-in: a stale/forged lease must not steal turns"
bi_transcript "$((BI_ID + 99))" "$BI_LEASE"
OUT=$(bi_hook PreToolUse); [ -z "$OUT" ] || fail "barge-in: another session's drive line must not steal turns"
bi_transcript 0 0 && echo '{"type":"user","message":{"content":"hello"}}' >"$BI_DIR/t.jsonl"
OUT=$(bi_hook PreToolUse); [ -z "$OUT" ] || fail "barge-in: no drive line must not steal turns"
OUT=$(bi_payload PreToolUse | jq -c '.transcript_path="/nonexistent"' | "$MESA" live hook); [ -z "$OUT" ] || fail "barge-in: unreadable transcript prints nothing"
ok "barge-in: wrong lease, wrong session, no drive line, no transcript claim nothing"

# a text-block content and the old 'mesa' spelling are read too
jq -nc --arg t "Drive mesa live session $BI_ID (lease $BI_LEASE)." \
  '{type:"user",message:{role:"user",content:[{type:"text",text:$t}]}}' >"$BI_DIR/t.jsonl"
# a pending delegate result is not claimed
run 0 "$MESA" live result "delegate found a thing"
OUT=$(bi_hook PreToolUse)
jq -r .hookSpecificOutput.permissionDecisionReason <<<"$OUT" | grep -q "keep me for listen" ||
  fail "barge-in: block-content transcript with the mesa spelling is read (got $OUT)"
run 0 "$MESA" live listen --wait 0
[ "$(jqs .kind)" = "result" ] || fail "barge-in: the delegate result stays for listen (got $STDOUT)"
ok "barge-in: text-block + mesa-spelling drive line read; delegate result left for listen"

# a live-loop Bash command is never denied: the turn stays pending
bi_say "leave me for listen"
OUT=$(bi_hook PreToolUse '{"tool_input":{"command":"naru live listen --lease 1"}}'); [ -z "$OUT" ] || fail "barge-in: a naru live listen is never denied (got $OUT)"
OUT=$(bi_hook PreToolUse '{"tool_input":{"command":"cd /x && mesa live say hi"}}'); [ -z "$OUT" ] || fail "barge-in: a mesa live say is never denied (got $OUT)"
run 0 "$MESA" live listen --wait 0
[ "$(jqs .text)" = "leave me for listen" ] || fail "barge-in: the turn stayed pending for listen (got $STDOUT)"
ok "barge-in: PreToolUse never claims on a naru/mesa live command"

# an empty claim does not clear working_since
run 0 "$MESA" live listen --wait 0
[ "$STDOUT" = "null" ] || fail "barge-in: setup listen finds nothing"
run 0 "$MESA" live status
[ "$(jqs .working_since)" = "null" ] || fail "barge-in: an empty listen clears working_since"
bi_say "open the span"
bi_hook PostToolUse >/dev/null
run 0 "$MESA" live status
[ "$(jqs .working_since)" != "null" ] || fail "barge-in: a claim opens working_since"
OUT=$(bi_hook PostToolUse); [ -z "$OUT" ] || fail "barge-in: nothing left"
run 0 "$MESA" live status
[ "$(jqs .working_since)" != "null" ] || fail "barge-in: an empty claim must not clear working_since"
ok "barge-in: working_since cleared by an empty listen, opened by a claim, not cleared by an empty claim"

# the library built-in
run 0 "$MESA" library show live-barge-in.sh
jq -r .body <<<"$STDOUT" >"$BI_DIR/hook.sh"
[ "$(head -1 "$BI_DIR/hook.sh")" = "#!/usr/bin/env bash" ] || fail "barge-in: hook shebang"
bash -n "$BI_DIR/hook.sh" || fail "barge-in: hook script must parse"
bi_say "through the script"
bi_transcript "$BI_ID" "$BI_LEASE"
OUT=$(PATH="$BI_BIN:$PATH" bi_payload PreToolUse | PATH="$BI_BIN:$PATH" bash "$BI_DIR/hook.sh"); RC=$?
[ "$RC" = 0 ] || fail "barge-in: hook exits 0"
jq -r .hookSpecificOutput.permissionDecisionReason <<<"$OUT" | grep -q "through the script" ||
  fail "barge-in: the script passes the deny through (got $OUT)"
bi_say "not for the script"
mkdir -p "$BI_DIR/stub"
printf '#!/bin/sh\necho x >> "%s/calls"\n' "$BI_DIR" >"$BI_DIR/stub/naru"
cp "$BI_DIR/stub/naru" "$BI_DIR/stub/mesa"; chmod +x "$BI_DIR/stub/naru" "$BI_DIR/stub/mesa"
OUT=$(bi_payload PreToolUse '{"agent_type":"ordinary"}' | PATH="$BI_DIR/stub:$PATH" bash "$BI_DIR/hook.sh"); RC=$?
[ "$RC" = 0 ] && [ -z "$OUT" ] || fail "barge-in: a non-naru-live payload exits 0 silently"
[ ! -e "$BI_DIR/calls" ] || fail "barge-in: an ordinary payload must never spawn naru"
OUT=$(printf 'garbage' | bash "$BI_DIR/hook.sh"); [ $? = 0 ] && [ -z "$OUT" ] || fail "barge-in: garbage through the script"
run 0 "$MESA" live listen --wait 0
[ "$(jqs .text)" = "not for the script" ] || fail "barge-in: the non-naru-live payload left its turn (got $STDOUT)"
run 0 "$MESA" live stop
ok "barge-in: live-barge-in.sh parses, passes the deny through, ignores ordinary sessions"

# =====================================================================
# 19. Ambient request (naru task 1813): `naru live ambient` asks the host
# =====================================================================
#
# The agent cannot switch the native host's ambient mode itself, so the CLI
# writes a pending request on the session; the host page reports its state in
# the route report's `ambient` key and acts on the request once. Unavailable
# unless a host reported within 10s (the store's clock); a report matching the
# request clears it.

api 201 POST "/api/live" "{\"project_id\":$PROJ}"
AMB_LEASE=$(jqb .lease)
run 0 "$MESA" live status
[ "$(jqs .ambient)" = "null" ] || fail "ambient: no host report reads null (got $(jqs .ambient))"
[ "$(jqs .ambient_request)" = "null" ] || fail "ambient: no request reads null"
run 1 "$MESA" live ambient on --lease "$AMB_LEASE" --say "x"
[ "$(jqe .error.code)" = "unavailable" ] || fail "live ambient with no host report: unavailable (got $STDERR)"
run 0 "$MESA" live turns
[ "$(jqs length)" = "0" ] || fail "ambient unavailable: the --say turn must not be written"
run 0 "$MESA" live status
[ "$(jqs .ambient_request)" = "null" ] || fail "ambient unavailable: nothing written"
ok "live ambient with no host report: unavailable, no turn, ambient and ambient_request stay null"

api 200 POST "/api/live/route" '{"route":"#/","ambient":false}'
run 0 "$MESA" live status
[ "$(jqs .ambient)" = "false" ] || fail "route report ambient:false (got $(jqs .ambient))"
api 200 POST "/api/live/route" '{"route":"#/"}'
run 0 "$MESA" live status
[ "$(jqs .ambient)" = "false" ] || fail "a report omitting ambient leaves it false (got $(jqs .ambient))"
AMB_SEQ=$(jqs .ambient_request_seq)
ok "POST /api/live/route: ambient is reported, and omitting it leaves the stored value"

run 0 "$MESA" live ambient on --lease "$AMB_LEASE" --say "  Going quiet.  "
[ "$(jqs .ambient_request)" = "true" ] || fail "live ambient on: ambient_request (got $(jqs .ambient_request))"
[ "$(jqs .ambient_request_seq)" = "$((AMB_SEQ + 1))" ] || fail "live ambient on: seq bumped (got $(jqs .ambient_request_seq), was $AMB_SEQ)"
run 0 "$MESA" live turns
[ "$(jqs 'map(select(.text == "Going quiet.")) | length')" = "1" ] || fail "live ambient --say: the trimmed turn is in live turns"
ok "live ambient on --say: ambient_request true, seq bumped, the trimmed spoken turn written"

run 0 "$MESA" live ambient off --quiet
AMB_QUIET=$STDOUT
run 0 "$MESA" live status
[ "$(jq -S . <<<"$AMB_QUIET")" = "$(jq -S . <<<"$STDOUT")" ] ||
  fail "live ambient --quiet: must equal the full session"
ok "live ambient --quiet: nothing to drop, equals the full session"

AMB_SEQ2=$(jqs .ambient_request_seq)
AMB_REQ2=$(jqs .ambient_request)
run 1 "$MESA" live ambient on --lease 99 --say "stale"
[ "$(jqe .error.code)" = "conflict" ] || fail "live ambient with a stale lease: conflict (got $STDERR)"
run 0 "$MESA" live status
[ "$(jqs .ambient_request_seq)" = "$AMB_SEQ2" ] && [ "$(jqs .ambient_request)" = "$AMB_REQ2" ] ||
  fail "a stale lease must write nothing"
run 0 "$MESA" live turns
[ "$(jqs 'map(select(.text == "stale")) | length')" = "0" ] || fail "a stale lease must write no turn"
ok "live ambient --lease 99: conflict, nothing written"

api 200 POST "/api/live/route" '{"route":"#/","ambient":true}'
run 0 "$MESA" live status
[ "$(jqs .ambient)" = "true" ] || fail "host report ambient:true (got $(jqs .ambient))"
[ "$(jqs .ambient_request)" = "null" ] || fail "a matching report clears the request (got $(jqs .ambient_request))"
AMB_SEQ3=$(jqs .ambient_request_seq)
run 0 "$MESA" live ambient on
[ "$(jqs .ambient_request)" = "null" ] && [ "$(jqs .ambient_request_seq)" = "$AMB_SEQ3" ] ||
  fail "asking for the state the host already reports clears the request and does not bump seq"
ok "a matching host report clears the request; an already-satisfied ask bumps nothing"
run 0 "$MESA" live stop

# =====================================================================
# 20. Interrupt (naru task 1889): `naru live interrupt` / POST /api/live/interrupt
# =====================================================================
#
# A barge-in cuts the agent's turn with the runner's urgent send: one
# control_request interrupt, then a fixed Naru wake note (the lease and no
# person text) as the next user message. The stub holds a turn open while
# $STUB_DIR/hold-turn exists and ends it on the interrupt.

run 1 "$MESA" live interrupt
[ "$(jqe .error.code)" = "not_found" ] || fail "live interrupt with no session: not_found (got $STDERR)"
api 404 POST "/api/live/interrupt" '{}'
[ "$(jqb .error.code)" = "not_found" ] || fail "POST interrupt with no session: not_found"

run 0 "$MESA" live start --no-agent
run 1 "$MESA" live interrupt
[ "$(jqe .error.code)" = "unavailable" ] || fail "live interrupt with no agent: unavailable (got $STDERR)"
api 503 POST "/api/live/interrupt" '{}'
[ "$(jqb .error.code)" = "unavailable" ] || fail "POST interrupt with no agent: unavailable"
run 0 "$MESA" live stop
ok "interrupt: no session is not_found, no agent unavailable (CLI and route)"

run 0 "$MESA" live start
INT_AGENT=$(jqs .agent_id)
INT_LEASE=$(jqs .lease)
use_agent "$INT_AGENT"
INT_JOB=$(run_id "$INT_AGENT")
INT_LOG="$STUB_DIR/runs/$INT_JOB/stdin.log"
count_lines() { { grep -c -- "$1" "$INT_LOG" 2>/dev/null || true; } | head -1; }

# Idle (no turn in flight, run not mid-turn): the run answers, the cut is a no-op
# beyond the note, so first prove the held case.
touch "$STUB_DIR/hold-turn"
run 0 "$MESA" run send "$INT_JOB" "long job"
wait_for "the held turn to reach the stub" bash -c "grep -q 'long job' '$INT_LOG' 2>/dev/null"
run 0 "$MESA" live interrupt --quiet
[ "$(jqs .interrupted)" = "true" ] && [ "$(jqs .job)" = "$INT_JOB" ] || fail "live interrupt: interrupted true (got $STDOUT)"
wait_for "the wake note to reach the stub" bash -c "grep -q 'naru live listen --lease' '$INT_LOG'"
[ "$(count_lines '"subtype":"interrupt"')" = "1" ] || fail "exactly one control_request interrupt (got $(count_lines '"subtype":"interrupt"'))"
CTRL_N=$(grep -n '"subtype":"interrupt"' "$INT_LOG" | head -1 | cut -d: -f1)
NOTE_N=$(grep -n 'naru live listen --lease' "$INT_LOG" | head -1 | cut -d: -f1)
[ "$CTRL_N" -lt "$NOTE_N" ] || fail "the interrupt must precede the wake note ($CTRL_N vs $NOTE_N)"
NOTE_LINE=$(sed -n "${NOTE_N}p" "$INT_LOG")
[ "$(jq -r .type <<<"$NOTE_LINE")" = user ] || fail "the wake note must arrive as a user message ($NOTE_LINE)"
grep -q -- "--lease $INT_LEASE\`" <<<"$NOTE_LINE" || fail "the wake note names the current lease $INT_LEASE ($NOTE_LINE)"
[ "$(count_lines 'naru live listen --lease')" = "1" ] || fail "exactly one wake note"
ok "live interrupt: one control_request interrupt, then the fixed wake note naming lease $INT_LEASE as the next user message"

# The same over the route, with a second held turn.
touch "$STUB_DIR/hold-turn"
run 0 "$MESA" run send "$INT_JOB" "second long job"
wait_for "the second held turn" bash -c "grep -q 'second long job' '$INT_LOG' 2>/dev/null"
api 200 POST "/api/live/interrupt" '{}'
[ "$(jqb .interrupted)" = "true" ] || fail "POST interrupt: interrupted true (got $BODY)"
wait_for "the second wake note" bash -c "[ \"\$(grep -c 'naru live listen --lease' '$INT_LOG')\" = 2 ]"
[ "$(count_lines '"subtype":"interrupt"')" = "2" ] || fail "POST interrupt: one more control_request (got $(count_lines '"subtype":"interrupt"'))"
ok "POST /api/live/interrupt: same JSON, one more interrupt and wake note"

# The route's gates.
raw POST "/api/live/interrupt" -H "Host: evil.example:$PORT" -H 'Content-Type: application/json' -d '{}'
[ "$STATUS" = "403" ] || fail "POST interrupt with a foreign Host: 403 (got $STATUS)"
raw POST "/api/live/interrupt" -H 'Content-Type: text/plain' -d '{}'
[ "$STATUS" = "415" ] || fail "POST interrupt without application/json: 415 (got $STATUS)"
NOTES_BEFORE=$(count_lines 'naru live listen --lease')
[ "$NOTES_BEFORE" = "2" ] || fail "a refused interrupt must send nothing (notes $NOTES_BEFORE)"
ok "POST /api/live/interrupt: foreign Host 403, non-JSON 415, nothing sent"

# A run that is not mid-turn writes nothing.
run 0 "$MESA" run stop "$INT_JOB"
wait_run_stopped "$INT_AGENT"
run 0 "$MESA" live interrupt
[ "$(jqs .interrupted)" = "false" ] && [ "$(jqs .status)" = "stopped" ] || fail "live interrupt on an ended run: interrupted false (got $STDOUT)"
api 200 POST "/api/live/interrupt" '{}'
[ "$(jqb .interrupted)" = "false" ] || fail "POST interrupt on an ended run: interrupted false (got $BODY)"
[ "$(count_lines 'naru live listen --lease')" = "2" ] || fail "an ended run must be sent nothing"
ok "interrupt on an ended run: {interrupted:false,status:stopped}, nothing sent"
run 0 "$MESA" live stop

# Under --lan the route is present and gated (agent access relaxes like speaker).
"$MESA" serve --lan --port "$LAN_PORT" >"$TMP/lan2.log" 2>&1 &
LAN_PID=$!
for _ in $(seq 1 50); do curl -sf "$LAN_BASE/api/projects" >/dev/null 2>&1 && break; sleep 0.1; done
STATUS=$(curl -s -o "$TMP/body" -w '%{http_code}' -X POST -H 'Content-Type: application/json' -d '{}' "$LAN_BASE/api/live/interrupt")
[ "$STATUS" = "404" ] || fail "--lan: a local JSON interrupt reaches the handler (no session: 404, got $STATUS)"
STATUS=$(curl -s -o "$TMP/body" -w '%{http_code}' -X POST -H 'Content-Type: text/plain' -d '{}' "$LAN_BASE/api/live/interrupt")
[ "$STATUS" = "415" ] || fail "--lan: non-JSON interrupt is 415 (got $STATUS)"
kill "$LAN_PID" 2>/dev/null || true
wait "$LAN_PID" 2>/dev/null || true
LAN_PID=
ok "--lan: POST /api/live/interrupt is present and Content-Type gated"

# ---- crash recovery note (naru task 2012) ----
# `live handoff --recover` with no note: one tool-less `-p` call reads the prior
# transcript and its answer becomes the successor's note; a failed call falls
# back to a fixed sentence and the handoff still goes through.
"$MESA" live stop >/dev/null 2>&1 || true
run 0 "$MESA" live start "live gate project"
RS=$(jqs .id)
run 0 "$MESA" live say "RECOVERY-TURN: item 3 is pending."
RC_BASE=$(p_base recovery)
SPAWNS_BEFORE=$(spawns)
printf '%s' '{"note":"RECOVERY-NOTE-MARKER: item 3 pending."}' > "$STUB_DIR/recovery-out.json"
run 0 "$MESA" live handoff --recover
[ "$(jqs .id)" = "$RS" ] || fail "handoff --recover: the same session"
[ "$(jqs .status)" = "live" ] || fail "handoff --recover: still live"
wait_p recovery $((RC_BASE + 1))
[ "$(pc recovery)" = "$((RC_BASE + 1))" ] || fail "handoff --recover: exactly one recovery call"
grep -q -- '--bg' "$STUB_DIR/p-recovery-flags" && fail "the recovery call must not be --bg"
grep -q 'RECOVERY-TURN' "$STUB_DIR/p-recovery-prompt" || fail "the recovery prompt carries the transcript"
[ "$(spawns)" = "$((SPAWNS_BEFORE + 1))" ] || fail "handoff --recover spawns exactly one successor"
use_agent "$(jqs .agent_id)"
grep -q 'RECOVERY-NOTE-MARKER' "$STUB_DIR/last-prompt" || fail "the successor's prompt carries the recovery note"
# A failing call: fallback sentence, still handed off.
rm -f "$STUB_DIR/recovery-out.json"
run 0 "$MESA" live handoff --recover
[ "$(jqs .status)" = "live" ] || fail "handoff --recover with a failing call: still live"
use_agent "$(jqs .agent_id)"
grep -q 'previous agent crashed; no note' "$STUB_DIR/last-prompt" || fail "a failed recovery call falls back to the fixed sentence"
ok "live handoff --recover: one tool-less call writes the note into the successor's prompt; a failure falls back"

kill "$SERVER_PID" 2>/dev/null || true
wait "$SERVER_PID" 2>/dev/null || true
SERVER_PID=

# Recycle (naru task 2402): an always-on serve tick hands the conversation off
# itself once the idle agent's context reaches live::recycle_tokens (a fifth
# over live.handoff-tokens, 180000 by default), with a recovery-style note.
# The run's context is read from a synthetic transcript under its session uuid.
"$MESA" live stop >/dev/null 2>&1 || true
run 0 "$MESA" live start "live gate project"
RY_OLD=$(jqs .agent_id)
RY_LEASE=$(jqs .lease)
use_agent "$RY_OLD"
wait_for "the recycled run to go idle" bash -c "[ \"\$(jq -r .status '$RUNS/$(run_id "$RY_OLD")/job.json')\" = idle ]"
RY_TX="$HOME/.claude/projects/-live-gate/$(run_session "$RY_OLD").jsonl"
mkdir -p "$(dirname "$RY_TX")"
ry_context() { # <tokens> — the run's newest main-thread turn occupies that much
  printf '{"type":"assistant","timestamp":"2026-11-07T00:00:00Z","message":{"id":"m1","role":"assistant","model":"claude-opus-5-5","content":[{"type":"text","text":"hi"}],"usage":{"input_tokens":1,"cache_read_input_tokens":%s,"cache_creation_input_tokens":0,"output_tokens":5}}}\n' "$(($1 - 1))" >"$RY_TX"
}
ry_context 179999
printf '%s' '{"note":"RECYCLE-NOTE-MARKER: still on item 3."}' > "$STUB_DIR/recovery-out.json"
RY_RC=$(p_base recovery)
PORT=$(free_port)
MESA_WATCH_LIVE_RECYCLE_TICK_MS=300 "$MESA" serve --port "$PORT" >"$TMP/serve-recycle.log" 2>&1 &
SERVER_PID=$!
for _ in $(seq 1 50); do
  curl -fs "http://127.0.0.1:$PORT/api/version" >/dev/null 2>&1 && break
  sleep 0.1
done
sleep 1.5
run 0 "$MESA" live status
[ "$(jqs .agent_id)" = "$RY_OLD" ] || fail "recycle: one token under the ceiling must not hand off (got $(jqs .agent_id))"
[ "$(pc recovery)" = "$RY_RC" ] || fail "recycle: under the ceiling writes no note"
ry_context 180000
wait_for "the recycle handoff" bash -c "[ \"\$('$MESA' live status | jq -r .agent_id)\" != '$RY_OLD' ]"
run 0 "$MESA" live status
RY_NEW=$(jqs .agent_id)
[ "$(jqs .status)" = "live" ] || fail "recycle: the session stays live"
[ "$(jqs .lease)" = "$((RY_LEASE + 1))" ] || fail "recycle: the lease is bumped (got $(jqs .lease))"
[ "$(pc recovery)" = "$((RY_RC + 1))" ] || fail "recycle: exactly one note call"
grep -q 'context grew too large' "$STUB_DIR/p-recovery-prompt" || fail "recycle: the note prompt says why"
use_agent "$RY_NEW"
grep -q 'RECYCLE-NOTE-MARKER' "$STUB_DIR/last-prompt" || fail "recycle: the successor's prompt carries the note"
wait_run_stopped "$RY_OLD"
grep -q "live-recycle: session .* handed off at 180000 context tokens" "$TMP/serve-recycle.log" ||
  fail "recycle: the serve log names the handoff ($(cat "$TMP/serve-recycle.log"))"
sleep 1.5
run 0 "$MESA" live status
[ "$(jqs .agent_id)" = "$RY_NEW" ] || fail "recycle: the fresh successor is not recycled again"
kill "$SERVER_PID" 2>/dev/null || true
wait "$SERVER_PID" 2>/dev/null || true
SERVER_PID=
"$MESA" live stop >/dev/null 2>&1 || true
rm -rf "$HOME/.claude/projects/-live-gate" "$STUB_DIR/recovery-out.json"
ok "recycle: an idle agent at the ceiling is handed off once with a note (lease bumped, old run stopped); one token under is left alone"

# Idle handoff and keep-warm (naru task 2682): a quiet conversation whose agent
# holds a big context is handed off by the same tick (30 minutes quiet, 70000
# tokens), with a note saying why; a big agent that is not handed off (here:
# the threshold pushed out of reach, standing in for blocked delegates) gets one
# `cache-warm` turn once its transcript and the turns are 45 minutes old, and a
# small agent gets neither.
if command -v sqlite3 >/dev/null; then
  "$MESA" live stop >/dev/null 2>&1 || true
  run 0 "$MESA" live start "live gate project"
  IH_OLD=$(jqs .agent_id)
  IH_LEASE=$(jqs .lease)
  use_agent "$IH_OLD"
  wait_for "the idle-handoff run to go idle" bash -c "[ \"\$(jq -r .status '$RUNS/$(run_id "$IH_OLD")/job.json')\" = idle ]"
  RY_TX="$HOME/.claude/projects/-live-gate/$(run_session "$IH_OLD").jsonl"
  mkdir -p "$(dirname "$RY_TX")"
  age_session() { # <minutes> — the conversation and the transcript went quiet that long ago
    sqlite3 "$MESA_DB" \
      "UPDATE live_sessions SET speaker_seen_at = NULL, working_since = NULL, started_at = datetime('now','-$1 minutes') WHERE status = 'live';
       UPDATE live_turns SET created_at = datetime('now','-$1 minutes')
         WHERE session_id = (SELECT id FROM live_sessions WHERE status = 'live');"
    touch -t "$(date -v-"$1"M +%Y%m%d%H%M)" "$RY_TX"
  }
  warms() { sqlite3 "$MESA_DB" "SELECT count(*) FROM live_turns WHERE notice = 'cache-warm'"; }
  printf '%s' '{"note":"IDLE-NOTE-MARKER: waiting for the next topic."}' > "$STUB_DIR/recovery-out.json"

  # Small agent, long quiet: neither a handoff nor a warm turn.
  ry_context 40000
  age_session 120
  PORT=$(free_port)
  MESA_WATCH_LIVE_RECYCLE_TICK_MS=300 "$MESA" serve --port "$PORT" >"$TMP/serve-idle.log" 2>&1 &
  SERVER_PID=$!
  for _ in $(seq 1 50); do
    curl -fs "http://127.0.0.1:$PORT/api/version" >/dev/null 2>&1 && break
    sleep 0.1
  done
  sleep 2
  run 0 "$MESA" live status
  [ "$(jqs .agent_id)" = "$IH_OLD" ] || fail "idle handoff: a small agent must not be handed off"
  [ "$(warms)" = 0 ] || fail "keep-warm: a small agent is never warmed"
  kill "$SERVER_PID" 2>/dev/null || true
  wait "$SERVER_PID" 2>/dev/null || true
  SERVER_PID=

  # Big agent, quiet for 31 minutes: handed off, no warm turn.
  ry_context 100000
  age_session 31
  IH_RC=$(p_base recovery)
  PORT=$(free_port)
  MESA_WATCH_LIVE_RECYCLE_TICK_MS=300 "$MESA" serve --port "$PORT" >"$TMP/serve-idle.log" 2>&1 &
  SERVER_PID=$!
  for _ in $(seq 1 50); do
    curl -fs "http://127.0.0.1:$PORT/api/version" >/dev/null 2>&1 && break
    sleep 0.1
  done
  # Not before the person has said something to this agent: a successor
  # nobody spoke to is never handed off on its predecessor's quiet.
  sleep 2
  run 0 "$MESA" live status
  [ "$(jqs .agent_id)" = "$IH_OLD" ] || fail "idle handoff: an agent nobody spoke to must not be handed off"
  sqlite3 "$MESA_DB" \
    "INSERT INTO live_turns (session_id, role, text, agent_id, created_at, delivered_at)
       SELECT id, 'user', 'hello there', agent_id, datetime('now','-31 minutes'), datetime('now','-31 minutes')
       FROM live_sessions WHERE status = 'live';"
  wait_for "the idle handoff" bash -c "[ \"\$('$MESA' live status | jq -r .agent_id)\" != '$IH_OLD' ]"
  run 0 "$MESA" live status
  IH_NEW=$(jqs .agent_id)
  [ "$(jqs .lease)" = "$((IH_LEASE + 1))" ] || fail "idle handoff: the lease is bumped"
  [ "$(pc recovery)" = "$((IH_RC + 1))" ] || fail "idle handoff: exactly one note call"
  grep -q 'conversation went quiet' "$STUB_DIR/p-recovery-prompt" || fail "idle handoff: the note prompt says why"
  use_agent "$IH_NEW"
  grep -q 'IDLE-NOTE-MARKER' "$STUB_DIR/last-prompt" || fail "idle handoff: the successor's prompt carries the note"
  grep -q "live-recycle: session .* handed off at 100000 context tokens (quiet for 3[0-9] min)" "$TMP/serve-idle.log" ||
    fail "idle handoff: the serve log names the reason ($(cat "$TMP/serve-idle.log"))"
  [ "$(warms)" = 0 ] || fail "idle handoff: a handed-off agent is not warmed"
  kill "$SERVER_PID" 2>/dev/null || true
  wait "$SERVER_PID" 2>/dev/null || true
  SERVER_PID=

  # Big agent, handoff out of reach: one warm turn once 46 minutes old.
  wait_for "the successor run to go idle" bash -c "[ \"\$(jq -r .status '$RUNS/$(run_id "$IH_NEW")/job.json')\" = idle ]"
  RY_TX="$HOME/.claude/projects/-live-gate/$(run_session "$IH_NEW").jsonl"
  ry_context 100000
  age_session 30
  PORT=$(free_port)
  NARU_LIVE_IDLE_HANDOFF_SECS=999999 MESA_WATCH_LIVE_RECYCLE_TICK_MS=300 "$MESA" serve --port "$PORT" >"$TMP/serve-warm.log" 2>&1 &
  SERVER_PID=$!
  for _ in $(seq 1 50); do
    curl -fs "http://127.0.0.1:$PORT/api/version" >/dev/null 2>&1 && break
    sleep 0.1
  done
  sleep 1.5
  [ "$(warms)" = 0 ] || fail "keep-warm: 30 minutes quiet is not due"
  age_session 46
  wait_for "the keep-warm turn" bash -c "[ \"\$(sqlite3 '$MESA_DB' \"SELECT count(*) FROM live_turns WHERE notice = 'cache-warm'\")\" = 1 ]"
  sleep 1.5
  [ "$(warms)" = 1 ] || fail "keep-warm: exactly one, the ping's own turn stops a repeat"
  kill "$SERVER_PID" 2>/dev/null || true
  wait "$SERVER_PID" 2>/dev/null || true
  SERVER_PID=
  "$MESA" live stop >/dev/null 2>&1 || true
  rm -rf "$HOME/.claude/projects/-live-gate" "$STUB_DIR/recovery-out.json"
  ok "idle handoff: a big quiet agent is handed off once with a note; a small one is left alone; a big one kept is warmed once after 45 minutes"
fi

# One listener per lease (naru task 2072): a second lease-carrying listen
# supersedes the first, which delivers nothing; the newest gets the result.
SUP_DB="$TMP/supersede.db"
SUP_OUT="$TMP/supersede"
(
  export MESA_DB="$SUP_DB"
  "$MESA" live start --no-agent >/dev/null || exit 1
  "$MESA" live listen --lease 1 --wait 20 >"$SUP_OUT.a.out" 2>"$SUP_OUT.a.err" &
  A_PID=$!
  sleep 1
  "$MESA" live listen --lease 1 --wait 20 >"$SUP_OUT.b.out" 2>"$SUP_OUT.b.err" &
  B_PID=$!
  sleep 1
  "$MESA" live result "supersede-check" >/dev/null
  A_RC=0; wait "$A_PID" || A_RC=$?
  B_RC=0; wait "$B_PID" || B_RC=$?
  echo "$A_RC $B_RC" >"$SUP_OUT.rc"
  "$MESA" live stop >/dev/null
)
[ "$(cat "$SUP_OUT.rc")" = "1 0" ] || fail "supersede: exit codes (A B): $(cat "$SUP_OUT.rc")"
[ ! -s "$SUP_OUT.a.out" ] || fail "supersede: the stale listener printed: $(cat "$SUP_OUT.a.out")"
grep -q 'superseded' "$SUP_OUT.a.err" || fail "supersede: stale listener message: $(cat "$SUP_OUT.a.err")"
grep -q 'supersede-check' "$SUP_OUT.b.out" || fail "supersede: newest listener got nothing: $(cat "$SUP_OUT.b.out")"
ok "supersede: a second leased listen ends the first with a conflict; only the newest gets the result"

echo "all $CHECKS checks passed"
