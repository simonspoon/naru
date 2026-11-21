#!/usr/bin/env bash
# Todo-watcher gate: exercises `mesa serve --watch-queue`'s periodic dispatch
# loop against a stub `claude` binary (MESA_CLAUDE_BIN), so no real Claude
# Code is involved. Uses MESA_WATCH_TODO_TICK_MS (a test-only seam, mirrors
# MESA_CLAUDE_BIN) to shrink the tick from 60s down to test speed.
set -euo pipefail
# Drop inherited NARU_* vars: Naru reads them before MESA_*, so one would escape this script's isolation.
unset $(env | sed -n 's/^\(NARU_[A-Za-z0-9_]*\)=.*/\1/p')
unset CLAUDE_CODE_SESSION_ID

cd "$(dirname "$0")/.."
command -v jq >/dev/null || { echo "jq is required" >&2; exit 1; }

cargo build --quiet
MESA=target/debug/mesa

TMP=$(mktemp -d)
# A dispatch marks its project folder trusted in Claude Code's .claude.json
# (naru task 2570); keep that edit out of the real one.
export CLAUDE_CONFIG_DIR="$TMP/claude-config"
trap '[ -f "$TMP/rpRepo/pid" ] && kill "$(cat "$TMP/rpRepo/pid")" 2>/dev/null || true; rm -rf "$TMP"; for p in "${SERVER_PID:-}" "${HOLDER_CHILD:-}" "${HOLDER:-}"; do [ -n "$p" ] && kill "$p" 2>/dev/null; done; true' EXIT
export MESA_DB="$TMP/mesa.db"
# Pin the user config away from the real ~/.mesa/config.json: this gate
# asserts the BUILT-IN spawn command, so a configured one must not leak in.
export MESA_CONFIG_FILE="$TMP/no-config.json"
# Pin the naru home too: the queue pause marker (`naru queue pause`), logs and
# runs live there, and a real paused queue would stall every dispatch below.
export NARU_HOME="$TMP/naru-home"
# A free port per server, so a concurrent check's server never answers ours.
free_port() { python3 -c 'import socket;s=socket.socket();s.bind(("127.0.0.1",0));print(s.getsockname()[1])'; }

CHECKS=0
fail() { echo "FAIL: $*" >&2; exit 1; }
ok() { CHECKS=$((CHECKS + 1)); echo "ok: $*"; }

run() {
  local expected=$1; shift
  set +e
  STDOUT=$("$@" 2>"$TMP/stderr")
  CODE=$?
  set -e
  STDERR=$(cat "$TMP/stderr")
  [ "$CODE" -eq "$expected" ] ||
    fail "expected exit $expected, got $CODE: $* (stderr: $STDERR)"
}
jqs() { jq -r "$1" <<<"$STDOUT"; }

# ---- stub claude: logs every --bg invocation's (cwd, name, prompt) to BG_LOG ----

STUB_DIR="$TMP/stub"
mkdir -p "$STUB_DIR"
BG_LOG="$TMP/bg.log"
touch "$BG_LOG"
# Failed --bg invocations (those made while $STUB_DIR/fail exists) are logged
# separately, so a check can wait for proof that the watcher actually *tried*
# to spawn. Without that, "the task is todo" is satisfied by a watcher that
# never claimed it at all.
FAIL_LOG="$TMP/bg-fail.log"
touch "$FAIL_LOG"
cat > "$STUB_DIR/claude" <<EOF
#!/usr/bin/env bash
if [ "\$1" = "--bg" ]; then
  shift
  [ -e "$STUB_DIR/fail" ] && {
    echo "\$(pwd)" >> "$FAIL_LOG"
    echo "stub claude is down" >&2
    exit 1
  }
  MODEL=""
  if [ "\$1" = "--model" ]; then shift; MODEL="\$1"; shift; fi
  echo "\$MODEL" > "$STUB_DIR/last-model"
  NAME=""
  if [ "\$1" = "--name" ]; then shift; NAME="\$1"; shift; fi
  PROMPT=""
  if [ "\$1" = "--" ]; then shift; PROMPT="\$1"; fi
  echo "\$(pwd)|\$NAME|\$PROMPT" >> "$BG_LOG"
  echo "backgrounded · deadbeef (idle — send a prompt to start)"
  exit 0
fi
if [ "\$1" = "agents" ]; then echo '[]'; exit 0; fi
exit 2
EOF
chmod +x "$STUB_DIR/claude"

# ---- fixtures: two real dirs (projects A, C) + one --no-git project (B) ----

# Resolved to the physical path (macOS's /tmp -> /private/tmp symlink): a
# child process's cwd (as set via current_dir/chdir) reports the physical
# path, so the stub's logged pwd would otherwise never match a $TMP-relative
# expectation.
mkdir -p "$TMP/projA" "$TMP/projC"
DIR_A=$(cd "$TMP/projA" && pwd -P)
DIR_C=$(cd "$TMP/projC" && pwd -P)

run 0 "$MESA" project create "A" --no-git
A=$(jqs .id)
run 0 "$MESA" project update "$A" --path "$DIR_A"

run 0 "$MESA" project create "B" --no-git
B=$(jqs .id)
run 0 "$MESA" project create "C" --no-git
C=$(jqs .id)
run 0 "$MESA" project update "$C" --path "$DIR_C"

run 0 "$MESA" task create "$A" "task a"
TASK_A=$(jqs .id)
[ "$(jqs .status)" = "todo" ] || fail "new task must start todo"
ok "fixtures: project A (real path), B (no path), C (real path), task A todo"

PORT=$(free_port)
wait_for_server() {
  local port=$1
  for _ in $(seq 1 50); do
    curl -sf "http://127.0.0.1:$port/api/projects" >/dev/null 2>&1 && return 0
    sleep 0.1
  done
  fail "server did not start on $port"
}
task_status() { # task_status <id>
  curl -sf "http://127.0.0.1:$PORT/api/tasks/$1" | jq -r .status
}
wait_bg_lines() { # wait_bg_lines <n> -> blocks until BG_LOG has >= n lines, or fails
  local n=$1
  for _ in $(seq 1 50); do
    [ "$(wc -l < "$BG_LOG")" -ge "$n" ] && return 0
    sleep 0.1
  done
  fail "timed out waiting for $n bg dispatch(es); log:\n$(cat "$BG_LOG")"
}
wait_fail_lines() { # wait_fail_lines <n> -> blocks until FAIL_LOG has >= n lines
  local n=$1
  for _ in $(seq 1 50); do
    [ "$(wc -l < "$FAIL_LOG")" -ge "$n" ] && return 0
    sleep 0.1
  done
  fail "timed out waiting for $n failed spawn attempt(s)"
}
wait_status() { # wait_status <id> <expected> -> blocks until the task reads <expected>
  local id=$1 want=$2 got=""
  for _ in $(seq 1 20); do
    got=$(task_status "$id")
    [ "$got" = "$want" ] && return 0
    sleep 0.1
  done
  fail "timed out waiting for task $id to read '$want' (last saw '$got')"
}

# ---- flag OFF: no dispatch, ever, even with an actionable todo task ----

MESA_CLAUDE_BIN="$STUB_DIR/claude" MESA_WATCH_TODO_TICK_MS=150 \
  "$MESA" serve --port "$PORT" >/dev/null 2>&1 &
SERVER_PID=$!
wait_for_server "$PORT"
sleep 1
[ "$(wc -l < "$BG_LOG")" -eq 0 ] || fail "flag off: watcher must not dispatch"
[ "$(task_status "$TASK_A")" = "todo" ] || fail "flag off: task must stay todo"
kill "$SERVER_PID"; wait "$SERVER_PID" 2>/dev/null || true; SERVER_PID=""
ok "watch_queue off: no dispatch, no status change"

# ---- flag ON: dispatches the actionable task, claims it in_progress ----

MESA_CLAUDE_BIN="$STUB_DIR/claude" MESA_WATCH_TODO_TICK_MS=150 \
  "$MESA" serve --port "$PORT" --watch-queue >/dev/null 2>&1 &
SERVER_PID=$!
wait_for_server "$PORT"

wait_bg_lines 1
LINE=$(head -1 "$BG_LOG")
[ "$LINE" = "$DIR_A|A: task a|/execute-naru-task $TASK_A" ] ||
  fail "expected '$DIR_A|A: task a|/execute-naru-task $TASK_A', got '$LINE'"
[ "$(task_status "$TASK_A")" = "in_progress" ] || fail "dispatched task must be claimed in_progress"
ok "watch_queue on: dispatches next actionable task, prompt is '/execute-naru-task <id>', session named '<project>: <name>', claims in_progress"

# Auto-dispatched sessions run as plain Claude Code on Opus (naru task 2273)
# — the model named literally in the queue-watcher default, no agent
# definition. The stub records whatever `--model` value arrived ahead of
# --name/--.
[ "$(cat "$STUB_DIR/last-model")" = "opus" ] ||
  fail "dispatch must pass --model opus, got '$(cat "$STUB_DIR/last-model")'"
ok "dispatched session is spawned with --model opus"

# ---- project already busy (in_progress task present): a second todo task
# in the SAME project must NOT be dispatched while the first is in flight ----

run 0 "$MESA" task create "$A" "task a2"
TASK_A2=$(jqs .id)
sleep 1
[ "$(wc -l < "$BG_LOG")" -eq 1 ] || fail "busy project must not get a second dispatch"
[ "$(task_status "$TASK_A2")" = "todo" ] || fail "second task in a busy project must stay todo"
ok "project with an in_progress task is skipped even with another actionable todo task"

# ---- project B (no local_path) is skipped even with an actionable task ----

run 0 "$MESA" task create "$B" "task b"
TASK_B=$(jqs .id)
sleep 1
[ "$(wc -l < "$BG_LOG")" -eq 1 ] || fail "path-less project must not be dispatched"
[ "$(task_status "$TASK_B")" = "todo" ] || fail "path-less project's task must stay todo"
ok "project without local_path is skipped"

# ---- project C: stale local_path (folder no longer exists) is skipped ----

rmdir "$DIR_C"
run 0 "$MESA" task create "$C" "task c"
TASK_C=$(jqs .id)
sleep 1
[ "$(wc -l < "$BG_LOG")" -eq 1 ] || fail "stale local_path must not be dispatched"
[ "$(task_status "$TASK_C")" = "todo" ] || fail "stale-path project's task must stay todo"
ok "project with a stale (deleted) local_path is skipped"

# ---- spawn failure reverts the claimed task back to todo (no wedge) ----

# Two-step on purpose. The watcher claims -> spawns -> reverts on a 150ms
# tick, so the task oscillates between in_progress and todo for as long as the
# stub keeps failing: a single sample after a fixed sleep can land inside the
# claim-to-revert window and fail on a correct build (observed during mesa task
# 570), so poll for todo instead. But polling alone would be vacuous -- TASK_C
# is *already* todo on entry -- so first wait for the stub to record a failed
# attempt, which is what proves the claim-and-revert cycle actually ran.
touch "$STUB_DIR/fail"
mkdir -p "$DIR_C"
wait_fail_lines 1
wait_status "$TASK_C" todo
[ "$(wc -l < "$BG_LOG")" -eq 1 ] || fail "failed spawn must not log a successful bg line"
rm "$STUB_DIR/fail"
ok "a spawn_bg failure reverts the claimed task back to todo instead of wedging the project"

