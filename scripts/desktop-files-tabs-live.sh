#!/usr/bin/env bash
# Live check of the native desktop app's Files tabs and split (naru task 2922,
# docs/desktop.md, "Files (phase 9)"). macOS only, needs loki, jq and a
# display. Expects the app already running via scripts/dev-desktop.sh (the dev
# env, ~/.naru-dev); pass NARU_DESKTOP_PID when more than one naru-desktop
# runs. Runs in parallel with other worktrees' runs: own
# NARU_DEV_DIR/NARU_DEV_PORT, input serialized by desktop-live-lib.sh. Never
# the real install.
#
# Creates a throwaway dev project whose folder holds three text files, then:
#   - opens all three from the tree: three `file-tab-*` tabs (the tab
#     elements only, not the close buttons);
#   - closes one with its x (`file-tab-close-<path>`): two tabs;
#   - Split (`files-split`): the right pane (`files-pane-right`) exists and its
#     strip holds the active file (`file-tab-right-<path>`). The web's
#     open-beside is a Cmd-click, which loki cannot send; the headless test
#     (tests/files_tabs.rs) covers that route, this one the split button;
#   - another project tab and back: the same tabs, both panes, are still there.
# The project and the temp dir are deleted on exit. Every naru command carries
# the dev NARU_HOME/NARU_DB.
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-files-tabs-live: skipped (macOS only)"; exit 0; fi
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

folder="$tmp/tabs"
mkdir -p "$folder"
for f in a b c; do printf '%s\n' "file $f" > "$folder/$f.txt"; done

name="desktop-files-tabs-live $$"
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
# tab_ids: every tab element's id (`file-tab-<path>`, `file-tab-right-<path>`),
# one per line: the close buttons and the menu are not tabs.
tab_ids() {
  loki tree "$W" --depth 40 -f json | jq -r '.. | objects | .identifier? // empty
    | select(type == "string" and startswith("file-tab-")
      and (startswith("file-tab-close-") | not) and (startswith("file-tab-menu") | not))'
}
tab_count_is() { [ "$(tab_ids | wc -l | tr -d ' ')" = "$1" ]; }

click "nav-project-$project"
wait_for 5 "screen-title to read the project's name" label_is screen-title "$name"
click project-tab-files
wait_for 5 "file-row-a.txt to show" has_element file-row-a.txt

for f in a b c; do
  click "file-row-$f.txt"
  wait_for 5 "the tab for $f.txt" has_element "file-tab-$f.txt"
done
wait_for 5 "three tabs" tab_count_is 3
echo "ok: three files, three tabs"

click file-tab-close-b.txt
wait_for 5 "b.txt's tab to go" no_element file-tab-b.txt
wait_for 5 "two tabs" tab_count_is 2
echo "ok: a close leaves two"

has_element files-pane-right && fail "a right pane before any split"
click files-split
wait_for 5 "the right pane" has_element files-pane-right
wait_for 5 "the file in the right pane's strip" has_element file-tab-right-c.txt
echo "ok: the split's right pane holds c.txt"

click project-tab-board
wait_for 5 "the Files screen to go" no_element files-pane-left
click project-tab-files
wait_for 5 "the tabs to return" has_element file-tab-a.txt
has_element file-tab-c.txt || fail "c.txt's tab is gone after a tab switch"
has_element file-tab-b.txt && fail "the closed tab came back after a tab switch"
wait_for 5 "the right pane to return" has_element files-pane-right
has_element file-tab-right-c.txt || fail "the right pane lost its file after a tab switch"
echo "ok: the tabs and the split survive a tab switch"

echo "desktop-files-tabs-live: PASS"
