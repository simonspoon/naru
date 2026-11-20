#!/usr/bin/env bash
# Live check of the board polish (naru task 2944,
# crates/naru-desktop/VISUAL.md section "Board (+ task panel, create-task)").
# macOS only, needs loki, khora, jq, sips and a display. Expects the app
# already running via scripts/dev-desktop.sh (the dev env, ~/.naru-dev) and
# the dev serve on :7771 (scripts/dev-env.sh). Runs in parallel with other
# worktrees' runs: own NARU_DEV_DIR/NARU_DEV_PORT, input serialized by
# desktop-live-lib.sh. Never the real install: it refuses :7777.
#
# On one seeded throwaway project (four tasks across the columns, one of them
# blocked, and a subtask in its parent's column) it re-takes the group's
# web/native pairs, the web viewport set to the native window's size at its
# pixel ratio and the same theme:
#   <out>/dark/board-{native,web}.png, board--task-panel, board--create-task
#   <out>/light/board-{native,web}.png
# <out> is $NARU_AUDIT_OUT or $TMPDIR/naru-polish-board; screenshots never go
# in the repo. Along the way it asserts what the polish must keep: the four
# columns and every card are drawn, the subtask's card sits under its parent's
# and is indented, the panel and the form open with their AX ids and close
# again. The theme in force before the run is put back, and the project is
# deleted, on exit. Every naru command carries the dev NARU_HOME/NARU_DB.
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-polish-board-live: skipped (macOS only)"; exit 0; fi
fail() { echo "FAIL: $*" >&2; exit 1; }

. "$(dirname "$0")/desktop-live-lib.sh"
[ "$((10#$PORT))" != 7777 ] || fail "refusing port 7777 (the real install's)"
SERVE="http://127.0.0.1:$PORT"
OUT="${NARU_AUDIT_OUT:-${TMPDIR:-/tmp}/naru-polish-board}"
SETTLE="${NARU_AUDIT_SETTLE:-1.5}"
naru_dev() { NARU_HOME="$DEV" NARU_DB="$DEV/naru.db" naru "$@"; }

PID=$(desktop_pid) || fail "naru-desktop is not running from $ROOT (scripts/dev-desktop.sh); or set NARU_DESKTOP_PID"
desktop_place "$PID"
W=$(loki windows --title Naru --pid "$PID" -f json | jq -r '.[0].window_id // empty')
[ -n "$W" ] || fail "no window titled Naru for pid $PID"
curl -fsS "$SERVE/api/projects" >/dev/null || fail "dev serve is not answering at $SERVE"

# The web viewport is the native window's size (points) at its pixel ratio.
read -r WW WH < <(loki windows --pid "$PID" -f json | jq -r --argjson w "$W" '.[] | select(.window_id == $w) | .frame | "\(.width | floor) \(.height | floor)"') || fail "no frame for window $W"
mkdir -p "$OUT"
loki screenshot --window "$W" -o "$OUT/.probe.png" >/dev/null
px=$(sips -g pixelWidth "$OUT/.probe.png" | awk '/pixelWidth/ {print $2}')
DPR=$(( (px + WW / 2) / WW ))
[ "$DPR" -ge 1 ] || DPR=1
rm -f "$OUT/.probe.png"

prev_theme=$(jq -r '.appearance.theme // "system"' "$DEV/config.json" 2>/dev/null || echo system)
[ -n "$prev_theme" ] || prev_theme=system
project=""
S=""
cleanup() {
  [ -n "$S" ] && khora kill "$S" >/dev/null 2>&1
  [ -n "$project" ] && naru_dev project delete "$project" >/dev/null 2>&1
  naru_dev theme use "$prev_theme" >/dev/null 2>&1
  true
}
trap cleanup EXIT

# --- Seed ----------------------------------------------------------------------
project=$(naru_dev project create "Board polish $$" --no-git | jq -r '.id')
[ -n "$project" ] || fail "could not create the throwaway project"
mk() { naru_dev task create "$1" --project "$project" "${@:2}" | jq -r '.id'; }
t_todo=$(mk $'Draft the onboarding checklist\n\nCover install, first project and the board.' --status todo --priority high --tags docs,ux)
t_doing=$(mk "Wire the export button to the API" --status in_progress --priority medium --tags api)
t_done=$(mk "Fix the flaky clock test" --status done --priority low)
t_back=$(mk "Sketch the settings layout" --status backlog --priority low --tags ux)
t_sub=$(mk "Write the checklist's first section" --parent "$t_todo" --status todo)
naru_dev task block "$t_back" --by "$t_todo" >/dev/null
echo "ok: seeded project $project; window ${WW}x${WH} @${DPR}x"