kill "$SERVER_PID" 2>/dev/null; wait "$SERVER_PID" 2>/dev/null || true; SERVER_PID=""

# ---- archived project is never auto-dispatched onto (mesa task 506 /
# main-loop ruling 1); unarchiving lets the next tick dispatch it. Runs
# against its own throwaway MESA_DB, stub log and server instance -- fully
# isolated from the A/B/C fixtures above, which otherwise have in-flight
# claim/revert cycles (spawn-failure retry) that would make shared-log
# assertions here racy against tick timing. ----

ARCH_DB="$TMP/archived.db"
ARCH_LOG="$TMP/archived-bg.log"
touch "$ARCH_LOG"
ARCH_STUB="$STUB_DIR/claude-archived"
cat > "$ARCH_STUB" <<EOF
#!/usr/bin/env bash
if [ "\$1" = "--bg" ]; then
  shift
  MODEL=""
  if [ "\$1" = "--model" ]; then shift; MODEL="\$1"; shift; fi
  echo "\$MODEL" > "$STUB_DIR/last-model"
  NAME=""
  if [ "\$1" = "--name" ]; then shift; NAME="\$1"; shift; fi
  PROMPT=""
  if [ "\$1" = "--" ]; then shift; PROMPT="\$1"; fi
  echo "\$(pwd)|\$NAME|\$PROMPT" >> "$ARCH_LOG"
  echo "backgrounded · deadbeef (idle — send a prompt to start)"
  exit 0
fi
if [ "\$1" = "agents" ]; then echo '[]'; exit 0; fi
exit 2
EOF
chmod +x "$ARCH_STUB"

mkdir -p "$TMP/normDir" "$TMP/archDir"
NORM_DIR=$(cd "$TMP/normDir" && pwd -P)
ARCH_DIR=$(cd "$TMP/archDir" && pwd -P)

export MESA_DB="$ARCH_DB"
run 0 "$MESA" project create "Norm" --no-git
NORM=$(jqs .id)
run 0 "$MESA" project update "$NORM" --path "$NORM_DIR"
run 0 "$MESA" task create "$NORM" "task norm"
TASK_NORM=$(jqs .id)

run 0 "$MESA" project create "Arch" --no-git
ARCH=$(jqs .id)
run 0 "$MESA" project update "$ARCH" --path "$ARCH_DIR"
# Archive BEFORE the task exists: a todo task must never be actionable for an
# already-archived project, not even for the one tick between its creation
# and a subsequent archive call.
run 0 "$MESA" project archive "$ARCH"
run 0 "$MESA" task create "$ARCH" "task arch"
TASK_ARCH=$(jqs .id)

ARCH_PORT=$(free_port)
MESA_CLAUDE_BIN="$ARCH_STUB" MESA_WATCH_TODO_TICK_MS=150 \
  "$MESA" serve --port "$ARCH_PORT" --watch-queue >/dev/null 2>&1 &
SERVER_PID=$!
wait_for_server "$ARCH_PORT"

arch_task_status() { curl -sf "http://127.0.0.1:$ARCH_PORT/api/tasks/$1" | jq -r .status; }
wait_arch_bg_lines() { # wait_arch_bg_lines <n> -> blocks until ARCH_LOG has >= n lines, or fails
  local n=$1
  for _ in $(seq 1 50); do
    [ "$(wc -l < "$ARCH_LOG")" -ge "$n" ] && return 0
    sleep 0.1
  done
  fail "timed out waiting for $n archived-check bg dispatch(es); log:\n$(cat "$ARCH_LOG")"
}

wait_arch_bg_lines 1
sleep 1
[ "$(wc -l < "$ARCH_LOG")" -eq 1 ] || fail "archived project must never be dispatched, even across several ticks"
LINE=$(head -1 "$ARCH_LOG")
[ "$LINE" = "$NORM_DIR|Norm: task norm|/execute-naru-task $TASK_NORM" ] ||
  fail "expected '$NORM_DIR|Norm: task norm|/execute-naru-task $TASK_NORM', got '$LINE'"
[ "$(arch_task_status "$TASK_NORM")" = "in_progress" ] || fail "unarchived project's task must be claimed in_progress"
[ "$(arch_task_status "$TASK_ARCH")" = "todo" ] || fail "archived project's task must stay todo, never claimed"
ok "archived project is never auto-dispatched onto while its unarchived sibling is, across several ticks"

run 0 "$MESA" project unarchive "$ARCH"
wait_arch_bg_lines 2
LINE=$(sed -n '2p' "$ARCH_LOG")
[ "$LINE" = "$ARCH_DIR|Arch: task arch|/execute-naru-task $TASK_ARCH" ] ||
  fail "expected '$ARCH_DIR|Arch: task arch|/execute-naru-task $TASK_ARCH', got '$LINE'"
[ "$(arch_task_status "$TASK_ARCH")" = "in_progress" ] || fail "unarchiving must let the next tick dispatch its actionable todo task"
ok "unarchiving a project lets the next tick dispatch its actionable todo task"

kill "$SERVER_PID" 2>/dev/null; wait "$SERVER_PID" 2>/dev/null || true; SERVER_PID=""

# ---- an in_progress task WITH subtasks is an umbrella, not a worker: it must
# not wedge its project, and dispatch narrows to its own descendants (mesa
# task 570). Isolated db/log/server, same reason as the archived block. ----

UMB_DB="$TMP/umbrella.db"
UMB_LOG="$TMP/umbrella-bg.log"
touch "$UMB_LOG"
UMB_STUB="$STUB_DIR/claude-umbrella"
sed "s#$ARCH_LOG#$UMB_LOG#" "$ARCH_STUB" > "$UMB_STUB"
chmod +x "$UMB_STUB"

mkdir -p "$TMP/umbDir"
UMB_DIR=$(cd "$TMP/umbDir" && pwd -P)

export MESA_DB="$UMB_DB"
run 0 "$MESA" project create "Umb" --no-git
UMB=$(jqs .id)
run 0 "$MESA" project update "$UMB" --path "$UMB_DIR"
# `outsider` is created first so it wins any project-wide pick on id order --
# if the umbrella's scoping ever regressed to a plain next_task, this is the
# task that would be dispatched instead of a child.
run 0 "$MESA" task create "$UMB" "outsider"
TASK_OUT=$(jqs .id)
run 0 "$MESA" task create "$UMB" "epic"
TASK_EPIC=$(jqs .id)
run 0 "$MESA" task create "$UMB" "child one" --parent "$TASK_EPIC"
TASK_C1=$(jqs .id)
run 0 "$MESA" task create "$UMB" "child two" --parent "$TASK_EPIC"
TASK_C2=$(jqs .id)
run 0 "$MESA" task update "$TASK_EPIC" --status in_progress

UMB_PORT=$(free_port)
MESA_CLAUDE_BIN="$UMB_STUB" MESA_WATCH_TODO_TICK_MS=150 \
  "$MESA" serve --port "$UMB_PORT" --watch-queue >/dev/null 2>&1 &
SERVER_PID=$!
wait_for_server "$UMB_PORT"

umb_task_status() { curl -sf "http://127.0.0.1:$UMB_PORT/api/tasks/$1" | jq -r .status; }
wait_umb_bg_lines() { # wait_umb_bg_lines <n>
  local n=$1
  for _ in $(seq 1 50); do
    [ "$(wc -l < "$UMB_LOG")" -ge "$n" ] && return 0
    sleep 0.1
  done
  fail "timed out waiting for $n umbrella-check bg dispatch(es); log:\n$(cat "$UMB_LOG")"
}

wait_umb_bg_lines 1
sleep 1
[ "$(wc -l < "$UMB_LOG")" -eq 1 ] || fail "the dispatched child is a leaf: it must wedge the project again"
LINE=$(head -1 "$UMB_LOG")
[ "$LINE" = "$UMB_DIR|Umb: child one|/execute-naru-task $TASK_C1" ] ||
  fail "expected '$UMB_DIR|Umb: child one|/execute-naru-task $TASK_C1', got '$LINE'"
[ "$(umb_task_status "$TASK_EPIC")" = "in_progress" ] || fail "the umbrella itself must be left alone"
[ "$(umb_task_status "$TASK_OUT")" = "todo" ] || fail "an open umbrella unblocks only its own children"
[ "$(umb_task_status "$TASK_C2")" = "todo" ] || fail "children must not fan out concurrently"
ok "an in_progress task with subtasks does not wedge its project: its first child is dispatched, siblings and unrelated tasks wait"

run 0 "$MESA" task update "$TASK_C1" --status done --no-artifact gate
wait_umb_bg_lines 2
LINE=$(sed -n '2p' "$UMB_LOG")
[ "$LINE" = "$UMB_DIR|Umb: child two|/execute-naru-task $TASK_C2" ] ||
  fail "expected '$UMB_DIR|Umb: child two|/execute-naru-task $TASK_C2', got '$LINE'"
ok "a finished child lets the next tick take the umbrella's next subtask"

run 0 "$MESA" task update "$TASK_C2" --status done --no-artifact gate
sleep 1
[ "$(wc -l < "$UMB_LOG")" -eq 2 ] || fail "an exhausted subtree must not fall back to the wider project"
[ "$(umb_task_status "$TASK_OUT")" = "todo" ] || fail "unrelated todo must stay untouched while the umbrella is open"
ok "an open umbrella with no actionable subtasks left keeps the rest of the project parked"

run 0 "$MESA" task update "$TASK_EPIC" --status done --no-artifact gate
wait_umb_bg_lines 3
LINE=$(sed -n '3p' "$UMB_LOG")
[ "$LINE" = "$UMB_DIR|Umb: outsider|/execute-naru-task $TASK_OUT" ] ||
  fail "expected '$UMB_DIR|Umb: outsider|/execute-naru-task $TASK_OUT', got '$LINE'"
ok "closing the umbrella returns the project to plain whole-backlog dispatch"

kill "$SERVER_PID" 2>/dev/null; wait "$SERVER_PID" 2>/dev/null || true; SERVER_PID=""

# ---- the umbrella rule's other half: the watcher must never CLAIM a task
# that still has actionable subtasks. If it did, that task would read as an
# umbrella one tick later and a second agent would be spawned onto its own
# child in the same repo (mesa task 570). ----

EPIC_DB="$TMP/epic.db"
EPIC_LOG="$TMP/epic-bg.log"
touch "$EPIC_LOG"
EPIC_STUB="$STUB_DIR/claude-epic"
sed "s#$ARCH_LOG#$EPIC_LOG#" "$ARCH_STUB" > "$EPIC_STUB"
chmod +x "$EPIC_STUB"

mkdir -p "$TMP/epicDir"
EPIC_DIR=$(cd "$TMP/epicDir" && pwd -P)

export MESA_DB="$EPIC_DB"
run 0 "$MESA" project create "Epic" --no-git
EPIC_P=$(jqs .id)
run 0 "$MESA" project update "$EPIC_P" --path "$EPIC_DIR"
# All todo, epic created first so a plain `next_task` would pick it.
run 0 "$MESA" task create "$EPIC_P" "epic"
T_EPIC=$(jqs .id)
run 0 "$MESA" task create "$EPIC_P" "story" --parent "$T_EPIC"
T_STORY=$(jqs .id)

