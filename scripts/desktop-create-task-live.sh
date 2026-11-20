#!/usr/bin/env bash
# Live check of the native desktop app's create-task form (naru task 2913,
# docs/desktop.md). macOS only, needs loki, jq and a display. Runs in parallel
# with other worktrees' runs: own NARU_DEV_DIR/NARU_DEV_PORT, input serialized
# by desktop-live-lib.sh.
#
# Launches its OWN debug app on a throwaway home (never the real install, nor
# the dev db), seeds one project with one task, then asserts:
#   - the tab row's `project-add-task` opens the form (`create-task`) over the
#     board, which stays on the Board tab;
#   - typing a description, choosing high and tags, then
#     `create-task-submit-todo` lands a todo task with that priority and those
#     tags in `naru task show` within 2 s, closes the form and draws its card;
#   - `create-task-submit` lands a backlog task within 2 s;
#   - Escape closes the form without creating anything.
# Builds the debug app and CLI first. Removes everything it made on exit.
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-create-task-live: skipped (macOS only)"; exit 0; fi
fail() { echo "FAIL: $*" >&2; exit 1; }
. "$(dirname "$0")/desktop-live-lib.sh"

root="$(cd "$(dirname "$0")/.." && pwd)"
T=$(mktemp -d "${TMPDIR:-/tmp}/desktop-create-task-live.XXXXXX")
APP=""
cleanup() {
  [ -n "$APP" ] && kill "$APP" 2>/dev/null
  rm -rf "${T:?}"
  true
}
trap cleanup EXIT

mkdir -p "$T/home" "$T/tree"
export NARU_HOME="$T/home" NARU_DB="$T/home/naru.db" NARU_CC_PROJECTS_DIR="$T/tree"
export NARU_KB_DIR="$T/home/kb" NARU_CONFIG_FILE="$T/home/config.json" NARU_HOOKS_FILE="$T/home/hooks.json"
export NARU_SERVE_URL="http://127.0.0.1:$PORT"

(cd "$root" && cargo build --quiet --bin naru && cargo build --quiet -p naru-desktop)
naru() { "$root/target/debug/naru" "$@"; }

project=$(naru project create "desktop-create-task-live $$" --no-git | jq -r '.id')
naru task create "already here" --project "$project" >/dev/null
count() { naru task list --project "$project" | jq 'length'; }

"$root/target/debug/naru-desktop" >"$T/app.log" 2>&1 &
APP=$!
W=""
for _ in $(seq 1 40); do
  W=$(loki windows --title Naru --pid "$APP" -f json 2>/dev/null | jq -r '.[0].window_id // empty')
  [ -n "$W" ] && break
  sleep 0.5
done
[ -n "$W" ] || fail "no window titled Naru for pid $APP (log: $(tail -3 "$T/app.log"))"
desktop_place "$APP"
loki tree "$W" --depth 1 -f json >/dev/null   # the throwaway query
sleep 1

has_element() { [ -n "$(loki find "$W" --id "$1" -f json | jq -r '.[0].identifier // empty')" ]; }
no_element() { ! has_element "$1"; }
# click <ax id>: waits up to 5 s for the element, then clicks it.
click() {
  for _ in 1 2 3 4 5 6 7 8 9 10; do
    if has_element "$1"; then
      loki click-element "$W" --id "$1" >/dev/null && return 0
    fi
    sleep 0.5
  done
  fail "no element $1"
}
label() { loki find "$W" --id "$1" -f json | jq -r '.[0].title // empty'; }
label_is() { [ "$(label "$1")" = "$2" ]; }
# wait_for <seconds> <what> <command...>: polls every 0.25 s.
wait_for() {
  local secs=$1 what=$2; shift 2
  local n=$((secs * 4))
  for _ in $(seq "$n"); do
    "$@" && return 0
    sleep 0.25
  done
  fail "$what (not within ${secs} s)"
}
# task_with <description>: the task's JSON, empty while there is none.
task_with() { naru task list --project "$project" | jq -c --arg d "$1" '[.[] | select(.name == $d)][0] // empty'; }
exists() { [ -n "$(task_with "$1")" ]; }

click "nav-project-$project"
wait_for 5 "screen-title to read the project" label_is screen-title "desktop-create-task-live $$"

# 1. Create + send to queued, high, two tags.
click project-add-task
wait_for 5 "the form to open" has_element create-task
label_is project-tab-board "Board (selected)" || fail "project-tab-board reads '$(label project-tab-board)' under the form"
echo "ok: Add task opens the form over the board"
click create-task-description
desc="Made in the app $$"
loki type --window "$W" "$desc" >/dev/null
click create-task-priority-high
click create-task-tags
loki type --window "$W" "alpha, beta" >/dev/null
click create-task-submit-todo
wait_for 2 "the queued task in naru task list" exists "$desc"
id=$(task_with "$desc" | jq -r '.id')
shown=$(naru task show "$id")
[ "$(jq -r '.status' <<<"$shown")" = todo ] || fail "task $id is $(jq -r '.status' <<<"$shown"), want todo"
[ "$(jq -r '.priority' <<<"$shown")" = high ] || fail "task $id is $(jq -r '.priority' <<<"$shown"), want high"
[ "$(jq -c '.tags' <<<"$shown")" = '["alpha","beta"]' ] || fail "task $id tags $(jq -c '.tags' <<<"$shown")"
wait_for 5 "the form to close" no_element create-task
wait_for 5 "the new card" has_element "task-card-$id"
echo "ok: create + send to queued landed task $id (todo, high, alpha/beta) and its card"

# 2. Create (backlog).
click project-add-task
wait_for 5 "the form to open again" has_element create-task
click create-task-description
desc2="Backlog from the app $$"
loki type --window "$W" "$desc2" >/dev/null
click create-task-submit
wait_for 2 "the backlog task in naru task list" exists "$desc2"
[ "$(task_with "$desc2" | jq -r '.status')" = backlog ] || fail "Create made a $(task_with "$desc2" | jq -r '.status') task"
wait_for 5 "the form to close" no_element create-task
echo "ok: create landed a backlog task"

# 3. Escape discards.
before=$(count)
click project-add-task
wait_for 5 "the form to open a third time" has_element create-task
click create-task-description
loki type --window "$W" "never saved" >/dev/null
loki key --window "$W" escape >/dev/null
wait_for 5 "escape to close the form" no_element create-task
[ "$(count)" = "$before" ] || fail "escape created a task"
echo "ok: escape closes the form without creating"

echo "desktop-create-task-live: PASS"
