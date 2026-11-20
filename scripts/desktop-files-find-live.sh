#!/usr/bin/env bash
# Live check of the native desktop app's Files find and replace bar (naru task
# 2921, docs/desktop.md, "Files (phase 9)"). macOS only, needs loki, jq and a
# display. Expects the app already running via scripts/dev-desktop.sh (the dev
# env, ~/.naru-dev); pass NARU_DESKTOP_PID when more than one naru-desktop
# runs. Runs in parallel with other worktrees' runs: own
# NARU_DEV_DIR/NARU_DEV_PORT, input serialized by desktop-live-lib.sh. Never
# the real install.
#
# Creates a throwaway dev project whose folder holds a fixture with 3
# occurrences of ZEBRA, then:
#   - opens it in the editor, Cmd-F, types ZEBRA: the count reads `1 of 3`;
#   - Return steps on: `2 of 3`;
#   - Cmd-Alt-F, types OKAPI, Replace all: the count reads `No results` and
#     the note `Replaced 3`; the file on disk is unchanged until Cmd-S;
#   - Cmd-S: the file on disk holds 0 ZEBRA and 3 OKAPI;
#   - Escape closes the bar.
# The project and the temp dir are deleted on exit. Every naru command carries
# the dev NARU_HOME/NARU_DB.
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-files-find-live: skipped (macOS only)"; exit 0; fi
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

folder="$tmp/find"
mkdir -p "$folder"
file="$folder/zoo.txt"
printf 'ZEBRA one\nthe second ZEBRA\nand a third ZEBRA here\n' > "$file"
count() { grep -o "$1" "$file" | wc -l | tr -d ' '; }

name="desktop-files-find-live $$"
project=$(naru_dev project create "$name" --no-git --path "$folder" | jq -r '.id')
[ -n "$project" ] || fail "could not create the throwaway project"
echo "ok: created project $project over $folder"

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

click "nav-project-$project"
wait_for 5 "screen-title to read the project's name" label_is screen-title "$name"
click project-tab-files
wait_for 5 "file-row-zoo.txt to show" has_element file-row-zoo.txt
click file-row-zoo.txt
wait_for 5 "the editor's status bar" has_element file-status
echo "ok: zoo.txt opened in the editor"

click file-view
key cmd+f
wait_for 5 "the find bar" has_element file-find
typ ZEBRA
wait_for 5 "the count to read 1 of 3" label_is file-find-count "1 of 3"
echo "ok: Cmd-F ZEBRA reads 1 of 3"
key return
wait_for 5 "the count to read 2 of 3" label_is file-find-count "2 of 3"
echo "ok: Return steps to 2 of 3"

key cmd+alt+f
wait_for 5 "the replace row" has_element file-replace-all
typ OKAPI
click file-replace-all
wait_for 5 "the count to read No results" label_is file-find-count "No results"
wait_for 5 "the note to read Replaced 3" label_is file-find-note "Replaced 3"
wait_for 5 "the dirty marker" has_element file-dirty
[ "$(count ZEBRA)" = 3 ] || fail "the file changed on disk before Cmd-S"
echo "ok: Replace all with OKAPI replaced 3 in the draft"

key cmd+s
wait_for 5 "the dirty marker to clear" no_element file-dirty
[ "$(count ZEBRA)" = 0 ] || fail "$(count ZEBRA) ZEBRA left on disk"
[ "$(count OKAPI)" = 3 ] || fail "$(count OKAPI) OKAPI on disk, not 3"
echo "ok: Cmd-S left 0 ZEBRA and 3 OKAPI on disk"

key escape
wait_for 5 "the find bar to close" no_element file-find
echo "ok: Escape closed the find bar"
echo "desktop-files-find-live: PASS"