EPIC_PORT=$(free_port)
MESA_CLAUDE_BIN="$EPIC_STUB" MESA_WATCH_TODO_TICK_MS=150 \
  "$MESA" serve --port "$EPIC_PORT" --watch-queue >/dev/null 2>&1 &
SERVER_PID=$!
wait_for_server "$EPIC_PORT"

epic_task_status() { curl -sf "http://127.0.0.1:$EPIC_PORT/api/tasks/$1" | jq -r .status; }
wait_epic_bg_lines() { # wait_epic_bg_lines <n>
  local n=$1
  for _ in $(seq 1 50); do
    [ "$(wc -l < "$EPIC_LOG")" -ge "$n" ] && return 0
    sleep 0.1
  done
  fail "timed out waiting for $n epic-check bg dispatch(es); log:\n$(cat "$EPIC_LOG")"
}

wait_epic_bg_lines 1
sleep 1
[ "$(wc -l < "$EPIC_LOG")" -eq 1 ] || fail "claiming an epic would let the next tick spawn a second agent on its own child"
LINE=$(head -1 "$EPIC_LOG")
[ "$LINE" = "$EPIC_DIR|Epic: story|/execute-naru-task $T_STORY" ] ||
  fail "expected '$EPIC_DIR|Epic: story|/execute-naru-task $T_STORY', got '$LINE'"
[ "$(epic_task_status "$T_EPIC")" = "todo" ] || fail "a task with actionable subtasks must never be claimed by the watcher"
ok "the watcher claims an actionable leaf, never a task that still has actionable subtasks"

run 0 "$MESA" task update "$T_STORY" --status done --no-artifact gate
wait_epic_bg_lines 2
LINE=$(sed -n '2p' "$EPIC_LOG")
[ "$LINE" = "$EPIC_DIR|Epic: epic|/execute-naru-task $T_EPIC" ] ||
  fail "expected '$EPIC_DIR|Epic: epic|/execute-naru-task $T_EPIC', got '$LINE'"
sleep 1
[ "$(wc -l < "$EPIC_LOG")" -eq 2 ] || fail "an epic holding its own claim must park the project"
ok "an exhausted epic is dispatched last (its roll-up) and parks the project while it holds the claim"

kill "$SERVER_PID" 2>/dev/null; wait "$SERVER_PID" 2>/dev/null || true; SERVER_PID=""

# ---- configured `watchers.queue-concurrency` (mesa task 777): a limit above 1
# fills to the limit in ONE tick, a task beyond it waits, and finishing one
# lets the next tick pick up the one that waited. Fully isolated -- own db,
# port, stub log and its own MESA_CONFIG_FILE (the top-of-file export pins it
# to a nonexistent path for every block above; this one points it at a real
# file so the concurrency section actually loads). ----

CONC_DB="$TMP/concurrency.db"
CONC_LOG="$TMP/concurrency-bg.log"
touch "$CONC_LOG"
CONC_STUB="$STUB_DIR/claude-concurrency"
sed "s#$ARCH_LOG#$CONC_LOG#" "$ARCH_STUB" > "$CONC_STUB"
chmod +x "$CONC_STUB"

CONC_CONFIG="$TMP/concurrency-config.json"
cat > "$CONC_CONFIG" <<'EOF'
{"watchers": {"queue-concurrency": 2}}
EOF

mkdir -p "$TMP/concDir"
CONC_DIR=$(cd "$TMP/concDir" && pwd -P)

export MESA_DB="$CONC_DB"
run 0 "$MESA" project create "Conc" --no-git
CONC=$(jqs .id)
run 0 "$MESA" project update "$CONC" --path "$CONC_DIR"
run 0 "$MESA" task create "$CONC" "task one"
CONC_T1=$(jqs .id)
run 0 "$MESA" task create "$CONC" "task two"
CONC_T2=$(jqs .id)
run 0 "$MESA" task create "$CONC" "task three"
CONC_T3=$(jqs .id)

CONC_PORT=$(free_port)
MESA_CLAUDE_BIN="$CONC_STUB" MESA_WATCH_TODO_TICK_MS=150 MESA_CONFIG_FILE="$CONC_CONFIG" \
  "$MESA" serve --port "$CONC_PORT" --watch-queue >/dev/null 2>&1 &
SERVER_PID=$!
wait_for_server "$CONC_PORT"

conc_task_status() { curl -sf "http://127.0.0.1:$CONC_PORT/api/tasks/$1" | jq -r .status; }
wait_conc_bg_lines() { # wait_conc_bg_lines <n>
  local n=$1
  for _ in $(seq 1 50); do
    [ "$(wc -l < "$CONC_LOG")" -ge "$n" ] && return 0
    sleep 0.1
  done
  fail "timed out waiting for $n concurrency-check bg dispatch(es); log:\n$(cat "$CONC_LOG")"
}

wait_conc_bg_lines 2
sleep 1
[ "$(wc -l < "$CONC_LOG")" -eq 2 ] ||
  fail "a limit of 2 must dispatch exactly two tasks in one tick, got $(wc -l < "$CONC_LOG")"
[ "$(conc_task_status "$CONC_T1")" = "in_progress" ] || fail "task one must be dispatched under a limit of 2"
[ "$(conc_task_status "$CONC_T2")" = "in_progress" ] || fail "task two must be dispatched under a limit of 2"
[ "$(conc_task_status "$CONC_T3")" = "todo" ] || fail "task three must stay todo once the limit of 2 is filled"
ok "a configured queue-concurrency of 2 fills the project to the limit in one tick, leaving the excess task todo"

run 0 "$MESA" task update "$CONC_T1" --status done --no-artifact gate
wait_conc_bg_lines 3
LINE=$(sed -n '3p' "$CONC_LOG")
[ "$LINE" = "$CONC_DIR|Conc: task three|/execute-naru-task $CONC_T3" ] ||
  fail "expected '$CONC_DIR|Conc: task three|/execute-naru-task $CONC_T3', got '$LINE'"
[ "$(conc_task_status "$CONC_T3")" = "in_progress" ] ||
  fail "finishing task one must free a slot under the limit for task three"
ok "finishing one in-progress leaf frees a slot and the next tick dispatches the task that was waiting"

kill "$SERVER_PID" 2>/dev/null; wait "$SERVER_PID" 2>/dev/null || true; SERVER_PID=""

# ---- live shell children park the project's slot (mesa task 802). A session
# `claude agents` reports as `done` while it still holds a running Bash call is
# not done: busy is max(in_progress leaves, live-work sessions), so that
# session occupies the slot until its shell child exits. Isolated db/port/log/
# stub, same reason as the blocks above. MESA_CONFIG_FILE stays pinned at the
# top-of-file nonexistent path, so the limit is the built-in 1; MESA_CC_
# PROJECTS_DIR is pinned at an empty dir so the *subagent* half of the signal
# is deterministically 0 here and the shell half is what's under test. ----

command -v zsh >/dev/null || { echo "zsh is required" >&2; exit 1; }

LIVE_DB="$TMP/live.db"
LIVE_LOG="$TMP/live-bg.log"
touch "$LIVE_LOG"
LIVE_PID_FILE="$TMP/live-session.pid"
LIVE_CHILD_FILE="$TMP/live-holder-child.pid"
LIVE_CC_DIR="$TMP/live-cc-projects"
mkdir -p "$LIVE_CC_DIR"

# A real parent process with a real shell child — the exact shape Claude Code
# has while a Bash tool call is in flight. `; true` stops zsh from exec'ing
# `sleep` in its own place (zsh replaces itself with the last command of a -c
# script), which would leave the parent with a `sleep` child the shell
# allowlist correctly ignores.
cat > "$TMP/holder.sh" <<'EOF'
#!/usr/bin/env bash
zsh -c 'sleep 300; true' &
echo $! > "$1"
wait
EOF

start_holder() { # start_holder -> a live (parent, zsh child) pair; parent pid -> LIVE_PID_FILE
  : > "$LIVE_CHILD_FILE"
  bash "$TMP/holder.sh" "$LIVE_CHILD_FILE" &
  HOLDER=$!
  for _ in $(seq 1 50); do [ -s "$LIVE_CHILD_FILE" ] && break; sleep 0.1; done
  HOLDER_CHILD=$(cat "$LIVE_CHILD_FILE")
  [ -n "$HOLDER_CHILD" ] || fail "holder did not report its shell child"
  # The pid handed to the stub must be the one that actually parents the
  # shell: $! is the bash wrapper, and only its child may be a zsh.
  [ "$(ps -o ppid= -p "$HOLDER_CHILD" | tr -d ' ')" = "$HOLDER" ] ||
    fail "holder pid $HOLDER does not parent the shell child $HOLDER_CHILD"
  case "$(ps -o comm= -p "$HOLDER_CHILD")" in
    *zsh) ;;
    *) fail "holder child must still be a zsh, got '$(ps -o comm= -p "$HOLDER_CHILD")'" ;;
  esac
  echo "$HOLDER" > "$LIVE_PID_FILE"
}
stop_holder() { # kills the whole pair, so the reported pid has no shell child left
  kill "$HOLDER_CHILD" 2>/dev/null || true
  kill "$HOLDER" 2>/dev/null || true
  wait "$HOLDER" 2>/dev/null || true
  HOLDER=""; HOLDER_CHILD=""
}

mkdir -p "$TMP/liveDir"
LIVE_DIR=$(cd "$TMP/liveDir" && pwd -P)

# Unlike every stub above, this one answers `agents --json`: one background
# session whose pid is the live holder and whose cwd is the project folder.
# `state: done` / `status: idle` is the whole point — mesa must disbelieve it
# while the process still holds a shell child. `--bg` logs like the others.
write_live_stub() { # write_live_stub <path> <agents-exit-code>
  cat > "$1" <<EOF
#!/usr/bin/env bash
if [ "\$1" = "--bg" ]; then
  shift
  if [ "\$1" = "--model" ]; then shift; shift; fi
  NAME=""
  if [ "\$1" = "--name" ]; then shift; NAME="\$1"; shift; fi
  PROMPT=""
  if [ "\$1" = "--" ]; then shift; PROMPT="\$1"; fi
  echo "\$(pwd)|\$NAME|\$PROMPT" >> "$LIVE_LOG"
  echo "backgrounded · deadbeef (idle — send a prompt to start)"
  exit 0
fi
if [ "\$1" = "agents" ]; then
  [ "$2" -ne 0 ] && { echo "stub claude agents is down" >&2; exit $2; }
  printf '[{"pid":%s,"id":"live0001","cwd":"$LIVE_DIR","kind":"background","startedAt":1783000000000,"sessionId":"live0001-0000-0000-0000-000000000000","name":"holder","status":"idle","state":"done"}]\n' "\$(cat "$LIVE_PID_FILE")"
  exit 0
fi
exit 2
EOF
  chmod +x "$1"
}
LIVE_STUB="$STUB_DIR/claude-live"
LIVE_FAIL_STUB="$STUB_DIR/claude-live-agentsfail"
write_live_stub "$LIVE_STUB" 0
write_live_stub "$LIVE_FAIL_STUB" 1

