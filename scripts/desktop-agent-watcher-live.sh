#!/usr/bin/env bash
# Live check of the native desktop app's Agent watcher (naru task 2906,
# docs/desktop.md). macOS only, needs loki, jq, curl and a display. Expects
# the app already running via scripts/dev-desktop.sh (the dev env,
# ~/.naru-dev) and the dev serve on :7771. Runs in parallel with other
# worktrees' runs: own NARU_DEV_DIR/NARU_DEV_PORT, input serialized by
# desktop-live-lib.sh.
#
# Seeds a throwaway project with one in_progress task, one todo and one todo
# blocked by a backlog task, opens Agent watcher (`nav-agent-watcher`) and
# asserts: `watcher-job-task-<id>` for the running task, `watcher-queue-task-<id>`
# for both todos (and none for the backlog blocker); the set of queue task ids
# the app shows for the throwaway project equals the dev serve's
# `GET /api/agents/orbit` queue for it; `naru task update --status done` on the
# running task takes its job node away within 7 s (the 500 ms change poll, or
# at the latest the 5 s feed poll); clicking a queued task opens its project's
# board (`screen-title` = the project name) with `task-panel` on it. Everything
# it made is deleted on exit. Every naru command carries the dev NARU_HOME/NARU_DB.
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-agent-watcher-live: skipped (macOS only)"; exit 0; fi
fail() { echo "FAIL: $*" >&2; exit 1; }

. "$(dirname "$0")/desktop-live-lib.sh"
SERVE="${NARU_DEV_SERVE_URL:-http://127.0.0.1:$PORT}"
naru_dev() { NARU_HOME="$DEV" NARU_DB="$DEV/naru.db" naru "$@"; }
PID=$(desktop_pid) || fail "naru-desktop is not running from $ROOT (scripts/dev-desktop.sh); or set NARU_DESKTOP_PID"
desktop_place "$PID"
W=$(loki windows --title Naru --pid "$PID" -f json | jq -r '.[0].window_id // empty')
[ -n "$W" ] || fail "no window titled Naru for pid $PID"

project=""
cleanup() {
  [ -n "$project" ] && naru_dev project delete "$project" >/dev/null 2>&1
  true
}
trap cleanup EXIT

name="desktop-agent-watcher-live $$"
project=$(naru_dev project create "$name" --no-git | jq -r '.id')
[ -n "$project" ] || fail "could not create the throwaway project"
run=$(naru_dev task create --project "$project" "desktop-agent-watcher-live running $$" --status in_progress | jq -r '.id')
todo=$(naru_dev task create --project "$project" "desktop-agent-watcher-live queued $$" --status todo | jq -r '.id')
blocked=$(naru_dev task create --project "$project" "desktop-agent-watcher-live blocked $$" --status todo | jq -r '.id')
blocker=$(naru_dev task create --project "$project" "desktop-agent-watcher-live blocker $$" --status backlog | jq -r '.id')
naru_dev task block "$blocked" --by "$blocker" >/dev/null
echo "ok: project $project, running #$run, queued #$todo, blocked #$blocked (by #$blocker)"

loki tree "$W" --depth 1 -f json >/dev/null   # the throwaway query
sleep 1

has() { [ -n "$(loki find "$W" --id "$1" -f json | jq -r '.[0].identifier // empty')" ]; }
# wait_for <ax id>: up to 10 s for the element.
wait_for() {
  for _ in $(seq 1 20); do
    has "$1" && return 0
    sleep 0.5
  done
  fail "no element $1"
}
# reveal <ax id>: the queue list scrolls inside a 320px card, so on a dev db
# with a long queue a new project's chip sits below its fold, where a click
# lands on whatever is drawn there. Wheel-scroll the card until the chip is
# inside it (a no-op for anything that is not a queue chip).
reveal() {
  local cx cy ch y h dy
  case "$1" in watcher-queue-task-*) ;; *) return 0 ;; esac
  for _ in $(seq 20); do
    read -r cx cy ch <<<"$(loki find "$W" --id watcher-queue -f json | jq -r '.[0].frame | "\((.x + .width / 2)|floor) \(.y|floor) \(.height|floor)"')"
    read -r y h <<<"$(loki find "$W" --id "$1" -f json | jq -r '.[0].frame | "\(.y|floor) \(.height|floor)"')"
    # The card's own title row sits above the list: keep clear of it.
    if [ "$y" -ge $((cy + 50)) ] && [ $((y + h)) -le $((cy + ch - 12)) ]; then return 0; fi
    # Aim the chip at the card's middle; the next pass corrects any clamp.
    dy=$((y + h / 2 - cy - ch / 2))
    loki wheel --window "$W" "$cx" $((cy + ch / 2)) "0,$dy" >/dev/null
    sleep 0.15
  done
  fail "could not scroll $1 into the queue card"
}
click() { wait_for "$1"; reveal "$1"; loki click-element "$W" --id "$1" >/dev/null; }
label() { loki find "$W" --id "$1" -f json | jq -r '.[0].title // empty'; }

click nav-agent-watcher
wait_for watcher
wait_for "watcher-job-task-$run"
wait_for "watcher-queue-task-$todo"
wait_for "watcher-queue-task-$blocked"
has "watcher-queue-task-$blocker" && fail "the backlog task #$blocker is in the queue"
has "watcher-queue-task-$run" && fail "the running task #$run is in the queue"
echo "ok: job #$run and queued #$todo, #$blocked are on the map"

# The app's queue ids for the throwaway project (its own task ids picked out
# of every watcher-queue-task-* id) against dev serve's feed.
mine=$(naru_dev task list --project "$project" | jq -c '[.[].id] | sort')
app=$(loki find "$W" --label watcher-queue-task- -f json |
  jq -c --argjson mine "$mine" '[.[] | .identifier | select(startswith("watcher-queue-task-")) | ltrimstr("watcher-queue-task-") | tonumber | select(. as $i | $mine | index($i))] | sort')
api=$(curl -s -H "Host: ${SERVE#http://}" "$SERVE/api/agents/orbit" |
  jq -c --argjson p "$project" '[.queue[] | select(.kind == "task" and .projectId == $p) | .id] | sort')
[ -n "$api" ] && [ "$api" != "[]" ] || fail "dev serve's /api/agents/orbit shows no queue for project $project (is serve up on $SERVE?)"
[ "$app" = "$api" ] || fail "the app's queue for project $project is $app, dev serve's is $api"
echo "ok: the app's queue for project $project equals dev serve's: $app"

naru_dev task update "$run" --status done --artifact desktop-agent-watcher-live --result "desktop-agent-watcher-live" >/dev/null
gone=""
for _ in $(seq 1 14); do
  if ! has "watcher-job-task-$run"; then gone=1; break; fi
  sleep 0.5
done
[ -n "$gone" ] || fail "the job node for #$run is still there 7 s after it was marked done"
echo "ok: the job node for #$run went within 7 s"

click "watcher-queue-task-$todo"
wait_for task-panel
for _ in $(seq 1 10); do
  [ "$(label screen-title)" = "$name" ] && break
  sleep 0.5
done
[ "$(label screen-title)" = "$name" ] || fail "screen-title is '$(label screen-title)' after clicking the queued task, want '$name'"
[ "$(label task-panel)" = "Task $todo" ] || fail "task-panel is '$(label task-panel)', want 'Task $todo'"
echo "ok: a queued task opens its project's board with the task panel on #$todo"
echo "desktop-agent-watcher-live: PASS"
