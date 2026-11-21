#!/usr/bin/env bash
# Live check of the native desktop app's Terminal (naru task 2935,
# docs/desktop.md, "Terminal (phase 9)"). macOS only, needs loki, jq,
# osascript and a display. Expects the app already running via
# scripts/dev-desktop.sh (the dev env, ~/.naru-dev); pass NARU_DESKTOP_PID
# when more than one naru-desktop runs. Runs in parallel with other worktrees'
# runs: own NARU_DEV_DIR/NARU_DEV_PORT, input serialized by
# desktop-live-lib.sh. Never the real install.
#
# Creates a throwaway dev project whose folder is a short temp dir, opens its
# Terminal tab, clicks the grid (`terminal-grid`, whose title is the visible
# text), then asserts:
#   - the shell started: one more shell process under the app (`pgrep -P`);
#   - `echo NARU-TERM-<pid>-$((20+22))` + Return shows `NARU-TERM-<pid>-42`
#     (the output, not just the echoed command) in the grid within 2 s;
#   - `pwd -P` prints the project's local_path (symlinks resolved);
#   - resizing the window changes what `tput cols` prints (the shell heard
#     the new size), narrower after a shrink;
#   - `exit` shows the `terminal-closed` banner and the shell process is gone;
#     `terminal-reconnect` starts a fresh shell that answers an echo.
# The project and the temp dir are deleted on exit. Every naru command carries
# the dev NARU_HOME/NARU_DB.
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-terminal-live: skipped (macOS only)"; exit 0; fi
fail() { echo "FAIL: $*" >&2; exit 1; }

. "$(dirname "$0")/desktop-live-lib.sh"
naru_dev() { NARU_HOME="$DEV" NARU_DB="$DEV/naru.db" naru "$@"; }
PID=$(desktop_pid) || fail "naru-desktop is not running from $ROOT (scripts/dev-desktop.sh); or set NARU_DESKTOP_PID"
desktop_place "$PID"
W=$(loki windows --title Naru --pid "$PID" -f json | jq -r '.[0].window_id // empty')
[ -n "$W" ] || fail "no window titled Naru for pid $PID"

# A short path, so `pwd` never wraps in a narrow grid.
tmp=$(mktemp -d /tmp/naru-term.XXXXXX)
project=""
start_size=""
cleanup() {
  [ -n "$project" ] && naru_dev project delete "$project" >/dev/null 2>&1
  # Put the window back as it was.
  [ -n "$start_size" ] && set_size "$start_size" >/dev/null 2>&1
  rm -rf "${tmp:?}"
  true
}
trap cleanup EXIT

folder="$tmp/proj"
mkdir -p "$folder"
want_pwd=$(cd "$folder" && pwd -P)

name="desktop-terminal-live $$"
project=$(naru_dev project create "$name" --no-git --path "$folder" | jq -r '.id')
[ -n "$project" ] || fail "could not create the throwaway project"
echo "ok: created project $project over $folder"

loki tree "$W" --depth 1 -f json >/dev/null   # the throwaway query
sleep 1

has_element() { [ -n "$(loki find "$W" --id "$1" -f json | jq -r '.[0].identifier // empty')" ]; }
# The docked Terminal panel's panes share these ids (loki cannot scope a
# query), so its grid would be counted or read here: close its tab first.
has_element terminal-panel && fail "the docked Terminal panel is open; close its tab first"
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
# label <ax id>: the element's title (its aria label).
label() { loki find "$W" --id "$1" -f json | jq -r '.[0].title // empty'; }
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
label_is() { [ "$(label "$1")" = "$2" ]; }
key() { loki key --window "$W" "$1" >/dev/null; }
typ() { loki type --window "$W" "$1" >/dev/null; }
grid_has() { label terminal-grid | grep -Eq -- "$1"; }
# line <text>: types a command line and Return.
line() { typ "$1"; key return; }

# The shells under the app (by the login shell's own name).
shell_name=$(basename "${SHELL:-/bin/sh}")
shells() { (pgrep -P "$PID" -x "$shell_name" 2>/dev/null || true) | wc -l | tr -d ' '; }
more_shells() { [ "$(shells)" -gt "$before" ]; }
no_new_shells() { [ "$(shells)" -le "$before" ]; }
banner_gone() { ! has_element terminal-closed; }
# win_size / set_size: the Naru window's size in points, via System Events
# (loki has no window resize).
win_size() {
  osascript -e "tell application \"System Events\" to tell (first process whose unix id is $PID) to get size of window \"Naru\"" \
    | tr -d ' '
}
set_size() {
  local w=${1%%,*} h=${1##*,}
  osascript -e "tell application \"System Events\" to tell (first process whose unix id is $PID) to set size of window \"Naru\" to {$w, $h}"
}

before=$(shells)
click "nav-project-$project"
wait_for 5 "screen-title to read the project's name" label_is screen-title "$name"
click project-tab-terminal
wait_for 5 "project-tab-terminal to read selected" label_is project-tab-terminal "Terminal (selected)"
wait_for 5 "terminal-grid to show" has_element terminal-grid
wait_for 5 "the shell to start" more_shells
echo "ok: the Terminal tab started a shell"

# The grid has the keyboard when the screen opens; a click makes sure.
click terminal-grid
sleep 1

marker="NARU-TERM-$$"
line "echo $marker-\$((20+22))"
wait_for 2 "the echo's output in the grid" grid_has "^$marker-42\$"
echo "ok: the echo's output ($marker-42) is in terminal-grid"

line "echo PWD:\$(pwd -P):END"
wait_for 2 "pwd in the grid" grid_has "^PWD:$want_pwd:END\$"
echo "ok: the shell's directory is the project's local_path ($want_pwd)"

# The grid's size follows the window, and the shell hears it.
line 'echo COLS1-$(tput cols)-X'
wait_for 2 "the first width" grid_has '^COLS1-[0-9]+-X$'
first=$(label terminal-grid | grep -E '^COLS1-[0-9]+-X$' | tail -1 | sed -E 's/COLS1-([0-9]+)-X/\1/')
start_size=$(win_size)
w=${start_size%%,*}; h=${start_size##*,}
narrow=$((w - 400))
[ "$narrow" -ge 500 ] || narrow=500
set_size "$narrow,$h"
sleep 1
click terminal-grid
line 'echo COLS2-$(tput cols)-X'
wait_for 3 "the second width" grid_has '^COLS2-[0-9]+-X$'
second=$(label terminal-grid | grep -E '^COLS2-[0-9]+-X$' | tail -1 | sed -E 's/COLS2-([0-9]+)-X/\1/')
[ "$second" -lt "$first" ] || fail "tput cols is $second after shrinking the window, was $first"
echo "ok: tput cols followed the window ($first -> $second)"

# A shell that exits shows the banner; reconnect starts a fresh one.
line "exit"
wait_for 5 "the closed banner" has_element terminal-closed
wait_for 5 "the shell to be reaped" no_new_shells
echo "ok: exit shows terminal-closed and the shell process is gone"
click terminal-reconnect
wait_for 5 "the banner to go" banner_gone
wait_for 5 "the fresh shell" more_shells
sleep 1
click terminal-grid
line "echo AGAIN-$marker"
wait_for 2 "the fresh shell's echo" grid_has "^AGAIN-$marker\$"
echo "ok: reconnect started a fresh shell that answers"
echo "desktop-terminal-live: PASS"