export MESA_DB="$LIVE_DB"
run 0 "$MESA" project create "Live" --no-git
LIVE_P=$(jqs .id)
run 0 "$MESA" project update "$LIVE_P" --path "$LIVE_DIR"
run 0 "$MESA" task create "$LIVE_P" "task live"
LIVE_T1=$(jqs .id)

start_holder

LIVE_PORT=$(free_port)
MESA_CLAUDE_BIN="$LIVE_STUB" MESA_WATCH_TODO_TICK_MS=150 MESA_CC_PROJECTS_DIR="$LIVE_CC_DIR" \
  "$MESA" serve --port "$LIVE_PORT" --watch-queue >/dev/null 2>&1 &
SERVER_PID=$!
wait_for_server "$LIVE_PORT"

live_task_status() { curl -sf "http://127.0.0.1:$LIVE_PORT/api/tasks/$1" | jq -r .status; }
wait_live_bg_lines() { # wait_live_bg_lines <n>
  local n=$1
  for _ in $(seq 1 50); do
    [ "$(wc -l < "$LIVE_LOG")" -ge "$n" ] && return 0
    sleep 0.1
  done
  fail "timed out waiting for $n live-check bg dispatch(es); log:\n$(cat "$LIVE_LOG")"
}

sleep 1.5
[ "$(wc -l < "$LIVE_LOG")" -eq 0 ] ||
  fail "a session holding a live shell child must park the slot, got $(wc -l < "$LIVE_LOG") dispatch(es)"
[ "$(live_task_status "$LIVE_T1")" = "todo" ] || fail "parked project's task must stay todo"
ok "a 'done' session that still holds a live shell child occupies its project's slot: no dispatch, task stays todo"

stop_holder
wait_live_bg_lines 1
LINE=$(head -1 "$LIVE_LOG")
[ "$LINE" = "$LIVE_DIR|Live: task live|/execute-naru-task $LIVE_T1" ] ||
  fail "expected '$LIVE_DIR|Live: task live|/execute-naru-task $LIVE_T1', got '$LINE'"
[ "$(live_task_status "$LIVE_T1")" = "in_progress" ] ||
  fail "the freed slot must be dispatched into and the task claimed"
ok "the shell child exiting frees the slot and the next tick dispatches normally"

kill "$SERVER_PID" 2>/dev/null; wait "$SERVER_PID" 2>/dev/null || true; SERVER_PID=""

# The probe FAILS OPEN: a `claude agents` that errors counts as zero live
# sessions, never a skipped tick. Same live holder as above -- the only
# difference is the stub's `agents` branch exiting nonzero -- so a watcher that
# treated the failure as "unknown, hold off" would dispatch nothing here.
run 0 "$MESA" task update "$LIVE_T1" --status done --no-artifact gate
run 0 "$MESA" task create "$LIVE_P" "task live two"
LIVE_T2=$(jqs .id)
start_holder

MESA_CLAUDE_BIN="$LIVE_FAIL_STUB" MESA_WATCH_TODO_TICK_MS=150 MESA_CC_PROJECTS_DIR="$LIVE_CC_DIR" \
  "$MESA" serve --port "$LIVE_PORT" --watch-queue >/dev/null 2>&1 &
SERVER_PID=$!
wait_for_server "$LIVE_PORT"

wait_live_bg_lines 2
LINE=$(sed -n '2p' "$LIVE_LOG")
[ "$LINE" = "$LIVE_DIR|Live: task live two|/execute-naru-task $LIVE_T2" ] ||
  fail "expected '$LIVE_DIR|Live: task live two|/execute-naru-task $LIVE_T2', got '$LINE'"
[ "$(live_task_status "$LIVE_T2")" = "in_progress" ] ||
  fail "a failing agents probe must not stop the claim"
ok "a failing 'claude agents' counts as zero live sessions and dispatch still happens (fails open)"

stop_holder
kill "$SERVER_PID" 2>/dev/null; wait "$SERVER_PID" 2>/dev/null || true; SERVER_PID=""

# ---- the reaper (mesa task 1057): a session the watcher dispatched is
# stopped once its task stops being in_progress. Own db/port/log/stub, same
# isolation reason as the blocks above. This stub is the first one whose
# `agents` branch names the jobs it handed out (from $REAP_IDS) and whose
# `stop` branch records its argument, which is the whole of what the reaper
# touches. The reported pid is a number no process has, so the live-work probe
# finds no shell children and the dispatch rules above are unaffected. ----

REAP_DB="$TMP/reap.db"
REAP_LOG="$TMP/reap-bg.log"
REAP_IDS="$TMP/reap-ids"
REAP_STOPS="$TMP/reap-stops.log"
REAP_STATUS="$TMP/reap-status"
# The pid every listed job reports: a number no process has, or `null` once
# the "process" has exited (mesa task 1191's abandoned-task case below).
REAP_PID="$TMP/reap-pid"
touch "$REAP_LOG" "$REAP_IDS" "$REAP_STOPS"
echo idle > "$REAP_STATUS"
echo 424242 > "$REAP_PID"
# Each dispatch gets its own receipt id, so a stop can be attributed to the
# session it belongs to rather than to "the" job.
REAP_COUNTER="$TMP/reap-counter"
echo 0 > "$REAP_COUNTER"

mkdir -p "$TMP/reapDir"
REAP_DIR=$(cd "$TMP/reapDir" && pwd -P)

REAP_STUB="$STUB_DIR/claude-reap"
cat > "$REAP_STUB" <<EOF
#!/usr/bin/env bash
if [ "\$1" = "--bg" ]; then
  shift
  if [ "\$1" = "--model" ]; then shift; shift; fi
  NAME=""
  if [ "\$1" = "--name" ]; then shift; NAME="\$1"; shift; fi
  PROMPT=""
  if [ "\$1" = "--" ]; then shift; PROMPT="\$1"; fi
  N=\$(( \$(cat "$REAP_COUNTER") + 1 ))
  echo "\$N" > "$REAP_COUNTER"
  ID=\$(printf 'job%04d' "\$N")
  echo "\$ID" >> "$REAP_IDS"
  echo "\$(pwd)|\$NAME|\$PROMPT|\$ID" >> "$REAP_LOG"
  echo "backgrounded · \$ID (idle — send a prompt to start)"
  exit 0
fi
if [ "\$1" = "agents" ]; then
  STATUS=\$(cat "$REAP_STATUS")
  PID=\$(cat "$REAP_PID")
  FIRST=1
  printf '['
  while read -r id; do
    [ -z "\$id" ] && continue
    [ "\$FIRST" = 1 ] || printf ','
    FIRST=0
    printf '{"pid":%s,"id":"%s","cwd":"$REAP_DIR","kind":"background","startedAt":1783000000000,"sessionId":"%s-0000-0000-0000-000000000000","name":"reap","status":"%s","state":"done"}' "\$PID" "\$id" "\$id" "\$STATUS"
  done < "$REAP_IDS"
  printf ']\n'
  exit 0
fi
if [ "\$1" = "stop" ]; then echo "\$2" >> "$REAP_STOPS"; exit 0; fi
exit 2
EOF
chmod +x "$REAP_STUB"

export MESA_DB="$REAP_DB"
run 0 "$MESA" project create "Reap" --no-git
REAP_P=$(jqs .id)
run 0 "$MESA" project update "$REAP_P" --path "$REAP_DIR"
run 0 "$MESA" task create "$REAP_P" "task reap"
REAP_T1=$(jqs .id)

REAP_PORT=$(free_port)
MESA_CLAUDE_BIN="$REAP_STUB" MESA_WATCH_TODO_TICK_MS=150 \
  "$MESA" serve --port "$REAP_PORT" --watch-queue >/dev/null 2>&1 &
SERVER_PID=$!
wait_for_server "$REAP_PORT"

wait_reap_bg_lines() { # wait_reap_bg_lines <n>
  local n=$1
  for _ in $(seq 1 50); do
    [ "$(wc -l < "$REAP_LOG")" -ge "$n" ] && return 0
    sleep 0.1
  done
  fail "timed out waiting for $n reap-check bg dispatch(es); log:\n$(cat "$REAP_LOG")"
}
wait_stop_lines() { # wait_stop_lines <n>
  local n=$1
  for _ in $(seq 1 60); do
    [ "$(wc -l < "$REAP_STOPS")" -ge "$n" ] && return 0
    sleep 0.1
  done
  fail "timed out waiting for $n stop(s); log:\n$(cat "$REAP_STOPS")"
}

wait_reap_bg_lines 1
REAP_J1=$(cut -d'|' -f4 < "$REAP_LOG" | sed -n '1p')
sleep 1
[ "$(wc -l < "$REAP_STOPS")" -eq 0 ] ||
  fail "an in_progress task's session must never be stopped: $(cat "$REAP_STOPS")"
ok "the reaper leaves a dispatched session alone while its task is in_progress"

# A session still `busy` has just closed its task and is writing its report:
# it must survive several passes untouched.
# The status file is flipped a few ticks BEFORE the task closes: a pass that
# fetched the listing while it still said `idle` and then read the store after
# the close would legitimately stop the session, and that interleaving is the
# test's own doing, not the reaper's.
echo busy > "$REAP_STATUS"
sleep 0.8
run 0 "$MESA" task update "$REAP_T1" --status done --no-artifact gate
sleep 1
[ "$(wc -l < "$REAP_STOPS")" -eq 0 ] ||
  fail "a busy session must not be stopped: $(cat "$REAP_STOPS")"
ok "a session still busy after its task closed is left for a later pass"

echo idle > "$REAP_STATUS"
wait_stop_lines 1
sleep 1
[ "$(wc -l < "$REAP_STOPS")" -eq 1 ] ||
  fail "a stopped session must be stopped exactly once: $(cat "$REAP_STOPS")"
[ "$(head -1 "$REAP_STOPS")" = "$REAP_J1" ] ||
  fail "expected 'claude stop $REAP_J1', got '$(head -1 "$REAP_STOPS")'"
ok "closing a dispatched task stops exactly its own session, exactly once"

# A task pushed back to `todo` is one the agent is equally finished with: its
# old session is stopped whether or not the task is re-dispatched after.
run 0 "$MESA" task create "$REAP_P" "task reap two"
REAP_T2=$(jqs .id)
wait_reap_bg_lines 2
REAP_J2=$(cut -d'|' -f4 < "$REAP_LOG" | sed -n '2p')
run 0 "$MESA" task update "$REAP_T2" --status todo
wait_stop_lines 2
grep -qx "$REAP_J2" "$REAP_STOPS" ||
  fail "a task set back to todo must stop its old session ($REAP_J2); got: $(cat "$REAP_STOPS")"
ok "a dispatched task set back to todo has its old session stopped too"

