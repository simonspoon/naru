#!/usr/bin/env bash
# Live check of the native desktop app's Git tab "?" keys button (naru task
# 2997, docs/desktop.md, "Git (phase 9)"). macOS only, needs loki, jq, git and
# a display. Expects the app already running via scripts/dev-desktop.sh (the
# dev env, ~/.naru-dev); pass NARU_DESKTOP_PID when several are running.
# Never the real install.
#
# Creates a throwaway dev project over a fresh repo under mktemp (one modified
# file), opens its Git tab, then asserts:
#   - `git-keys-button` reads "Keyboard shortcuts"; a click opens
#     `git-keys-pop` and the button reads "Keyboard shortcuts (expanded)"; a
#     second click closes it;
#   - with focus on the screen (the click left it there) ? opens the sheet
#     and Escape closes it.
# NARU_LIVE_SHOT=<png> saves a screenshot of the open sheet. The project and
# the temp dir are deleted on exit. Every naru command carries the dev
# NARU_HOME/NARU_DB.
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-git-keys-live: skipped (macOS only)"; exit 0; fi
fail() { echo "FAIL: $*" >&2; exit 1; }

. "$(dirname "$0")/desktop-live-lib.sh"
naru_dev() { NARU_HOME="$DEV" NARU_DB="$DEV/naru.db" naru "$@"; }
PID=$(desktop_pid) || fail "naru-desktop is not running from $ROOT (scripts/dev-desktop.sh); or set NARU_DESKTOP_PID"
desktop_place "$PID"
W=$(loki windows --title Naru --pid "$PID" -f json | jq -r '.[0].window_id // empty')
[ -n "$W" ] || fail "no window titled Naru for pid $PID"

tmp=$(mktemp -d)
project=""
cleanup() {
  [ -n "$project" ] && naru_dev project delete "$project" >/dev/null 2>&1
  rm -rf "${tmp:?}"
  true
}
trap cleanup EXIT

repo="$tmp/repo"
g() { git -C "$repo" -c user.name=t -c user.email=t@t -c commit.gpgsign=false "$@"; }
mkdir -p "$repo"
g init -q -b main
printf 'a\n' > "$repo/a.txt"
g add .
g commit -q -m init
printf 'a changed\n' > "$repo/a.txt"

name="desktop-git-keys-live $$"
project=$(naru_dev project create "$name" --no-git --path "$repo" | jq -r '.id')
[ -n "$project" ] || fail "could not create the throwaway project"
echo "ok: created project $project over $repo"

loki tree "$W" --depth 1 -f json >/dev/null   # the throwaway query
sleep 1

exact() { loki find "$W" --id "$1" -f json | jq --arg id "$1" '[.[] | select(.identifier == $id)]'; }
has_element() { [ -n "$(exact "$1" | jq -r '.[0].identifier // empty')" ]; }
click() {
  for _ in 1 2 3 4 5 6 7 8 9 10; do
    if has_element "$1"; then
      loki click-element "$W" --id "$1" >/dev/null && return 0
    fi
    sleep 0.5
  done
  fail "no element $1"
}
label() { exact "$1" | jq -r '.[0].title // empty'; }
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
gone() { ! has_element "$1"; }

wait_for 120 "the project in the nav" has_element "nav-project-$project"
click "nav-project-$project"
wait_for 5 "screen-title to read the project's name" label_is screen-title "$name"
click project-tab-git
wait_for 5 "project-tab-git to read selected" label_is project-tab-git "Git (selected)"
wait_for 5 "the keys button" has_element git-keys-button
label_is git-keys-button "Keyboard shortcuts" || fail "the button reads '$(label git-keys-button)'"
gone git-keys-pop || fail "the sheet is open before any click"

click git-keys-button
wait_for 5 "the sheet to open" has_element git-keys-pop
label_is git-keys-button "Keyboard shortcuts (expanded)" || fail "the open button reads '$(label git-keys-button)'"
[ "$(label git-keys-pop)" = "Git tab keys" ] || fail "the sheet reads '$(label git-keys-pop)'"
if [ -n "${NARU_LIVE_SHOT:-}" ]; then loki screenshot --window "$W" --output "$NARU_LIVE_SHOT" >/dev/null; fi
echo "ok: the button opens the sheet"
click git-keys-button
wait_for 5 "the sheet to close" gone git-keys-pop
echo "ok: a second click closes it"

# loki type, not loki key shift+/: the latter's event types "/", not "?".
loki type --window "$W" "?" >/dev/null
wait_for 5 "? to open the sheet" has_element git-keys-pop
loki key --window "$W" escape >/dev/null
wait_for 5 "Escape to close the sheet" gone git-keys-pop
echo "ok: ? opens the sheet, Escape closes it"
echo "desktop-git-keys-live: PASS"
