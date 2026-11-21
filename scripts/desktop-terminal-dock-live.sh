#!/usr/bin/env bash
# Live check of the native desktop app's docked terminal panel, mouse
# reporting and agent-session attach (naru task 2968, docs/desktop.md,
# "Terminal (phase 9)"). macOS only, needs loki, jq, osascript and a display.
# Expects the app already running via scripts/dev-desktop.sh (the dev env,
# ~/.naru-dev) at 1440x900 (desktop_place sizes the window), with a stub
# `claude` in its environment:
#
#   scripts/desktop-terminal-dock-live.sh --stub /tmp/naru-claude-stub
#   NARU_CLAUDE_BIN=/tmp/naru-claude-stub scripts/dev-desktop.sh
#   NARU_LIVE_CLAUDE_STUB=/tmp/naru-claude-stub scripts/desktop-terminal-dock-live.sh
#
# `--stub <path>` writes the stub and exits: `agents --json` answers one
# background session (id NARU_LIVE_AGENT_ID, default live123), and
# `attach <id>` prints `ATTACHED <id>` then `exec cat`. The script verifies
# through `ps eww` that the app really runs with NARU_CLAUDE_BIN=<stub>.
# Pass NARU_DESKTOP_PID when more than one naru-desktop runs. Input is
# serialized by desktop-live-lib.sh. Never the real install.
#
# Run from any screen that is not a project's Terminal tab (that tab's header
# carries the same ids as the panel's), then asserts:
#   (a) `nav-terminal` reveals `terminal-panel` and a `terminal-grid` beside the
#       current screen, which stays (`screen-title` is unchanged), and a marker
#       echoed in the grid appears there;
#   (b) mouse reporting: a program turns on SGR mouse mode (`?1000h ?1006h`)
#       and cats; a loki click on the grid prints the report (`^[[<0;x;yM`) the
#       tty echoes; with the mode off nothing is reported;
#   (c) attach: `terminal-attach` lists `terminal-attach-<id>`; choosing it
#       opens `terminal-pane-1` labelled `agent <id> (focused)` whose grid shows
#       `ATTACHED <id>`; `terminal-pane-close-1` leaves one grid.
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-terminal-dock-live: skipped (macOS only)"; exit 0; fi
fail() { echo "FAIL: $*" >&2; exit 1; }

AGENT="${NARU_LIVE_AGENT_ID:-live123}"
if [ "${1:-}" = "--stub" ]; then
  [ -n "${2:-}" ] || fail "usage: $0 --stub <path>"
  cat >"$2" <<STUB
#!/bin/sh
if [ "\$1" = agents ]; then
  printf '[{"pid":1,"id":"$AGENT","cwd":"/tmp","kind":"background","startedAt":0,"sessionId":"live-stub","name":"live stub"}]'
  exit 0
fi
if [ "\$1" = attach ]; then
  echo "ATTACHED \$2"
  exec cat
fi
exit 1
STUB
  chmod +x "$2"
  echo "wrote $2"
  exit 0
fi

. "$(dirname "$0")/desktop-live-lib.sh"
STUB="${NARU_LIVE_CLAUDE_STUB:-}"
[ -n "$STUB" ] && [ -x "$STUB" ] || fail "set NARU_LIVE_CLAUDE_STUB to the stub the app runs with (see --stub)"
PID=$(desktop_pid) || fail "naru-desktop is not running from $ROOT (scripts/dev-desktop.sh); or set NARU_DESKTOP_PID"
app_stub=$(ps eww -o command= -p "$PID" | tr ' ' '\n' | sed -n 's/^NARU_CLAUDE_BIN=//p' | head -1)
[ "$app_stub" = "$STUB" ] || fail "the app (pid $PID) runs with NARU_CLAUDE_BIN=${app_stub:-unset}, not $STUB"
desktop_place "$PID"
W=$(loki windows --title Naru --pid "$PID" -f json | jq -r '.[0].window_id // empty')
[ -n "$W" ] || fail "no window titled Naru for pid $PID"

has_element() { [ -n "$(loki find "$W" --id "$1" -f json | jq -r '.[0].identifier // empty')" ]; }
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
line() { typ "$1"; key return; }
grids() { loki find "$W" --id terminal-grid -f json | jq length; }
grids_are() { [ "$(grids)" = "$1" ]; }
all_text() { loki find "$W" --id terminal-grid -f json | jq -r '.[].title // empty'; }
any_grid_has() { all_text | grep -Eq -- "$1"; }
grid_frame() { loki find "$W" --id terminal-grid -f json | jq -r '.[0].frame | "\(.x) \(.y) \(.width) \(.height)"'; }

[ "$(loki find "$W" --id terminal-screen -f json | jq length)" = 0 ] \
  || fail "a project's Terminal tab is on screen (its panes share the panel's ids); start from another screen"
title=$(label screen-title)
[ -n "$title" ] || fail "no screen-title to compare"

# (a) The panel beside the screen.
click nav-terminal
wait_for 5 "terminal-panel to show" has_element terminal-panel
wait_for 5 "the panel's one grid" grids_are 1
label_is screen-title "$title" || fail "the screen changed: '$(label screen-title)', was '$title'"
sleep 1
marker="$$"
line "echo DOCK-$marker-END"
wait_for 3 "the marker in the panel's grid" any_grid_has "^DOCK-$marker-END\$"
echo "ok: nav-terminal revealed the panel beside '$title' and its shell answers"

# (b) Mouse reporting.
line 'echo COLS-$(tput cols)-X'
wait_for 3 "the column count" any_grid_has '^COLS-[0-9]+-X$'
line 'printf "\033[?1000h\033[?1006h"; echo ARMED-'"$marker"'; cat'
wait_for 3 "the armed line" any_grid_has "^ARMED-$marker\$"
row=$(all_text | grep -nE "^ARMED-$marker\$" | tail -1 | cut -d: -f1)
row=$((row - 1))
read -r gx gy gw gh < <(grid_frame)
cols=$(all_text | grep -E '^COLS-[0-9]+-X$' | tail -1 | sed -E 's/COLS-([0-9]+)-X/\1/')
px=$(python3 -c "print(int($gx + ($gw / $cols) * 3.5))")
py=$(python3 -c "print(int($gy + 17 * ($row + 0.5)))")
loki click "$px" "$py" --window "$W" >/dev/null
wait_for 3 "the mouse report in the grid" any_grid_has '\^\[\[<0;[0-9]+;[0-9]+M'
echo "ok: a click on the grid reached the program as an SGR report"
key ctrl+c
line 'printf "\033[?1000l\033[?1006l"; echo DISARMED-'"$marker"
wait_for 3 "the mouse mode to turn off" any_grid_has "^DISARMED-$marker\$"

# (c) Attach an agent session.
click terminal-attach
wait_for 8 "the attach row" has_element "terminal-attach-$AGENT"
click "terminal-attach-$AGENT"
wait_for 5 "the agent pane" label_is terminal-pane-1 "agent $AGENT (focused)"
wait_for 5 "ATTACHED in a grid" any_grid_has "^ATTACHED $AGENT\$"
echo "ok: attached agent $AGENT in a pane titled 'agent $AGENT'"
click terminal-pane-close-1
wait_for 5 "one terminal-grid" grids_are 1
echo "ok: closing the agent pane left the shell"
echo "desktop-terminal-dock-live: PASS"
