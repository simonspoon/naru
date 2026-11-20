#!/usr/bin/env bash
# Live check of the native desktop app's Library screen (naru task 2911,
# docs/desktop.md). macOS only, needs loki, jq and curl and a display. Expects
# the app already running via scripts/dev-desktop.sh (the dev env,
# ~/.naru-dev) and the dev serve on :7771 (scripts/dev-env.sh), which owns the
# script runs. Runs in parallel with other worktrees' runs: own
# NARU_DEV_DIR/NARU_DEV_PORT, input serialized by desktop-live-lib.sh. Never
# the real install: it refuses port 7777, and the app and every naru command
# here carry the dev NARU_HOME/NARU_DB.
#
# Asserts:
#   - nav-library opens the Library; the first tab reads "(selected)";
#   - an agent made in the app (+ new item, name, body, create) is in `naru
#     library list` within 3 s with that body, and its row is on screen;
#   - an edit in the app (edit, replace the body, save) lands in `naru library
#     show`;
#   - `naru library update --name` shows in the row's name within 2 s;
#   - Scripts tab: a script made in the app (name, body `echo hello $1`, one
#     argument `who` default `world`) is in `naru script list` with that
#     argument; its run form's RUN starts a run on dev serve, the app opens
#     `library/scripts/runs/<id>`, the output line reads `hello world`, the
#     state reads `finished`, and dev serve's own record of the run says
#     finished with exit 0;
#   - the library item and the script are deleted from the CLI on exit.
# Not driven here: sync and an agent's model (both write under the real
# $HOME/.claude, as the web page does), history/restore, fork, delete's
# confirmation (all headless-tested in crates/naru-desktop/tests/library.rs).
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-library-live: skipped (macOS only)"; exit 0; fi
fail() { echo "FAIL: $*" >&2; exit 1; }