# A session that exits without closing its unclaimed in_progress task (mesa
# task 1191, naru task 1697): the reaper puts the task back to todo (no alert,
# no stop — there is no process to stop), and the watcher dispatches it again.
# The task set back to todo above is re-dispatched as the third job; the stub's
# pid then goes `null` for every listed job, so jobs 3 and 4 die and are
# re-queued (the cap is 2) and task two's third death (the fifth dispatch) parks the task in backlog with
# exactly one queue-reaper alert. The stop count is captured once the earlier
# stops have settled rather than pinned at 2: the re-dispatch and a reaper
# pass whose snapshot predates it may both stop $REAP_J2 (harmless — the
# stop is idempotent), so the assertion is that the dead sessions add no stop.
wait_reap_bg_lines 3
REAP_J3=$(cut -d'|' -f4 < "$REAP_LOG" | sed -n '3p')
[ "$(cut -d'|' -f3 < "$REAP_LOG" | sed -n '3p')" = "/execute-naru-task $REAP_T2" ] ||
  fail "expected the third dispatch to be task $REAP_T2 picked up again; log:\n$(cat "$REAP_LOG")"
sleep 1
REAP_STOPS_BEFORE=$(wc -l < "$REAP_STOPS")
echo null > "$REAP_PID"
for _ in $(seq 1 300); do
  [ "$("$MESA" task show "$REAP_T2" | jq -r .status)" = "backlog" ] && break
  sleep 0.1
done
sleep 1
[ "$("$MESA" task show "$REAP_T2" | jq -r .status)" = "backlog" ] ||
  fail "after two re-queues the next death must park the task in backlog; got $("$MESA" task show "$REAP_T2" | jq -r .status)"
[ "$(wc -l < "$REAP_LOG")" -eq 5 ] ||
  fail "expected 5 dispatches in all (two tasks, then two re-queues and the parked attempt); log:\n$(cat "$REAP_LOG")"
run 0 "$MESA" inbox list
[ "$(jqs 'length')" -eq 1 ] ||
  fail "expected exactly one reaper alert (the park), got $(jqs 'length'): $STDOUT"
[ "$(jqs '.[0].author')" = "queue-reaper" ] || fail "the alert must be authored queue-reaper: $STDOUT"
[ "$(jqs '.[0].kind')" = "task-summary" ] || fail "the alert is a task summary: $STDOUT"
[ "$(jqs '.[0].task_id')" = "$REAP_T2" ] || fail "the alert must name task $REAP_T2: $STDOUT"
[ "$(wc -l < "$REAP_STOPS")" -eq "$REAP_STOPS_BEFORE" ] ||
  fail "a dead session has nothing to stop: $(cat "$REAP_STOPS")"
grep -qx "$REAP_J3" "$REAP_STOPS" &&
  fail "a dead session must never be stopped ($REAP_J3); got: $(cat "$REAP_STOPS")"
ok "a session that exits with its task in_progress is re-queued twice, then the task is parked in backlog with one alert"

kill "$SERVER_PID" 2>/dev/null; wait "$SERVER_PID" 2>/dev/null || true; SERVER_PID=""

# ---- a failed spawn is reported once and backed off (mesa task 1338) ----
# A spawn that fails every time (seen live: "Workspace not trusted") used to be
# claimed and reverted on every tick, forever, with the error only on stderr.
# Now: one queue-watcher inbox alert per (task, error text), the task skipped
# while its updated_at is what the watcher's own revert left, the pick moving
# on to the next task, and a touch after the fix dispatching it. Own db, stub
# and server, like the sections above.

export MESA_DB="$TMP/spawnfail.db"
SF_LOG="$TMP/spawnfail-bg.log"
SF_FAIL_LOG="$TMP/spawnfail-fail.log"
touch "$SF_LOG" "$SF_FAIL_LOG"
SF_STUB="$STUB_DIR/claude-spawnfail"
cat > "$SF_STUB" <<EOF
#!/usr/bin/env bash
if [ "\$1" = "--bg" ]; then
  shift
  MODEL=""
  if [ "\$1" = "--model" ]; then shift; MODEL="\$1"; shift; fi
  NAME=""
  if [ "\$1" = "--name" ]; then shift; NAME="\$1"; shift; fi
  PROMPT=""
  if [ "\$1" = "--" ]; then shift; PROMPT="\$1"; fi
  [ -e "$STUB_DIR/spawnfail" ] && {
    echo "\$PROMPT" >> "$SF_FAIL_LOG"
    MSG=\$(cat "$STUB_DIR/spawnfail")
    [ -n "\$MSG" ] || MSG="Workspace not trusted. Run claude in \$(pwd) once and accept the trust prompt"
    echo "\$MSG" >&2
    exit 1
  }
  echo "\$(pwd)|\$NAME|\$PROMPT" >> "$SF_LOG"
  echo "backgrounded · deadbeef (idle — send a prompt to start)"
  exit 0
fi
if [ "\$1" = "agents" ]; then echo '[]'; exit 0; fi
exit 2
EOF
chmod +x "$SF_STUB"

mkdir -p "$TMP/sfDir"
SF_DIR=$(cd "$TMP/sfDir" && pwd -P)
run 0 "$MESA" project create "SF" --no-git
SF_P=$(jqs .id)
run 0 "$MESA" project update "$SF_P" --path "$SF_DIR"
run 0 "$MESA" task create "$SF_P" "task sf one"
SF_T1=$(jqs .id)
run 0 "$MESA" task create "$SF_P" "task sf two"
SF_T2=$(jqs .id)

touch "$STUB_DIR/spawnfail"
SF_PORT=$(free_port)
MESA_CLAUDE_BIN="$SF_STUB" MESA_WATCH_TODO_TICK_MS=150 \
  "$MESA" serve --port "$SF_PORT" --watch-queue >/dev/null 2>&1 &
SERVER_PID=$!
wait_for_server "$SF_PORT"

wait_sf_lines() { # wait_sf_lines <file> <n> -> blocks until <file> has >= n lines, or fails
  local file=$1 n=$2
  for _ in $(seq 1 50); do
    [ "$(wc -l < "$file")" -ge "$n" ] && return 0
    sleep 0.1
  done
  fail "timed out waiting for $n line(s) in $file: $(cat "$file")"
}

# An untrusted-folder refusal is retried once in the same dispatch (naru task
# 2570), so each failed attempt here is two spawns.
wait_sf_lines "$SF_FAIL_LOG" 4
# ~10 more ticks: a watcher still retrying would add attempts and alerts here.
sleep 1.5
[ "$(wc -l < "$SF_FAIL_LOG")" -eq 4 ] ||
  fail "each failed task must be tried once (plus its one trust retry), not every tick: $(cat "$SF_FAIL_LOG")"
[ "$(sort "$SF_FAIL_LOG" | tr '\n' ' ')" = "$(printf '/execute-naru-task %s\n' "$SF_T1" "$SF_T1" "$SF_T2" "$SF_T2" | sort | tr '\n' ' ')" ] ||
  fail "a backed-off task must not wedge the project, the pick moves on: $(cat "$SF_FAIL_LOG")"
[ "$("$MESA" task show "$SF_T1" | jq -r .status)" = "todo" ] || fail "a failed spawn leaves the task todo"
[ "$("$MESA" task show "$SF_T2" | jq -r .status)" = "todo" ] || fail "a failed spawn leaves the task todo"
ok "a failed spawn is tried once per task, then backed off; the pick moves past it"

run 0 "$MESA" inbox list
[ "$(jqs 'length')" -eq 2 ] || fail "expected one alert per failed task, got $(jqs 'length'): $STDOUT"
[ "$(jqs '[.[] | select(.author == "queue-watcher" and .kind == "task-summary")] | length')" -eq 2 ] ||
  fail "the alerts are queue-watcher task summaries: $STDOUT"
SF_BODY=$(jq -r --argjson t "$SF_T1" '.[] | select(.task_id == $t) | .body' <<<"$STDOUT")
grep -q "task $SF_T1 " <<<"$SF_BODY" || fail "the alert must name task $SF_T1: $SF_BODY"
grep -qF "$SF_DIR" <<<"$SF_BODY" || fail "the alert must name the project folder $SF_DIR: $SF_BODY"
grep -q "Workspace not trusted" <<<"$SF_BODY" || fail "the alert must carry the spawn error: $SF_BODY"
ok "each failed spawn files exactly one queue-watcher alert naming the task, the folder and the error"

# Touched while still failing: tried again, but the same error files nothing
# new. updated_at has one-second resolution, so each touch waits out the
# revert's second.
sleep 1.1
run 0 "$MESA" task update "$SF_T1" --status todo
wait_sf_lines "$SF_FAIL_LOG" 6
sleep 0.5
[ "$(wc -l < "$SF_FAIL_LOG")" -eq 6 ] || fail "a touched task must be tried again once: $(cat "$SF_FAIL_LOG")"
[ "$("$MESA" inbox list | jq 'length')" -eq 2 ] || fail "the same error text must not be filed twice"
ok "a touched task is retried once, and the same failure files no second alert"

# Touched again, now failing with a different error: that one is its own alert.
echo "Rate limited, try again later" > "$STUB_DIR/spawnfail"
sleep 1.1
run 0 "$MESA" task update "$SF_T1" --status todo
wait_sf_lines "$SF_FAIL_LOG" 7
for _ in $(seq 1 50); do
  [ "$("$MESA" inbox list | jq 'length')" -ge 3 ] && break
  sleep 0.1
done
sleep 0.5
[ "$(wc -l < "$SF_FAIL_LOG")" -eq 7 ] || fail "a touched task must be tried again once, an error other than untrusted with no retry: $(cat "$SF_FAIL_LOG")"
run 0 "$MESA" inbox list
[ "$(jqs 'length')" -eq 3 ] || fail "a different error text is a second alert for the task: $STDOUT"
[ "$(jq --argjson t "$SF_T1" '[.[] | select(.task_id == $t)] | length' <<<"$STDOUT")" -eq 2 ] ||
  fail "both alerts name task $SF_T1: $STDOUT"
grep -q "Rate limited" <<<"$(jqs '.[0].body')" || fail "the new alert carries the new error: $STDOUT"
ok "the same task failing with a different error files a second alert"

# Fixed and touched: dispatched on the next tick.
rm "$STUB_DIR/spawnfail"
sleep 1.1
run 0 "$MESA" task update "$SF_T1" --status todo
wait_sf_lines "$SF_LOG" 1
[ "$(head -1 "$SF_LOG")" = "$SF_DIR|SF: task sf one|/execute-naru-task $SF_T1" ] ||
  fail "a touched task must dispatch once the spawn works; log: $(cat "$SF_LOG")"
[ "$("$MESA" task show "$SF_T1" | jq -r .status)" = "in_progress" ] || fail "the dispatched task is claimed"
[ "$("$MESA" inbox list | jq 'length')" -eq 3 ] || fail "a successful spawn files nothing"
ok "once fixed, touching the task dispatches it on the next tick"

kill "$SERVER_PID" 2>/dev/null; wait "$SERVER_PID" 2>/dev/null || true; SERVER_PID=""

