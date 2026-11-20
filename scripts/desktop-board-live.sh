#!/usr/bin/env bash
# Live check of the native desktop app's project board (naru task 2894,
# docs/desktop.md). macOS only, needs loki and a display. Expects the app
# already running via scripts/dev-desktop.sh (the dev env, ~/.naru-dev). Runs
# in parallel with other worktrees' runs: own NARU_DEV_DIR/NARU_DEV_PORT,
# input serialized by desktop-live-lib.sh.
#
# Creates a throwaway project and task in it, waits for the project's nav row
# (another process's commit), opens the project and the card, clicks `task-status-in_progress` and asserts `naru task show` reads
# in_progress within 2 s; then moves the task to backlog from the CLI and
# asserts the panel's `task-panel-status` follows within 2 s (timed). The task
# project (and its task) is deleted on exit. Every naru command carries the dev NARU_HOME/NARU_DB.
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-board-live: skipped (macOS only)"; exit 0; fi
fail() { echo "FAIL: $*" >&2; exit 1; }

. "$(dirname "$0")/desktop-live-lib.sh"
naru_dev() { NARU_HOME="$DEV" NARU_DB="$DEV/naru.db" naru "$@"; }
PID=$(desktop_pid) || fail "naru-desktop is not running from $ROOT (scripts/dev-desktop.sh); or set NARU_DESKTOP_PID"
desktop_place "$PID"
W=$(loki windows --title Naru --pid "$PID" -f json | jq -r '.[0].window_id // empty')
[ -n "$W" ] || fail "no window titled Naru for pid $PID"

# A project of its own, so the card is on screen (a dev project with hundreds
# of tasks would put it below the fold, where a click lands nowhere).
project=$(naru_dev project create "desktop-board-live $$" --no-git | jq -r '.id')
[ -n "$project" ] || fail "could not create the throwaway project"
trap 'naru_dev project delete "$project" >/dev/null 2>&1 || true' EXIT
id=$(naru_dev task create "desktop-board-live throwaway $$" --project "$project" --status todo | jq -r '.id')
[ -n "$id" ] || fail "could not create the throwaway task"
echo "ok: created task $id in project $project"

loki tree "$W" --depth 1 -f json >/dev/null   # the throwaway query
sleep 1

# click <ax id>: waits up to 5 s for the element, then clicks it.
click() {
  for _ in 1 2 3 4 5 6 7 8 9 10; do
    if [ -n "$(loki find "$W" --id "$1" -f json | jq -r '.[0].identifier // empty')" ]; then
      loki click-element "$W" --id "$1" >/dev/null && return 0
    fi
    sleep 0.5
  done
  fail "no element $1"
}
# label <ax id>: the element's title (its aria label).
label() { loki find "$W" --id "$1" -f json | jq -r '.[0].title // empty'; }

click "nav-project-$project"
click "task-card-$id"
click "task-status-in_progress"
got=""
for _ in 1 2 3 4; do
  got=$(naru_dev task show "$id" | jq -r .status)
  [ "$got" = in_progress ] && break
  sleep 0.5
done
[ "$got" = in_progress ] || fail "naru task show $id reads '$got' 2 s after clicking task-status-in_progress, want in_progress"
echo "ok: the click wrote in_progress"

[ "$(label task-panel-status)" = in_progress ] || fail "task-panel-status reads '$(label task-panel-status)', want in_progress"
start=$(perl -MTime::HiRes=time -e 'print time')
naru_dev task update "$id" --status backlog >/dev/null
seen=""
for _ in $(seq 1 40); do
  seen=$(label task-panel-status)
  [ "$seen" = backlog ] && break
  sleep 0.05
done
took=$(perl -MTime::HiRes=time -e "printf '%.2f', time - $start")
[ "$seen" = backlog ] || fail "task-panel-status reads '$seen' 2 s after naru task update --status backlog, want backlog"
perl -e "exit(\$ARGV[0] <= 2.0 ? 0 : 1)" "$took" || fail "the panel took ${took}s to follow the CLI, want <= 2 s"
echo "ok: the panel followed the CLI to backlog in ${took}s"
echo "desktop-board-live: PASS"