# --- Drivers -------------------------------------------------------------------
S=$(khora launch --window-size "${WW}x${WH}" -f json | jq -r '.session_id // .id // empty')
[ -n "$S" ] || fail "khora launch gave no session"
khora set-viewport "$S" "${WW}x${WH}" "$DPR" >/dev/null

loki tree "$W" --depth 1 -f json >/dev/null   # the throwaway query
sleep 1
element() { loki find "$W" --id "$1" -f json | jq -c '.[0] // empty'; }
has_element() { [ -n "$(element "$1")" ]; }
no_element() { ! has_element "$1"; }
# click <ax id>: waits up to 5 s for the element, then clicks it.
click() {
  for _ in $(seq 20); do
    if has_element "$1"; then
      loki click-element "$W" --id "$1" >/dev/null && return 0
    fi
    sleep 0.25
  done
  fail "no element $1"
}
# wait_for <what> <command...>: polls for 5 s.
wait_for() {
  local what=$1; shift
  for _ in $(seq 20); do "$@" && return 0; sleep 0.25; done
  fail "$what (not within 5 s)"
}
label() { element "$1" | jq -r '.title // empty'; }
# edge <ax id> <x|y>: the element's left or top edge, in points.
edge() { element "$1" | jq -r --arg k "$2" '.frame[$k] | floor'; }
web() { khora navigate "$S" "$SERVE/#$1" >/dev/null; }
reload_web() { khora navigate "$S" about:blank >/dev/null; khora navigate --no-cache "$S" "$SERVE/#/" >/dev/null; sleep 2; }

dir=""
shots=0
# snap <shot>: the native window and the web viewport, after $SETTLE.
snap() {
  sleep "$SETTLE"
  loki screenshot --window "$W" -o "$dir/$1-native.png" >/dev/null
  khora screenshot "$S" --viewport -o "$dir/$1-web.png" >/dev/null
  [ -s "$dir/$1-native.png" ] && [ -s "$dir/$1-web.png" ] || fail "shot $1 is missing an image"
  shots=$((shots + 1))
  echo "ok: $dir/$1-{native,web}.png"
}
board() { click "nav-project-$project"; click project-tab-board; }

# --- Dark: the three pairs, and what the polish must keep ----------------------
naru_dev theme use dark >/dev/null
dir="$OUT/dark"
rm -rf "${dir:?}"
mkdir -p "$dir"
reload_web
sleep 1   # the app re-reads the theme on its next Changes

board
for s in backlog todo in_progress done; do
  wait_for "column board-column-$s" has_element "board-column-$s"
done
for t in "$t_todo" "$t_doing" "$t_done" "$t_back" "$t_sub"; do
  wait_for "card task-card-$t" has_element "task-card-$t"
done
echo "ok: four columns and five cards"
# The subtask's card is below its parent's and starts further right.
[ "$(edge "task-card-$t_sub" y)" -gt "$(edge "task-card-$t_todo" y)" ] \
  || fail "the subtask's card is not below its parent's"
[ "$(edge "task-card-$t_sub" x)" -gt "$(edge "task-card-$t_todo" x)" ] \
  || fail "the subtask's card is not indented under its parent's"
echo "ok: the subtask's card sits indented under its parent's"
web "/projects/$project"
snap board

click "task-card-$t_todo"
wait_for "the task panel" has_element task-panel
[ "$(label task-panel-close)" = Close ] || fail "task-panel-close reads '$(label task-panel-close)', want Close"
[ "$(label task-panel-status)" = todo ] || fail "task-panel-status reads '$(label task-panel-status)', want todo"
for id in task-description task-description-save task-status-todo task-priority-high task-tags task-tags-save; do
  has_element "$id" || fail "the task panel has no $id"
done
web "/projects/$project/tasks/$t_todo"
snap board--task-panel
click task-panel-close
wait_for "the task panel to close" no_element task-panel
echo "ok: the task panel opens with its ids and closes"

click project-add-task
wait_for "the create-task form" has_element create-task
[ "$(label create-task-close)" = Close ] || fail "create-task-close reads '$(label create-task-close)', want Close"
for id in create-task-description create-task-priority-medium create-task-tags create-task-submit create-task-submit-todo; do
  has_element "$id" || fail "the create-task form has no $id"
done
web "/projects/$project/create-task"
snap board--create-task
click create-task-close
wait_for "the create-task form to close" no_element create-task
echo "ok: the create-task form opens with its ids and closes"

# --- Light spot-check ----------------------------------------------------------
naru_dev theme use light >/dev/null
dir="$OUT/light"
rm -rf "${dir:?}"
mkdir -p "$dir"
reload_web
sleep 1
board
web "/projects/$project"
snap board

echo "desktop-polish-board-live: PASS ($shots pairs in $OUT)"