# A supervisor definition that cannot be seeded is a failed spawn too: the
# task is reverted and alerted once, never left in_progress with no agent.
# Seeding fails under a throwaway HOME whose ~/.claude is a file. The backed-
# off task two is cancelled first, since a restart would retry it.
run 0 "$MESA" task update "$SF_T2" --status cancelled
mkdir -p "$TMP/sfSeedDir" "$TMP/badhome"
: > "$TMP/badhome/.claude"
SF_SEED_DIR=$(cd "$TMP/sfSeedDir" && pwd -P)
run 0 "$MESA" project create "SFSeed" --no-git
SF_SEED_P=$(jqs .id)
run 0 "$MESA" project update "$SF_SEED_P" --path "$SF_SEED_DIR"
run 0 "$MESA" task create "$SF_SEED_P" "task sf seed"
SF_SEED_T=$(jqs .id)
HOME="$TMP/badhome" MESA_CLAUDE_BIN="$SF_STUB" MESA_WATCH_TODO_TICK_MS=150 \
  "$MESA" serve --port "$SF_PORT" --watch-queue >/dev/null 2>&1 &
SERVER_PID=$!
wait_for_server "$SF_PORT"
for _ in $(seq 1 50); do
  [ "$("$MESA" inbox list | jq 'length')" -ge 4 ] && break
  sleep 0.1
done
sleep 1.5
run 0 "$MESA" inbox list
[ "$(jqs 'length')" -eq 4 ] || fail "a failed definition seed files exactly one alert: $STDOUT"
grep -q "cannot seed the supervisor agent definition" <<<"$(jqs '.[0].body')" ||
  fail "the alert names the seed failure: $STDOUT"
[ "$(jqs '.[0].task_id')" = "$SF_SEED_T" ] || fail "the alert names task $SF_SEED_T: $STDOUT"
[ "$("$MESA" task show "$SF_SEED_T" | jq -r .status)" = "todo" ] ||
  fail "a failed seed must revert the task, not leave it in_progress"
[ "$("$MESA" task events "$SF_SEED_T" | jq 'length')" -eq 3 ] ||
  fail "a failed seed is claimed once, not every tick: $("$MESA" task events "$SF_SEED_T")"
grep -q "sfSeedDir" "$SF_LOG" && fail "nothing may be spawned without the definition: $(cat "$SF_LOG")"
ok "a failed supervisor-definition seed reverts the task and is alerted once, like a failed spawn"

kill "$SERVER_PID" 2>/dev/null; wait "$SERVER_PID" 2>/dev/null || true; SERVER_PID=""

# ---- a backed-off spawn is retried after its window, no write needed (mesa task 1477) ----
# The backoff is time-based: MESA_WATCH_TODO_SPAWN_BACKOFF_MS shrinks the 2
# minute base so the doubling windows (600ms, 1.2s, 2.4s) fit in a test. Own db
# and server; the stub is the failing one above. The task is never touched.

export MESA_DB="$TMP/spawnretry.db"
: > "$SF_FAIL_LOG"
touch "$STUB_DIR/spawnfail"
mkdir -p "$TMP/srDir"
SR_DIR=$(cd "$TMP/srDir" && pwd -P)
run 0 "$MESA" project create "SR" --no-git
SR_P=$(jqs .id)
run 0 "$MESA" project update "$SR_P" --path "$SR_DIR"
run 0 "$MESA" task create "$SR_P" "task sr one"
SR_T=$(jqs .id)
SR_PORT=$(free_port)
MESA_CLAUDE_BIN="$SF_STUB" MESA_WATCH_TODO_TICK_MS=150 MESA_WATCH_TODO_SPAWN_BACKOFF_MS=600 \
  "$MESA" serve --port "$SR_PORT" --watch-queue >/dev/null 2>&1 &
SERVER_PID=$!
wait_for_server "$SR_PORT"

# Untouched, it is retried on its own: at least three attempts, still one alert.
wait_sf_lines "$SF_FAIL_LOG" 3
[ "$("$MESA" inbox list | jq 'length')" -eq 1 ] || fail "a retry of the same error files no second alert: $("$MESA" inbox list)"
grep -q "automatically" <<<"$("$MESA" inbox list | jq -r '.[0].body')" ||
  fail "the alert must say the watcher retries on its own"
ok "a failed spawn is retried after its backoff window with no write, and the alert is filed once"

# Fixed: the next retry dispatches it, still untouched.
rm "$STUB_DIR/spawnfail"
wait_sf_lines "$SF_LOG" 2 # line 1 is the earlier section's dispatch
sleep 0.3
[ "$("$MESA" task show "$SR_T" | jq -r .status)" = "in_progress" ] || fail "the retried task is claimed once the spawn works"
ok "once the cause is fixed the untouched task dispatches on a later tick"

kill "$SERVER_PID" 2>/dev/null; wait "$SERVER_PID" 2>/dev/null || true; SERVER_PID=""

# ---- the close guard (mesa task 1515): `task update --status done` with
# CLAUDE_CODE_SESSION_ID set is refused while that session still holds running
# work. Lives here rather than in cli-check.sh because it needs a stub `claude`
# and the real holder shell above (cli-check stays claude-free). The caller is
# not a descendant of the holder, so nothing is excluded as "the caller". ----

GUARD_SID="guard0001-0000-0000-0000-000000000000"
GUARD_HOME="$TMP/guardhome"
GUARD_CC="$TMP/guard-cc-projects"
mkdir -p "$GUARD_HOME" "$GUARD_CC" "$TMP/guardDir"
GUARD_DIR=$(cd "$TMP/guardDir" && pwd -P)
GUARD_STUB="$STUB_DIR/claude-guard"
GUARD_FAIL_STUB="$STUB_DIR/claude-guard-fail"
cat > "$GUARD_STUB" <<EOF
#!/usr/bin/env bash
if [ "\$1" = "agents" ]; then
  printf '[{"pid":%s,"id":"guard001","cwd":"$GUARD_DIR","kind":"background","startedAt":1783000000000,"sessionId":"$GUARD_SID","name":"guard","status":"busy","state":"working"}]\n' "\$(cat "$LIVE_PID_FILE")"
  exit 0
fi
exit 2
EOF
printf '#!/usr/bin/env bash\necho "stub claude agents is down" >&2\nexit 1\n' > "$GUARD_FAIL_STUB"
chmod +x "$GUARD_STUB" "$GUARD_FAIL_STUB"
GUARD_LOG="$NARU_HOME/logs/task-close-guard.log"

export MESA_DB="$TMP/guard.db"
run 0 "$MESA" project create "Guard" --no-git
GUARD_P=$(jqs .id)
run 0 "$MESA" task create "$GUARD_P" "task guard"
GUARD_T=$(jqs .id)
run 0 "$MESA" task update "$GUARD_T" --status in_progress

# run_guard <expected-exit> <stub> <args...> — `task update` as if run inside the session.
run_guard() {
  local expected=$1 stub=$2; shift 2
  set +e
  STDOUT=$(env HOME="$GUARD_HOME" CLAUDE_CODE_SESSION_ID="$GUARD_SID" MESA_CLAUDE_BIN="$stub" \
    MESA_CC_PROJECTS_DIR="$GUARD_CC" "$MESA" task update "$GUARD_T" "$@" 2>"$TMP/stderr")
  CODE=$?
  set -e
  STDERR=$(cat "$TMP/stderr")
  [ "$CODE" -eq "$expected" ] || fail "expected exit $expected, got $CODE: $* (stderr: $STDERR)"
}

start_holder
run_guard 1 "$GUARD_STUB" --status done --no-artifact gate
[ "$(jq -r .error.code <<<"$STDERR")" = "conflict" ] || fail "the refusal must be a conflict: $STDERR"
jq -r .error.message <<<"$STDERR" | grep -q "shell pid $HOLDER_CHILD" ||
  fail "the refusal must name the shell's pid $HOLDER_CHILD: $STDERR"
jq -r .error.message <<<"$STDERR" | grep -q -- '--force' || fail "the refusal must name --force: $STDERR"
[ "$("$MESA" task show "$GUARD_T" | jq -r .status)" = "in_progress" ] || fail "a refused close must write nothing"
grep -q "outcome=refused" "$GUARD_LOG" || fail "a refusal must be logged"
ok "a close inside a session with a live shell child is refused (conflict, names the pid), nothing written, logged"

run_guard 2 "$GUARD_STUB" --status done --no-artifact gate --force ""
ok "--force with an empty reason is a usage error"

run_guard 0 "$GUARD_STUB" --status done --no-artifact gate --force "handing off to the verifier"
[ "$(jqs .status)" = "done" ] || fail "--force must close the task"
grep -q 'outcome=forced .*reason="handing off to the verifier"' "$GUARD_LOG" ||
  fail "a forced close must log its reason: $(cat "$GUARD_LOG")"
ok "--force \"<reason>\" closes anyway and logs outcome=forced with the reason"

run 0 "$MESA" task update "$GUARD_T" --status in_progress
run 0 env HOME="$GUARD_HOME" MESA_CLAUDE_BIN="$GUARD_STUB" "$MESA" task update "$GUARD_T" --status done --no-artifact gate
[ "$(jqs .status)" = "done" ] || fail "no CLAUDE_CODE_SESSION_ID must close unguarded"
ok "with no CLAUDE_CODE_SESSION_ID the close is unguarded"

run 0 "$MESA" task update "$GUARD_T" --status in_progress
run_guard 0 "$GUARD_FAIL_STUB" --status done --no-artifact gate
[ "$(jqs .status)" = "done" ] || fail "a failing agents probe must allow the close"
ok "a failing 'claude agents' probe fails open: the close goes through"

stop_holder
run 0 "$MESA" task update "$GUARD_T" --status in_progress
run_guard 0 "$GUARD_STUB" --status done --no-artifact gate
[ "$(jqs .status)" = "done" ] || fail "no running work must allow the close"
ok "once the shell child is gone the close is allowed"

# ---- live toggle from the config's `serve` section (mesa task 1621) ----
#
# A server started WITHOUT --watch-queue has the loop running but idle. Setting
# serve.watch-queue in the config turns it on, and clearing it turns it off
# again, with no restart. Its own db, config and port, so the servers above
# cannot dispatch for it.
LIVE_DB="$TMP/live.db"
LIVE_CFG="$TMP/live-config.json"
mkdir -p "$TMP/projL"
DIR_L=$(cd "$TMP/projL" && pwd -P)
LIVE_PORT=$(free_port)
live_mesa() { MESA_DB="$LIVE_DB" MESA_CONFIG_FILE="$LIVE_CFG" "$MESA" "$@"; }
live_api() { # live_api <method> <path> <json>
  curl -s -o "$TMP/live-body" -w '%{http_code}' -X "$1" -H 'Content-Type: application/json' \
    --data "$3" "http://127.0.0.1:$LIVE_PORT$2"
}
echo '{"serve": {"watch-queue": true}}' > "$LIVE_CFG"
STDOUT=$(live_mesa project create L --no-git); LP=$(jq -r .id <<<"$STDOUT")
live_mesa project update "$LP" --path "$DIR_L" >/dev/null
MESA_DB="$LIVE_DB" MESA_CONFIG_FILE="$LIVE_CFG" MESA_CLAUDE_BIN="$STUB_DIR/claude" \
  MESA_WATCH_TODO_TICK_MS=150 "$MESA" serve --port "$LIVE_PORT" >/dev/null 2>&1 &
SERVER_PID=$!
wait_for_server "$LIVE_PORT"
STDOUT=$(live_mesa task create "$LP" "live one"); LT1=$(jq -r .id <<<"$STDOUT")
for _ in $(seq 1 50); do
  [ "$(live_mesa task show "$LT1" | jq -r .status)" = "in_progress" ] && break
  sleep 0.1