. "$(dirname "$0")/desktop-live-lib.sh"
SERVE="${NARU_DEV_SERVE_URL:-http://127.0.0.1:$PORT}"
case "$SERVE" in *:7777|*:7777/*) fail "refusing the real install's serve ($SERVE)" ;; esac
naru_dev() { NARU_HOME="$DEV" NARU_DB="$DEV/naru.db" naru "$@"; }
PID=$(desktop_pid) || fail "naru-desktop is not running from $ROOT (scripts/dev-desktop.sh); or set NARU_DESKTOP_PID"
desktop_place "$PID"
W=$(loki windows --title Naru --pid "$PID" -f json | jq -r '.[0].window_id // empty')
[ -n "$W" ] || fail "no window titled Naru for pid $PID"
curl -fsS "$SERVE/api/live" >/dev/null 2>&1 || fail "no dev serve at $SERVE (scripts/dev-env.sh)"

item="" script=""
cleanup() {
  [ -n "$item" ] && naru_dev library delete "$item" >/dev/null 2>&1
  [ -n "$script" ] && naru_dev script delete "$script" >/dev/null 2>&1
  true
}
trap cleanup EXIT

loki tree "$W" --depth 1 -f json >/dev/null   # the throwaway query
sleep 1

has_element() { [ -n "$(loki find "$W" --id "$1" -f json | jq -r '.[0].identifier // empty')" ]; }
# reveal <ax id>: wheel-scrolls the Library pane until the element's centre sits inside
# the window (an offscreen element "clicks" without effect), as
# desktop-prefs-live.sh does for Settings.
reveal() {
  local id=$1 y wx wy wh dy
  case "$id" in library-tab-*) return 0 ;; library-*|scripts-*) ;; *) return 0 ;; esac
  for _ in $(seq 40); do
    y=$(loki find "$W" --id "$id" -f json | jq -r '.[0].frame | (.y + .height / 2) | floor')
    read -r wx wy wh < <(loki windows --title Naru --pid "$PID" -f json | jq -r '.[0].frame | "\(.x|floor) \(.y|floor) \(.height|floor)"')
    if [ "$y" -lt $((wy + 175)) ]; then dy=-250
    elif [ "$y" -gt $((wy + wh - 100)) ]; then dy=250
    else return 0; fi
    loki wheel --window "$W" $((wx + 700)) $((wy + 400)) "0,$dy" >/dev/null
    sleep 0.15
  done
  return 0
}
# click <ax id>: waits up to 5 s for the element, then clicks it.
click() {
  for _ in 1 2 3 4 5 6 7 8 9 10; do
    if has_element "$1"; then
      reveal "$1"
      loki click-element "$W" --id "$1" >/dev/null && return 0
    fi
    sleep 0.5
  done
  fail "no element $1"
}
type_into() { click "$1"; loki type --window "$W" "$2" >/dev/null; }
label() { loki find "$W" --id "$1" -f json | jq -r '.[0].title // empty'; }
wait_for() {
  local secs=$1 what=$2; shift 2
  local n=$((secs * 4))
  for _ in $(seq "$n"); do
    "$@" && return 0
    sleep 0.25
  done
  fail "$what (not within ${secs} s)"
}
label_is() { [ "$(label "$1")" = "$2" ]; }
item_field_is() { [ "$(naru_dev library show "$item" | jq -r ".$1")" = "$2" ]; }
item_id() {
  naru_dev library list | jq -r --arg n "$1" '[.[] | select(.name == $n and .id != null)][0].id // empty'
}
script_id() {
  naru_dev script list | jq -r --arg n "$1" '[.[] | select(.name == $n)][0].id // empty'
}

# --- the Claude Code tab ------------------------------------------------------
click nav-library
wait_for 5 "the Claude Code tab to read selected" label_is library-tab-claude-code "Claude Code (selected)"
echo "ok: nav-library opened the Library on the Claude Code tab"

# An agent sorts by name inside its group, and "aaa-" puts it at the top of the
# first group, on screen without scrolling.
name="aaa-desktop-library-live-$$"
click library-new
wait_for 5 "the form" has_element library-form
type_into library-name "$name"
type_into library-body "made in the app"
click library-save
item_exists() { [ -n "$(item_id "$1")" ]; }
script_exists() { [ -n "$(script_id "$1")" ]; }
wait_for 3 "naru library list to hold the agent" item_exists "$name"
item=$(item_id "$name")
item_field_is body "made in the app" || fail "the created item has the wrong body"
item_field_is kind agent || fail "the created item is not an agent"
wait_for 5 "the item's row" has_element "library-item-$item"
echo "ok: the app created agent $item ($name), in naru library list"

click "library-item-$item-edit"
wait_for 5 "the edit form" has_element library-form
click library-body
loki key --window "$W" cmd+a >/dev/null
loki type --window "$W" "edited in the app" >/dev/null
click library-save
wait_for 3 "naru library show to read the edit" item_field_is body "edited in the app"
echo "ok: an edit in the app reached the db"

renamed="$name-renamed"
naru_dev library update "$item" --name "$renamed" >/dev/null
wait_for 2 "the row's name to follow naru library update" label_is "library-item-$item-name" "$renamed"
echo "ok: naru library update --name showed in the app"

# --- the Scripts tab ----------------------------------------------------------
click library-tab-scripts
wait_for 5 "the Scripts tab to read selected" label_is library-tab-scripts "Scripts (selected)"
sname="aaa-desktop-library-live-script-$$"
click scripts-new
wait_for 5 "the script form" has_element scripts-form
type_into scripts-name "$sname"
type_into scripts-body 'echo hello $1'
click scripts-arg-add
type_into scripts-arg-0-name who
type_into scripts-arg-0-default world
click scripts-save
wait_for 3 "naru script list to hold the script" script_exists "$sname"
script=$(script_id "$sname")
arg=$(naru_dev script show "$script" | jq -r '.args[0] | "\(.name) \(.default)"')
[ "$arg" = "who world" ] || fail "the script's argument is '$arg', not 'who world'"
echo "ok: the app created script $script with its argument"

wait_for 5 "the script's row" has_element "scripts-item-$script-run"
click "scripts-item-$script-run"
wait_for 5 "the run form" has_element scripts-run-start
click scripts-run-start
wait_for 15 "the output line" label_is scripts-run-line-0 "hello world"
wait_for 10 "the run to read finished" label_is scripts-run-state finished
run=$(curl -fsS "$SERVE/api/script-runs?script=$script" | jq -r '.[0] | "\(.status) \(.exit_code)"')
[ "$run" = "finished 0" ] || fail "dev serve records the run as '$run', not 'finished 0'"
echo "ok: the run went through dev serve; the app streamed 'hello world' and read it finished"
echo "desktop-library-live: PASS"
