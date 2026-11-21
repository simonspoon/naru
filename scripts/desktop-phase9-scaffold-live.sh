#!/usr/bin/env bash
# Live check of the native desktop app's phase-9 scaffold (naru task 2918,
# docs/desktop.md). macOS only, needs loki and jq and a display. Expects the
# app already running via scripts/dev-desktop.sh (the dev env, ~/.naru-dev).
# The screens need nothing from serve. Runs in parallel with other worktrees'
# runs: own NARU_DEV_DIR/NARU_DEV_PORT, input serialized by
# desktop-live-lib.sh. Never the real install.
#
# Seeds a throwaway project, then asserts:
#   - the project tab row is the web's PANE_TABS order (dashboard, board,
#     workflows, git, files, artifacts, terminal, settings), in reading order
#     (the row wraps on a narrow window);
#   - `project-tab-git` / `-files` / `-terminal` each read "(selected)" when
#     clicked and show `git-screen` / `files-screen` / `terminal-screen`, and
#     only that one;
#   - the global nav's `nav-terminal` sits right after `nav-inbox` and opens
#     the docked terminal panel (`terminal-panel`) beside the open screen, which
#     stays (task 2968: `terminal` is a verb, not a screen).
# The project is deleted on exit. Every naru command carries the dev
# NARU_HOME/NARU_DB.
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-phase9-scaffold-live: skipped (macOS only)"; exit 0; fi
fail() { echo "FAIL: $*" >&2; exit 1; }

. "$(dirname "$0")/desktop-live-lib.sh"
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

name="desktop-phase9-scaffold-live $$"
project=$(naru_dev project create "$name" --no-git | jq -r '.id')
[ -n "$project" ] || fail "could not create the throwaway project"
echo "ok: seeded project $project"

loki tree "$W" --depth 1 -f json >/dev/null   # the throwaway query
sleep 1

has_element() { [ -n "$(loki find "$W" --id "$1" -f json | jq -r '.[0].identifier // empty')" ]; }
lacks_element() { ! has_element "$1"; }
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

click "nav-project-$project"
wait_for 5 "screen-title to read the project's name" label_is screen-title "$name"
wait_for 5 "the tab row" has_element project-tab-terminal

want="dashboard board workflows git files artifacts terminal settings"
got=$(loki find "$W" --label 'project-tab-' -f json \
  | jq -r '[.[] | select((.identifier // "") | test("^project-tab-[a-z]+$"))] | sort_by([.frame.y, .frame.x]) | [.[].identifier | ltrimstr("project-tab-")] | join(" ")')
[ "$got" = "$want" ] || fail "tab row is '$got', want '$want'"
echo "ok: the tab row is in the web's order: $got"

screens="git-screen files-screen terminal-screen"
for tab in git files terminal; do
  click "project-tab-$tab"
  label_text=$(tr '[:lower:]' '[:upper:]' <<<"${tab:0:1}")${tab:1}
  wait_for 5 "project-tab-$tab to read selected" label_is "project-tab-$tab" "$label_text (selected)"
  wait_for 5 "$tab-screen to show" has_element "$tab-screen"
  for other in $screens; do
    [ "$other" = "$tab-screen" ] && continue
    has_element "$other" && fail "$other shows on the $tab tab"
  done
  echo "ok: project-tab-$tab shows $tab-screen"
done

# The global nav: Terminal sits right after Inbox and opens the screen.
order=$(loki find "$W" --label 'nav-' -f json \
  | jq -r '[.[] | select((.identifier // "") | test("^nav-(inbox|terminal|kb)$"))] | sort_by(.frame.y) | [.[].identifier] | join(" ")')
[ "$order" = "nav-inbox nav-terminal nav-kb" ] || fail "nav order is '$order', want 'nav-inbox nav-terminal nav-kb'"
click project-tab-files
wait_for 5 "files-screen to show" has_element files-screen
title=$(label screen-title)
click nav-terminal
wait_for 5 "terminal-panel to show" has_element terminal-panel
wait_for 3 "files-screen still there (the AX tree rebuilds after the panel lands)" has_element files-screen
label_is screen-title "$title" || fail "screen-title changed to '$(label screen-title)', was '$title'"
has_element project-tab-terminal || fail "the project tab row left"
echo "ok: nav-terminal reveals the panel beside the screen"
echo "desktop-phase9-scaffold-live: PASS"
