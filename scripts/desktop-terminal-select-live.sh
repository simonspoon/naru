#!/usr/bin/env bash
# Live check of the native desktop app's Terminal selection, clipboard and
# scrollback (naru task 2936, docs/desktop.md, "Terminal (phase 9)"). macOS
# only, needs loki, jq, pbcopy/pbpaste and a display. Expects the app already
# running via scripts/dev-desktop.sh (the dev env, ~/.naru-dev); pass
# NARU_DESKTOP_PID when more than one naru-desktop runs. Runs in parallel with
# other worktrees' runs: own NARU_DEV_DIR/NARU_DEV_PORT, input serialized by
# desktop-live-lib.sh. Never the real install.
#
# Creates a throwaway dev project, opens its Terminal tab, then asserts:
#   - `seq 1 500`, then a real wheel turned upward over the grid: the line
#     `1` is in the grid's text (`terminal-grid`'s title is the visible text);
#     typing then brings the newest output back (`SEQ-END` visible again);
#   - `echo PASTE-<pid>` put on the clipboard with pbcopy, Cmd-V and Return:
#     the output `PASTE-<pid>` is in the grid;
#   - a double click on a word the shell printed, then Cmd-C: `pbpaste` is
#     exactly that word.
# The clipboard is the person's: its text is saved first and put back on
# exit. The project is deleted on exit. Every naru command carries the dev
# NARU_HOME/NARU_DB.
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-terminal-select-live: skipped (macOS only)"; exit 0; fi
fail() { echo "FAIL: $*" >&2; exit 1; }

. "$(dirname "$0")/desktop-live-lib.sh"
naru_dev() { NARU_HOME="$DEV" NARU_DB="$DEV/naru.db" naru "$@"; }
PID=$(desktop_pid) || fail "naru-desktop is not running from $ROOT (scripts/dev-desktop.sh); or set NARU_DESKTOP_PID"
desktop_place "$PID"
W=$(loki windows --title Naru --pid "$PID" -f json | jq -r '.[0].window_id // empty')
[ -n "$W" ] || fail "no window titled Naru for pid $PID"

tmp=$(mktemp -d /tmp/naru-tsel.XXXXXX)
saved_clip="$tmp/clipboard"
pbpaste > "$saved_clip" 2>/dev/null || true
project=""
cleanup() {
  [ -n "$project" ] && naru_dev project delete "$project" >/dev/null 2>&1
  # Only text can be put back; an empty save (an image, files) is not written.
  [ -s "$saved_clip" ] && pbcopy < "$saved_clip" 2>/dev/null
  rm -rf "${tmp:?}"
  true
}
trap cleanup EXIT

folder="$tmp/proj"
mkdir -p "$folder"
name="desktop-terminal-select-live $$"
project=$(naru_dev project create "$name" --no-git --path "$folder" | jq -r '.id')
[ -n "$project" ] || fail "could not create the throwaway project"
echo "ok: created project $project over $folder"

loki tree "$W" --depth 1 -f json >/dev/null   # the throwaway query
sleep 1

has_element() { [ -n "$(loki find "$W" --id "$1" -f json | jq -r '.[0].identifier // empty')" ]; }
# The docked Terminal panel's panes share these ids (loki cannot scope a
# query), so its grid would be counted or read here: close its tab first.
has_element terminal-panel && fail "the docked Terminal panel is open; close its tab first"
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
grid_lacks() { ! grid_has "$1"; }
line() { typ "$1"; key return; }
# The grid's frame on screen: x y width height.
grid_frame() { loki find "$W" --id terminal-grid -f json | jq -r '.[0].frame | "\(.x) \(.y) \(.width) \(.height)"'; }

click "nav-project-$project"
wait_for 5 "screen-title to read the project's name" label_is screen-title "$name"
click project-tab-terminal
wait_for 5 "project-tab-terminal to read selected" label_is project-tab-terminal "Terminal (selected)"
wait_for 5 "terminal-grid to show" has_element terminal-grid
click terminal-grid
sleep 1

# Scrollback: 500 lines, then the wheel upward.
line "seq 1 500; echo SEQ-END"
wait_for 5 "seq's output" grid_has '^SEQ-END$'
grid_lacks '^1$' || fail "line 1 is visible before any scroll"
read -r gx gy gw gh < <(grid_frame)
cx=$(python3 -c "print(int($gx + $gw / 2))")
cy=$(python3 -c "print(int($gy + $gh / 2))")
for _ in $(seq 40); do
  grid_has '^1$' && break
  loki wheel "$cx" "$cy" 0,-3000 --window "$W" >/dev/null
  sleep 0.2
done
wait_for 2 "line 1 after scrolling up" grid_has '^1$'
grid_lacks '^SEQ-END$' || fail "the newest output is still visible at the top of the scrollback"
echo "ok: the wheel scrolled back to line 1"
# Typing returns to the newest output.
typ " "
wait_for 2 "the newest output after typing" grid_has '^SEQ-END$'
key backspace
echo "ok: typing scrolled back to the bottom"

# Paste: the clipboard into the shell (the clipboard is global: held lock).
ui_lock_hold
printf 'echo PASTE-%s' "$$" | pbcopy
key cmd+v
ui_lock_release
key return
wait_for 3 "the pasted command's output" grid_has "^PASTE-$$\$"
echo "ok: Cmd-V pasted 'echo PASTE-$$' and the shell ran it"

# Copy: a double-clicked word, then Cmd-C.
word="COPYWORD-$$-z"
line "clear; echo $word tail"
wait_for 3 "the word in the grid" grid_has "^$word tail\$"
row=$(label terminal-grid | grep -nE "^$word tail\$" | tail -1 | cut -d: -f1)
row=$((row - 1))
read -r gx gy gw gh < <(grid_frame)
# Line height 17 pt (terminal/mod.rs LINE_HEIGHT); column 3 of the word, the
# cell width read off the grid's width and the shell's column count.
line 'echo COLS-$(tput cols)-X'
wait_for 2 "tput cols" grid_has '^COLS-[0-9]+-X$'
cols=$(label terminal-grid | grep -E '^COLS-[0-9]+-X$' | tail -1 | sed -E 's/COLS-([0-9]+)-X/\1/')
px=$(python3 -c "print(int($gx + ($gw / $cols) * 3.5))")
py=$(python3 -c "print(int($gy + 17 * ($row + 0.5)))")
# Held from here to pbpaste: the clipboard, and no other run's click between
# the two presses.
ui_lock_hold
printf 'not-the-word' | pbcopy
# A plain click first: the app may not be frontmost, and a press that only
# activates the window must not be half of the double click.
loki click "$px" "$py" --window "$W" >/dev/null
sleep 0.6
loki click "$px" "$py" --double --window "$W" >/dev/null
sleep 0.5
key cmd+c
sleep 0.5
got=$(pbpaste)
ui_lock_release
[ "$got" = "$word" ] || fail "pbpaste after a double click and Cmd-C is '$got', want '$word'"
echo "ok: a double click and Cmd-C copied '$word'"
echo "desktop-terminal-select-live: PASS"
