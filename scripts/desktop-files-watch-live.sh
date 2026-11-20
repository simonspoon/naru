#!/usr/bin/env bash
# Live check of the native desktop app's Files tab following the disk (naru
# task 2925, docs/desktop.md, "Files (phase 9)"). macOS only, needs loki, jq
# and a display. Expects the app already running via scripts/dev-desktop.sh
# (the dev env, ~/.naru-dev); pass NARU_DESKTOP_PID when more than one
# naru-desktop runs. Runs in parallel with other worktrees' runs: own
# NARU_DEV_DIR/NARU_DEV_PORT, input serialized by desktop-live-lib.sh. Never
# the real install.
#
# Creates a throwaway dev project whose folder holds notes.txt, opens the
# Files tab, then, with nothing but the real OS watch to tell the app:
#   - `touch new.txt` in the folder: its row (`file-row-new.txt`) appears
#     within 2 s;
#   - notes.txt open and clean, overwritten from outside: the editor
#     (`file-view`) shows the new text within 2 s, still clean;
#   - a marker typed (unsaved), then the file overwritten again: the
#     "changed on disk" bar (`file-disk-conflict`) appears, the typed marker
#     still in the editor; "Keep mine" takes the bar down and the draft stays;
#   - overwritten once more: the bar is back; "Reload" drops the draft and
#     shows the disk's text.
# The project and the temp dir are deleted on exit. Every naru command carries
# the dev NARU_HOME/NARU_DB.
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-files-watch-live: skipped (macOS only)"; exit 0; fi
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

folder="$tmp/watch"
mkdir -p "$folder"
file="$folder/notes.txt"
printf 'first line\nsecond line\n' > "$file"
marker="MINE$$"

name="desktop-files-watch-live $$"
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
# wait_for <secs> <what> <cmd...>: polls until <cmd> holds, against the wall
# clock (loki's own latency counts); prints how long it took.
now_ms() { perl -MTime::HiRes=time -e 'printf "%d\n", time * 1000'; }
wait_for() {
  local secs=$1 what=$2; shift 2
  local start; start=$(now_ms)
  local deadline=$((start + secs * 1000))
  while :; do
    if "$@"; then echo "   ($what after $(($(now_ms) - start)) ms)"; return 0; fi
    [ "$(now_ms)" -lt "$deadline" ] || fail "$what (not within ${secs} s)"
    sleep 0.1
  done
}
label_is() { [ "$(label "$1")" = "$2" ]; }
label_has() { label "$1" | grep -qF "$2"; }
label_lacks() { ! label_has "$1" "$2"; }
key() { loki key --window "$W" "$1" >/dev/null; }
typ() { loki type --window "$W" "$1" >/dev/null; }

click "nav-project-$project"
wait_for 5 "screen-title to read the project's name" label_is screen-title "$name"
click project-tab-files
wait_for 5 "file-row-notes.txt to show" has_element file-row-notes.txt
sleep 1   # the watch starts once the folder has been read
echo "ok: the Files tab is open"

# 1. A new entry appears in the tree.
no_element file-row-new.txt || fail "new.txt shows before it exists"
touch "$folder/new.txt"
wait_for 2 "file-row-new.txt to appear" has_element file-row-new.txt
echo "ok: touch new.txt -> its row appeared"

# 2. A clean open file reloads.
click file-row-notes.txt
wait_for 5 "the editor" has_element file-status
wait_for 5 "the editor to hold notes.txt" label_has file-view "first line"
has_element file-dirty && fail "a fresh file reads dirty"
printf 'rewritten outside\n' > "$file"
wait_for 2 "the editor to show the new text" label_has file-view "rewritten outside"
has_element file-dirty && fail "the reloaded file reads dirty"
no_element file-disk-conflict || fail "a clean reload raised the bar"
echo "ok: overwrite of a clean open file -> the editor shows the new text"

# 3. Unsaved edits: the bar, and Keep mine.
click file-view
key ctrl+g
wait_for 5 "the go-to-line prompt" has_element file-goto
typ 1
key return
wait_for 5 "the caret at 1:1" label_is file-status-caret "1:1"
typ "$marker"
wait_for 5 "the dirty marker" has_element file-dirty
printf 'theirs one\n' > "$file"
wait_for 2 "the changed-on-disk bar" has_element file-disk-conflict
label_has file-view "$marker" || fail "the draft was dropped under the bar"
label_has file-disk-message "notes.txt changed on disk." || fail "the bar reads '$(label file-disk-message)'"
grep -qF "$marker" "$file" && fail "the draft reached the disk"
echo "ok: overwrite under unsaved edits -> the changed-on-disk bar, draft kept"
click file-disk-keep
wait_for 5 "the bar to go" no_element file-disk-conflict
label_has file-view "$marker" || fail "Keep mine dropped the draft"
has_element file-dirty || fail "Keep mine left the file clean"
echo "ok: Keep mine kept the draft"

# 4. Again, and Reload.
printf 'theirs two\n' > "$file"
wait_for 2 "the changed-on-disk bar again" has_element file-disk-conflict
click file-disk-reload
wait_for 5 "the disk's text" label_has file-view "theirs two"
wait_for 5 "the draft to go" label_lacks file-view "$marker"
no_element file-disk-conflict || fail "the bar stayed after Reload"
no_element file-dirty || fail "Reload left the file dirty"
echo "ok: Reload showed the disk's text"
echo "desktop-files-watch-live: PASS"
