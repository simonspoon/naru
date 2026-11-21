#!/usr/bin/env bash
# Live check of the native desktop app's Terminal panes (naru task 2937,
# docs/desktop.md, "Terminal (phase 9)", Panes). macOS only, needs loki, jq,
# osascript and a display. Expects the app already running via
# scripts/dev-desktop.sh (the dev env, ~/.naru-dev); pass NARU_DESKTOP_PID
# when more than one naru-desktop runs. Runs in parallel with other worktrees'
# runs: own NARU_DEV_DIR/NARU_DEV_PORT, input serialized by
# desktop-live-lib.sh. Never the real install.
#
# Creates a throwaway dev project whose folder is a short temp dir and opens
# its Terminal tab, then asserts:
#   - one pane to start: one `terminal-grid`, one more shell process under the
#     app (`pgrep -P`), `terminal-pane-count` reading `1 pane`;
#   - `terminal-pane-split-right-0` makes two `terminal-grid` elements, one more
#     shell process, and the count reads `2 panes`;
#   - in the second pane (it has the keyboard), `export NARUX=<script pid>`,
#     then the project's Board tab and back to its Terminal tab: still two
#     grids and the same shell count (nothing was killed or restarted), and
#     `echo GOT-$NARUX-END` prints `GOT-<script pid>-END` in a grid, which only
#     the shell that ran the export can do;
#   - `terminal-pane-close-1` leaves one grid, one fewer shell process and the
#     count `1 pane`.
# The project and the temp dir are deleted on exit. Every naru command carries
# the dev NARU_HOME/NARU_DB.
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-terminal-panes-live: skipped (macOS only)"; exit 0; fi
fail() { echo "FAIL: $*" >&2; exit 1; }

. "$(dirname "$0")/desktop-live-lib.sh"
naru_dev() { NARU_HOME="$DEV" NARU_DB="$DEV/naru.db" naru "$@"; }
PID=$(desktop_pid) || fail "naru-desktop is not running from $ROOT (scripts/dev-desktop.sh); or set NARU_DESKTOP_PID"
desktop_place "$PID"
W=$(loki windows --title Naru --pid "$PID" -f json | jq -r '.[0].window_id // empty')
[ -n "$W" ] || fail "no window titled Naru for pid $PID"

# A short path, so a prompt never wraps in a narrow grid.
tmp=$(mktemp -d /tmp/naru-panes.XXXXXX)
project=""
cleanup() {
  [ -n "$project" ] && naru_dev project delete "$project" >/dev/null 2>&1
  rm -rf "${tmp:?}"
  true
}
trap cleanup EXIT

folder="$tmp/proj"
mkdir -p "$folder"

name="desktop-terminal-panes-live $$"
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
# label <ax id>: the first matching element's title (its aria label).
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
# line <text>: types a command line and Return.
line() { typ "$1"; key return; }

# Every pane shares the id `terminal-grid`; the grids are read by position.
grids() { loki find "$W" --id terminal-grid -f json | jq length; }
grids_are() { [ "$(grids)" = "$1" ]; }
# Every grid's visible text, one after another.
all_text() { loki find "$W" --id terminal-grid -f json | jq -r '.[].title // empty'; }
any_grid_has() { all_text | grep -Eq -- "$1"; }

# The shells under the app (by the login shell's own name).
shell_name=$(basename "${SHELL:-/bin/sh}")
shells() { (pgrep -P "$PID" -x "$shell_name" 2>/dev/null || true) | wc -l | tr -d ' '; }
shells_are() { [ "$(shells)" = "$1" ]; }
screen_gone() { ! has_element terminal-screen; }

before=$(shells)
click "nav-project-$project"
wait_for 5 "screen-title to read the project's name" label_is screen-title "$name"
click project-tab-terminal
wait_for 5 "project-tab-terminal to read selected" label_is project-tab-terminal "Terminal (selected)"
wait_for 5 "the first terminal-grid" grids_are 1
wait_for 5 "the shell to start" shells_are $((before + 1))
wait_for 5 "the count to read 1 pane" label_is terminal-pane-count "1 pane"
echo "ok: the Terminal tab opens one pane and one shell"

# Split right: a second grid and a second shell.
click terminal-pane-split-right-0
wait_for 5 "two terminal-grid elements" grids_are 2
wait_for 5 "the second shell to start" shells_are $((before + 2))
wait_for 5 "the count to read 2 panes" label_is terminal-pane-count "2 panes"
echo "ok: split right made 2 grids and 2 shells"

# The new pane has the keyboard; a click on it makes sure.
click terminal-pane-1
sleep 1
marker="$$"
line "export NARUX=$marker"
line 'echo SET-$NARUX-END'
wait_for 3 "the export's echo in a grid" any_grid_has "^SET-$marker-END\$"
echo "ok: NARUX=$marker is set in a pane's shell"

# Away to the board and back: the same panes, the same shells.
click project-tab-board
wait_for 5 "the Terminal screen to leave" screen_gone
click project-tab-terminal
wait_for 5 "project-tab-terminal to read selected" label_is project-tab-terminal "Terminal (selected)"
wait_for 5 "two grids again" grids_are 2
shells_are $((before + 2)) || fail "the shell count changed across the trip: $(shells), was $((before + 2))"
sleep 1
line 'echo GOT-$NARUX-END'
wait_for 3 "the variable to survive the trip" any_grid_has "^GOT-$marker-END\$"
echo "ok: both shells survived a trip to the Board tab (GOT-$marker-END)"

# Close the second pane: one grid, one shell fewer.
click terminal-pane-close-1
wait_for 5 "one terminal-grid" grids_are 1
wait_for 5 "the closed shell to be gone" shells_are $((before + 1))
wait_for 5 "the count to read 1 pane" label_is terminal-pane-count "1 pane"
echo "ok: close left 1 grid and 1 shell"
echo "desktop-terminal-panes-live: PASS"