done
[ "$(live_mesa task show "$LT1" | jq -r .status)" = "in_progress" ] ||
  fail "serve.watch-queue in the config must start dispatching with no flag"
ok "a server started without --watch-queue dispatches once the config's serve.watch-queue is true"

CODE=$(live_api PUT /api/config/serve '{"watch_queue": false}')
[ "$CODE" = "200" ] || fail "PUT serve watch_queue false: expected 200, got $CODE: $(cat "$TMP/live-body")"
sleep 0.5  # let any tick already in flight finish
LIVE_LINES=$(wc -l < "$BG_LOG")
live_mesa task update "$LT1" --status done --no-artifact gate >/dev/null
STDOUT=$(live_mesa task create "$LP" "live two"); LT2=$(jq -r .id <<<"$STDOUT")
sleep 1.5  # ten ticks
[ "$(live_mesa task show "$LT2" | jq -r .status)" = "todo" ] ||
  fail "after serve.watch-queue is turned off the task must stay todo"
[ "$(wc -l < "$BG_LOG")" = "$LIVE_LINES" ] || fail "a disabled watcher must dispatch nothing"
ok "turning serve.watch-queue off through PUT /api/config/serve stops dispatching within a tick, no restart"

CODE=$(live_api PUT /api/config/serve '{"watch_queue": true}')
[ "$CODE" = "200" ] || fail "PUT serve watch_queue true: expected 200, got $CODE"
for _ in $(seq 1 50); do
  [ "$(live_mesa task show "$LT2" | jq -r .status)" = "in_progress" ] && break
  sleep 0.1
done
[ "$(live_mesa task show "$LT2" | jq -r .status)" = "in_progress" ] ||
  fail "turning serve.watch-queue back on must resume dispatching"
ok "turning it back on resumes dispatching"
kill "$SERVER_PID" 2>/dev/null || true; SERVER_PID=

# ---- the pre-rename names still work (naru task 1898) ----
#
# `--watch-todo` and a config holding only `serve.watch-todo` must each start
# dispatching exactly as `--watch-queue` / `serve.watch-queue` do. Own db,
# config and port.
AL_DB="$TMP/alias.db"
AL_CFG="$TMP/alias-config.json"
AL_PORT=$(free_port)
mkdir -p "$TMP/projAL"
DIR_AL=$(cd "$TMP/projAL" && pwd -P)
al_mesa() { MESA_DB="$AL_DB" MESA_CONFIG_FILE="$AL_CFG" "$MESA" "$@"; }
echo '{}' > "$AL_CFG"
STDOUT=$(al_mesa project create AL --no-git); ALP=$(jq -r .id <<<"$STDOUT")
al_mesa project update "$ALP" --path "$DIR_AL" >/dev/null
MESA_DB="$AL_DB" MESA_CONFIG_FILE="$AL_CFG" MESA_CLAUDE_BIN="$STUB_DIR/claude" \
  MESA_WATCH_TODO_TICK_MS=150 "$MESA" serve --port "$AL_PORT" --watch-todo >/dev/null 2>&1 &
SERVER_PID=$!
wait_for_server "$AL_PORT"
STDOUT=$(al_mesa task create "$ALP" "alias one"); AL1=$(jq -r .id <<<"$STDOUT")
for _ in $(seq 1 50); do
  [ "$(al_mesa task show "$AL1" | jq -r .status)" = "in_progress" ] && break
  sleep 0.1
done
[ "$(al_mesa task show "$AL1" | jq -r .status)" = "in_progress" ] ||
  fail "the old --watch-todo flag must still start the watcher"
ok "--watch-todo still starts the queue watcher"
kill "$SERVER_PID" 2>/dev/null; wait "$SERVER_PID" 2>/dev/null || true; SERVER_PID=""

echo '{"serve": {"watch-todo": true}}' > "$AL_CFG"
al_mesa task update "$AL1" --status done --no-artifact gate >/dev/null
MESA_DB="$AL_DB" MESA_CONFIG_FILE="$AL_CFG" MESA_CLAUDE_BIN="$STUB_DIR/claude" \
  MESA_WATCH_TODO_TICK_MS=150 "$MESA" serve --port "$AL_PORT" >/dev/null 2>&1 &
SERVER_PID=$!
wait_for_server "$AL_PORT"
STDOUT=$(al_mesa task create "$ALP" "alias two"); AL2=$(jq -r .id <<<"$STDOUT")
for _ in $(seq 1 50); do
  [ "$(al_mesa task show "$AL2" | jq -r .status)" = "in_progress" ] && break
  sleep 0.1
done
[ "$(al_mesa task show "$AL2" | jq -r .status)" = "in_progress" ] ||
  fail "a config holding only serve.watch-todo must still start the watcher"
ok "a config holding only the old serve.watch-todo key still starts the queue watcher"
kill "$SERVER_PID" 2>/dev/null; wait "$SERVER_PID" 2>/dev/null || true; SERVER_PID=""

# ---- stall watchdog (naru task 1953) ----
#
# A dispatched agent that goes silent on an in_progress task: the stub
# `claude agents` lists it live and idle forever, MESA_WATCH_TODO_STALL_MS
# shrinks the 20-minute threshold, and a stub `vox` records the phone
# notification. A `--bg` session has no send channel, so there is no nudge:
# exactly one notification, one inbox alert and one open ask, repeated on no
# later pass, and the task is never touched. Own db, config and port.
STALL_DB="$TMP/stall.db"
STALL_CFG="$TMP/stall-config.json"
STALL_PORT=$(free_port)
STALL_STUB="$TMP/stall-stub"
mkdir -p "$STALL_STUB" "$TMP/projS"
DIR_S=$(cd "$TMP/projS" && pwd -P)
sleep 600 &
HOLDER=$!
cat > "$STALL_STUB/claude" <<EOF
#!/usr/bin/env bash
if [ "\$1" = "--bg" ]; then echo "backgrounded · deadbeef (idle)"; exit 0; fi
if [ "\$1" = "agents" ]; then
  echo '[{"pid":$HOLDER,"id":"deadbeef","cwd":"$DIR_S","kind":"background","startedAt":1783000000000,"sessionId":"deadbeef-0000-0000-0000-000000000000","status":"idle","state":"working"}]'
  exit 0
fi
exit 2
EOF
chmod +x "$STALL_STUB/claude"
VOX_LOG="$TMP/stall-vox.log"
cat > "$STALL_STUB/vox" <<EOF
#!/usr/bin/env bash
[ "\$1" = notify ] || exit 2 # an older vox: no `events`, so `serve` starts no reader (naru task 2699)
printf '%s\n' "\$*" >> "$VOX_LOG"
printf '{"ok":true,"message_id":1,"chat_id":1}\n'
EOF
chmod +x "$STALL_STUB/vox"
echo '{"serve": {"watch-queue": true}}' > "$STALL_CFG"
stall_mesa() { MESA_DB="$STALL_DB" MESA_CONFIG_FILE="$STALL_CFG" "$MESA" "$@"; }
STDOUT=$(stall_mesa project create S --no-git); SP=$(jq -r .id <<<"$STDOUT")
stall_mesa project update "$SP" --path "$DIR_S" >/dev/null
MESA_DB="$STALL_DB" MESA_CONFIG_FILE="$STALL_CFG" MESA_CLAUDE_BIN="$STALL_STUB/claude" \
  MESA_VOX_BIN="$STALL_STUB/vox" MESA_WATCH_TODO_TICK_MS=150 MESA_WATCH_TODO_STALL_MS=1500 \
  "$MESA" serve --port "$STALL_PORT" >/dev/null 2>&1 &
SERVER_PID=$!
wait_for_server "$STALL_PORT"
STDOUT=$(stall_mesa task create "$SP" "a silent one"); ST=$(jq -r .id <<<"$STDOUT")
for _ in $(seq 1 100); do
  [ -s "$VOX_LOG" ] && break
  sleep 0.1
done
[ -s "$VOX_LOG" ] || fail "a silent agent must trigger a phone notification"
sleep 1.5  # ten more reaper passes: nothing may repeat
[ "$(wc -l < "$VOX_LOG")" -eq 1 ] || fail "exactly one notification expected: $(cat "$VOX_LOG")"
case "$(cat "$VOX_LOG")" in *"$ST"*"a silent one"*) ;; *) fail "notification must name the task id and name: $(cat "$VOX_LOG")" ;; esac
ALERTS=$(stall_mesa inbox list | jq '[.[] | select(.author == "queue-reaper")] | length')
[ "$ALERTS" = "1" ] || fail "exactly one stall alert expected, got $ALERTS"
ASKS=$(stall_mesa ask list --kind question | jq --argjson t "$ST" '[.[] | select(.task_id == $t and .status == "open")] | length')
[ "$ASKS" = "1" ] || fail "exactly one open stall ask expected on the task, got $ASKS"
[ "$(stall_mesa task show "$ST" | jq -r .status)" = "in_progress" ] ||
  fail "the watchdog must never move the task"
ok "a silent dispatched agent: one notification naming the task and one inbox alert, none repeated, task untouched"
kill "$SERVER_PID" 2>/dev/null || true; SERVER_PID=
kill "$HOLDER" 2>/dev/null || true; HOLDER=

# ---- stale-claim sweep (naru task 2033): a claimed in_progress task with no
# live agent for watchers.stale-claim-minutes goes back to todo, claim dropped,
# one note and one ask row; a fresh claim and one a live session owns stay. ----

SW_DB="$TMP/sweep.db"
SW_STUB="$STUB_DIR/claude-sweep"
printf '#!/bin/sh\necho "[]"\n' > "$SW_STUB"
chmod +x "$SW_STUB"
SW_CONFIG="$TMP/sweep-config.json"
echo '{"watchers": {"stale-claim-minutes": 1}}' > "$SW_CONFIG"
export MESA_DB="$SW_DB"
run 0 "$MESA" project create "Sweep" --no-git
SW=$(jqs .id)
run 0 "$MESA" task create "$SW" "stale one" --status todo
SW_OLD=$(jqs .id)
run 0 "$MESA" task create "$SW" "fresh one" --status todo
SW_NEW=$(jqs .id)
run 0 "$MESA" task update "$SW_OLD" --status in_progress
run 0 "$MESA" task claim "$SW_OLD" --owner ghost-session
run 0 "$MESA" task update "$SW_NEW" --status in_progress
run 0 "$MESA" task claim "$SW_NEW" --owner ghost-session
sqlite3 "$SW_DB" "update tasks set claimed_at = datetime('now','-5 minutes'), updated_at = datetime('now','-5 minutes') where id = $SW_OLD"
SW_PORT=$(free_port)
MESA_CLAUDE_BIN="$SW_STUB" MESA_WATCH_TODO_TICK_MS=150 MESA_CONFIG_FILE="$SW_CONFIG" \
  "$MESA" serve --port "$SW_PORT" >/dev/null 2>&1 &
SERVER_PID=$!
wait_for_server "$SW_PORT"
for _ in $(seq 1 100); do
  [ "$("$MESA" task show "$SW_OLD" | jq -r .status)" = todo ] && break
  sleep 0.1
