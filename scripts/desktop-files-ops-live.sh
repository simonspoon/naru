#!/usr/bin/env bash
# Live check of the native desktop app's Files tree operations (naru task
# 2923, docs/desktop.md, "Files (phase 9)"). macOS only, needs loki, jq and a
# display. Expects the app already running via scripts/dev-desktop.sh (the dev
# env, ~/.naru-dev); pass NARU_DESKTOP_PID when more than one runs. Runs in
# parallel with other worktrees' runs: own NARU_DEV_DIR/NARU_DEV_PORT, input
# serialized by desktop-live-lib.sh. Never the real install.
#
# Creates a throwaway dev project over a temp folder, then on its Files tab:
#   - New file (`files-tree-new-file`), typed `a.txt`, Enter;
#   - New folder (`files-tree-new-folder`), typed `sub`, Enter;
#   - Rename from a.txt's right-click menu (`files-tree-menu-rename`): the
#     basename is selected, so typing `b` makes `b.txt`;
#   - a real drag of b.txt's row onto sub's row moves it into `sub/`;
#   - Delete from its menu (`files-tree-menu-delete`), then the prompt's
#     `files-tree-confirm-delete`.
# After each step the folder on disk and the `file-row-*` rows must both show
# the new state within 2 s. The project and the temp dir are deleted on exit.
# Every naru command carries the dev NARU_HOME/NARU_DB.
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-files-ops-live: skipped (macOS only)"; exit 0; fi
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

folder="$tmp/ops"
mkdir -p "$folder"
printf 'keep\n' > "$folder/keep.txt"

name="desktop-files-ops-live $$"
project=$(naru_dev project create "$name" --no-git --path "$folder" | jq -r '.id')
[ -n "$project" ] || fail "could not create the throwaway project"
echo "ok: created project $project over $folder"

loki tree "$W" --depth 1 -f json >/dev/null   # the throwaway query
sleep 1

has_element() { [ -n "$(loki find "$W" --id "$1" -f json | jq -r '.[0].identifier // empty')" ]; }
no_element() { ! has_element "$1"; }
center() { loki find "$W" --id "$1" -f json | jq -r '.[0].frame | "\(.x + .width / 2 | floor) \(.y + .height / 2 | floor)"'; }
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
right_click() {
  local x y
  read -r x y < <(center "$1")
  loki click --right --window "$W" "$x" "$y" >/dev/null
}
label() { loki find "$W" --id "$1" -f json | jq -r '.[0].title // empty'; }
label_is() { [ "$(label "$1")" = "$2" ]; }
key() { loki key --window "$W" "$1" >/dev/null; }
typ() { loki type --window "$W" "$1" >/dev/null; }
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
# state: the folder's files and dirs (relative, sorted) and the rows on
# screen (sorted), as two lines.
disk() { (cd "$folder" && find . -mindepth 1 | sed 's|^\./||' | LC_ALL=C sort | tr '\n' ' '); }
shown() {
  loki find "$W" --label 'file-row-' -f json \
    | jq -r '[.[] | .identifier | select(type == "string" and startswith("file-row-")) | ltrimstr("file-row-")] | sort | join(" ")'
}
# matches <want>: the disk and the rows both list exactly <want>.
matches() {
  local d s
  d=$(disk); s=$(shown)
  [ "${d% }" = "$1" ] && [ "$s" = "$1" ]
}
step() {
  wait_for 2 "$1: disk '$(disk)' / rows '$(shown)' want '$2'" matches "$2"
  echo "ok: $1 ($2)"
}

click "nav-project-$project"
wait_for 5 "screen-title to read the project's name" label_is screen-title "$name"
click project-tab-files
wait_for 5 "project-tab-files to read selected" label_is project-tab-files "Files (selected)"
wait_for 5 "file-row-keep.txt to show" has_element file-row-keep.txt
step "the tree opened" "keep.txt"

# New file.
click files-tree-new-file
wait_for 5 "the naming row" has_element files-tree-new-input
typ "a.txt"
key return
step "New file made a.txt" "a.txt keep.txt"

# New folder.
click files-tree-new-folder
wait_for 5 "the naming row" has_element files-tree-new-input
typ "sub"
key return
step "New folder made sub" "a.txt keep.txt sub"

# Rename from the row menu: the basename is selected, the extension kept.
right_click file-row-a.txt
click files-tree-menu-rename
wait_for 5 "the rename input" has_element files-tree-rename-input
typ "b"
key return
step "Rename made b.txt" "b.txt keep.txt sub"

# Drag b.txt's row onto sub's row.
read -r ax ay < <(center file-row-b.txt)
read -r bx by < <(center file-row-sub)
loki drag --window "$W" "$ax" "$ay" "$bx" "$by" --steps 20 >/dev/null
step "the drag moved it into sub" "keep.txt sub sub/b.txt"

# Delete asks first.
right_click file-row-sub/b.txt
click files-tree-menu-delete
wait_for 5 "the delete prompt" has_element files-tree-confirm
label_is files-tree-confirm "Delete b.txt?" || fail "the prompt reads '$(label files-tree-confirm)'"
[ -f "$folder/sub/b.txt" ] || fail "b.txt went before the prompt was answered"
click files-tree-confirm-delete
step "Delete removed it" "keep.txt sub"
wait_for 2 "the prompt to close" no_element files-tree-confirm
echo "desktop-files-ops-live: PASS"