done
sleep 0.6  # several more passes: nothing may repeat
[ "$("$MESA" task show "$SW_OLD" | jq -r .status)" = todo ] || fail "the stale claim was not swept"
"$MESA" task show "$SW_OLD" | jq -e '.owner == null and .claimed_at == null and (.notes | length) == 1' >/dev/null || fail "swept task: claim or note wrong"
[ "$("$MESA" ask list | jq --argjson t "$SW_OLD" '[.[] | select(.task_id == $t)] | length')" = 1 ] || fail "exactly one ask row for the swept task"
[ "$("$MESA" task show "$SW_NEW" | jq -r .status)" = in_progress ] || fail "a fresh claim was swept"
ok "a stale claim with no live agent goes back to todo with a note and one ask row, once; a fresh claim stays"
kill "$SERVER_PID" 2>/dev/null; wait "$SERVER_PID" 2>/dev/null || true; SERVER_PID=""

# ---- run profile (naru task 2647): a dispatched task of a project with a
# run profile closes with a commit citing it -> the reaper pass restarts the
# project's dev server (a real python http.server here), checks the health
# URL, and records the outcome as a task note and a live result. A command
# that fails, and a health URL that never answers 2xx, are reported. Own db,
# port and stub; the stub lists every job `busy`, so the reaper never stops
# one and only the run profile acts. ----

RP_DB="$TMP/rp.db"
RP_IDS="$TMP/rp-ids"
touch "$RP_IDS"
mkdir -p "$TMP/rpRepo"
RP_DIR=$(cd "$TMP/rpRepo" && pwd -P)
git -C "$RP_DIR" init -q
git -C "$RP_DIR" -c user.email=t@t -c user.name=t commit -q --allow-empty -m root
RP_STUB="$STUB_DIR/claude-rp"
cat > "$RP_STUB" <<EOF
#!/usr/bin/env bash
if [ "\$1" = "--bg" ]; then
  ID=rp\$(( \$(wc -l < "$RP_IDS") + 1 ))
  echo "\$ID" >> "$RP_IDS"
  echo "backgrounded · \$ID (idle — send a prompt to start)"
  exit 0
fi
if [ "\$1" = "agents" ]; then
  printf '['; FIRST=1
  while read -r id; do
    [ "\$FIRST" = 1 ] || printf ','; FIRST=0
    printf '{"pid":424242,"id":"%s","cwd":"$RP_DIR","kind":"background","startedAt":1783000000000,"sessionId":"%s-0000-0000-0000-000000000000","name":"rp","status":"busy","state":"working"}' "\$id" "\$id"
  done < "$RP_IDS"
  printf ']\n'; exit 0
fi
exit 0
EOF
chmod +x "$RP_STUB"
rp_mesa() { MESA_DB="$RP_DB" "$MESA" "$@"; }

APP_PORT=$(free_port)
HEALTH="http://127.0.0.1:$APP_PORT/"
# The "dev server": started by hand, as in the evidence, pid in a file.
cat > "$RP_DIR/restart.sh" <<EOF
#!/usr/bin/env bash
[ -f "$RP_DIR/pid" ] && kill "\$(cat "$RP_DIR/pid")" 2>/dev/null
sleep 0.3
python3 -m http.server $APP_PORT --bind 127.0.0.1 >/dev/null 2>&1 &
echo \$! > "$RP_DIR/pid"
EOF
chmod +x "$RP_DIR/restart.sh"
(cd "$RP_DIR" && ./restart.sh)
for _ in $(seq 1 50); do curl -sf "$HEALTH" >/dev/null && break; sleep 0.1; done
OLD_PID=$(cat "$RP_DIR/pid")

STDOUT=$(rp_mesa project create "RunProf" --no-git); RPP=$(jq -r .id <<<"$STDOUT")
rp_mesa project update "$RPP" --path "$RP_DIR" >/dev/null
# Validation: a health URL before a restart command, and the real install,
# are refused.
run 1 env MESA_DB="$RP_DB" "$MESA" project update "$RPP" --run-health "$HEALTH"
[ "$(jq -r .error.code <<<"$STDERR")" = validation ] || fail "a health URL with no profile must be validation: $STDERR"
run 1 env MESA_DB="$RP_DB" "$MESA" project update "$RPP" --run-restart "scripts/self-deploy.sh"
[ "$(jq -r .error.code <<<"$STDERR")" = validation ] || fail "a real-install restart must be validation: $STDERR"
run 0 env MESA_DB="$RP_DB" "$MESA" project update "$RPP" --run-restart ./restart.sh --run-health "$HEALTH"
[ "$(jqs '.run_profile.restart')|$(jqs '.run_profile.health')|$(jqs '.run_profile.dir')" = "./restart.sh|$HEALTH|null" ] ||
  fail "project update must echo the run profile: $STDOUT"
ok "project update sets a run profile and refuses a dangling or real-install one"

RP_PORT=$(free_port)
MESA_DB="$RP_DB" MESA_CLAUDE_BIN="$RP_STUB" MESA_WATCH_TODO_TICK_MS=150 MESA_RUN_HEALTH_WAIT_MS=2500 \
  "$MESA" serve --port "$RP_PORT" --watch-queue >/dev/null 2>&1 &
SERVER_PID=$!
wait_for_server "$RP_PORT"
STDOUT=$(rp_mesa live start --no-agent); RP_SESSION=$(jqs .id)

rp_land() { # rp_land <task id> -> waits until it is in_progress, commits citing it, closes it
  local t=$1
  for _ in $(seq 1 50); do
    [ "$(rp_mesa task show "$t" | jq -r .status)" = in_progress ] && break
    sleep 0.1
  done
  [ "$(rp_mesa task show "$t" | jq -r .status)" = in_progress ] || fail "task $t was never dispatched"
  sleep 1.1  # a commit strictly after the claim second
  git -C "$RP_DIR" -c user.email=t@t -c user.name=t commit -q --allow-empty -m "task $t: change"
  rp_mesa task update "$t" --status done --no-artifact gate >/dev/null
}
rp_note() { # rp_note <task id> -> prints the run-profile note once it exists (waits up to 10s)
  local n
  for _ in $(seq 1 100); do
    n=$(rp_mesa task show "$1" | jq -r '[.notes[].body | select(startswith("Run profile:"))] | .[0] // empty')
    [ -n "$n" ] && { echo "$n"; return 0; }
    sleep 0.1
  done
  fail "no run-profile note on task $1: $(rp_mesa task show "$1")"
}
rp_notes() { rp_mesa task show "$1" | jq '[.notes[].body | select(startswith("Run profile:"))] | length'; }
rp_result() { sqlite3 "$RP_DB" "select text from live_results where session_id = $RP_SESSION and text like 'Task $1 landed in%'"; }

STDOUT=$(rp_mesa task create "$RPP" "first change"); RT1=$(jqs .id)
rp_land "$RT1"
N=$(rp_note "$RT1")
[ "$N" = "Run profile: restarted, healthy (HTTP 200 from $HEALTH)." ] || fail "healthy note wrong: $N"
NEW_PID=$(cat "$RP_DIR/pid")
[ "$NEW_PID" != "$OLD_PID" ] || fail "the dev server pid must change"
! kill -0 "$OLD_PID" 2>/dev/null || fail "the old dev server must be gone"
[ "$(curl -s -o /dev/null -w '%{http_code}' "$HEALTH")" = 200 ] || fail "the restarted server must answer 200"
R=$(rp_result "$RT1")
grep -Eq "^Task $RT1 landed in RunProf \(commit [0-9a-f]+\): restarted, healthy \(HTTP 200 from $HEALTH\)\.$" <<<"$R" ||
  fail "live result must say restarted, healthy: $R"
grep -q "restart: ./restart.sh" "$NARU_HOME/logs/run-$RPP.log" || fail "the restart must be logged in logs/run-<id>.log"
sleep 1  # more passes: fired once only
[ "$(rp_notes "$RT1")" = 1 ] || fail "a landing restarts once"
ok "a landed task restarts the dev server once (new pid, health 200), noted on the task and in the live result"

# A health URL that never answers 2xx is reported.
rp_mesa project update "$RPP" --run-health "${HEALTH}missing" >/dev/null
STDOUT=$(rp_mesa task create "$RPP" "second change"); RT2=$(jqs .id)
rp_land "$RT2"
N=$(rp_note "$RT2")
grep -q "^Run profile: restarted, but ${HEALTH}missing was not healthy after 2.5s: HTTP 404\.$" <<<"$N" ||
  fail "failing health note wrong: $N"
grep -q "not healthy" <<<"$(rp_result "$RT2")" || fail "the live result must carry the health failure"
ok "a health check that never passes is reported"

# A restart command that fails is reported.
rp_mesa project update "$RPP" --run-restart "exit 7" >/dev/null
STDOUT=$(rp_mesa task create "$RPP" "third change"); RT3=$(jqs .id)
rp_land "$RT3"
N=$(rp_note "$RT3")
grep -q "^Run profile: restart command exited 7" <<<"$N" || fail "failing command note wrong: $N"
ok "a failing restart command is reported"

# A commit still on a worktree branch is not the served code: nothing until
# it is merged into the project's HEAD, then the restart.
rp_mesa project update "$RPP" --run-restart ./restart.sh --run-health "$HEALTH" >/dev/null
STDOUT=$(rp_mesa task create "$RPP" "branch change"); RT5=$(jqs .id)
for _ in $(seq 1 50); do
  [ "$(rp_mesa task show "$RT5" | jq -r .status)" = in_progress ] && break
  sleep 0.1
done
sleep 1.1
git -C "$RP_DIR" branch -q side
git -C "$RP_DIR" worktree add -q "$TMP/rpWorktree" side
git -C "$TMP/rpWorktree" -c user.email=t@t -c user.name=t commit -q --allow-empty -m "task $RT5: on a branch"
rp_mesa task update "$RT5" --status done --no-artifact gate >/dev/null
sleep 1.5
[ "$(rp_notes "$RT5")" = 0 ] || fail "a commit not in HEAD must not restart: $(rp_mesa task show "$RT5")"
git -C "$RP_DIR" merge -q --ff-only side
N=$(rp_note "$RT5")
[ "$N" = "Run profile: restarted, healthy (HTTP 200 from $HEALTH)." ] || fail "merged landing note wrong: $N"
ok "a landing waits until its commit is in the project's HEAD, then restarts"

# No profile, no behaviour change.
rp_mesa project update "$RPP" --run-restart "" >/dev/null
[ "$(rp_mesa project show "$RPP" | jq -r .run_profile)" = null ] || fail "--run-restart \"\" must remove the profile"
STDOUT=$(rp_mesa task create "$RPP" "fourth change"); RT4=$(jqs .id)
rp_land "$RT4"
sleep 1.5
[ "$(rp_notes "$RT4")" = 0 ] || fail "a project with no run profile must restart nothing"
ok "no run profile: nothing restarted, nothing noted"
kill "$(cat "$RP_DIR/pid")" 2>/dev/null || true
kill "$SERVER_PID" 2>/dev/null; wait "$SERVER_PID" 2>/dev/null || true; SERVER_PID=""

echo "ALL OK ($CHECKS checks)"
