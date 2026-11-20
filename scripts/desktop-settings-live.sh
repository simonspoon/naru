#!/usr/bin/env bash
# Live check of the native desktop app's project Settings tab (naru task 2909,
# docs/desktop.md). macOS only, needs loki and jq and a display. Expects the
# app already running via scripts/dev-desktop.sh (the dev env, ~/.naru-dev).
# The tab needs nothing from serve. Runs in parallel with other worktrees'
# runs: own NARU_DEV_DIR/NARU_DEV_PORT, input serialized by
# desktop-live-lib.sh. Never the real install.
#
# Seeds a throwaway project X (folder <tmp>/a), a child of it and a would-be
# parent P, then asserts:
#   - `project-tab-settings` opens the tab (it reads "(selected)") and
#     `settings-folder` shows X's folder;
#   - the folder browser opens at that folder, goes up and into `b`, makes a
#     new folder `c` and enters it; "Use this folder" lands in `naru project
#     show` within 2 s;
#   - a `naru project update --path` shows in `settings-folder` within 2 s;
#     Clear empties it in the CLI within 2 s;
#   - `settings-shared` turns the shared notebook on in the CLI;
#   - the parent picker offers neither X nor its child, moves X under P and
#     back to top level, each in the CLI within 2 s;
#   - `settings-archive` archives X in the CLI and the app lands on the
#     Dashboard.
# The projects and the temp folders are deleted on exit. Every naru command
# carries the dev NARU_HOME/NARU_DB.
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-settings-live: skipped (macOS only)"; exit 0; fi
fail() { echo "FAIL: $*" >&2; exit 1; }

. "$(dirname "$0")/desktop-live-lib.sh"
naru_dev() { NARU_HOME="$DEV" NARU_DB="$DEV/naru.db" naru "$@"; }
PID=$(desktop_pid) || fail "naru-desktop is not running from $ROOT (scripts/dev-desktop.sh); or set NARU_DESKTOP_PID"
desktop_place "$PID"
W=$(loki windows --title Naru --pid "$PID" -f json | jq -r '.[0].window_id // empty')
[ -n "$W" ] || fail "no window titled Naru for pid $PID"

tmp=$(mktemp -d)
project="" child="" parent=""
cleanup() {
  [ -n "$project" ] && naru_dev project delete "$project" >/dev/null 2>&1
  [ -n "$parent" ] && naru_dev project delete "$parent" >/dev/null 2>&1
  rm -rf "${tmp:?}"
  true
}
trap cleanup EXIT

# The browser shows canonical paths (/private/var/..., not /var/...).
root=$(cd "$tmp" && pwd -P)
mkdir -p "$root/a" "$root/b"
name="desktop-settings-live $$"
project=$(naru_dev project create "$name" --no-git --path "$root/a" | jq -r '.id')
[ -n "$project" ] || fail "could not create the throwaway project"
child=$(naru_dev project create "desktop-settings-live child $$" --no-git --parent "$project" | jq -r '.id')
parent=$(naru_dev project create "desktop-settings-live parent $$" --no-git | jq -r '.id')
echo "ok: seeded project $project (child $child, would-be parent $parent)"

loki tree "$W" --depth 1 -f json >/dev/null   # the throwaway query
sleep 1

has_element() { [ -n "$(loki find "$W" --id "$1" -f json | jq -r '.[0].identifier // empty')" ]; }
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
field_is() { [ "$(naru_dev project show "$project" | jq -r ".$1")" = "$2" ]; }
# dir_id <name>: the browser row labelled <name>.
dir_id() {
  loki find "$W" --label 'settings-dir-' -f json \
    | jq -r --arg n "$1" '[.[] | select((.identifier | test("^settings-dir-[0-9]+$")) and .title == $n)][0].identifier // empty'
}
has_dir() { [ -n "$(dir_id "$1")" ]; }

click "nav-project-$project"
wait_for 5 "screen-title to read the project's name" label_is screen-title "$name"
click project-tab-settings
wait_for 5 "project-tab-settings to read selected" label_is project-tab-settings "Settings (selected)"
wait_for 5 "settings-folder to read the project's folder" label_is settings-folder "$root/a"
echo "ok: the tab row opened Settings, showing the folder"

# The browser: open at the folder, up, into b, a new folder c, use it.
click settings-folder-choose
wait_for 5 "the browser to open at $root/a" label_is settings-browser-path "$root/a"
click settings-browser-up
wait_for 5 "the browser to show $root" label_is settings-browser-path "$root"
wait_for 5 "a row for b" has_dir b
click "$(dir_id b)"
wait_for 5 "the browser to show $root/b" label_is settings-browser-path "$root/b"
click settings-browser-new
click settings-browser-name
loki type --window "$W" "c" >/dev/null
click settings-browser-create
wait_for 5 "the browser to enter the new folder" label_is settings-browser-path "$root/b/c"
[ -d "$root/b/c" ] || fail "the new folder was not made"
click settings-browser-use
wait_for 2 "naru project show to read the chosen folder" field_is local_path "$root/b/c"
echo "ok: the folder browser chose a new folder $root/b/c"

naru_dev project update "$project" --path "$root/a" >/dev/null
wait_for 2 "settings-folder to follow naru project update" label_is settings-folder "$root/a"
echo "ok: naru project update showed in the app"
click settings-folder-clear
wait_for 2 "naru project show to read no folder" field_is local_path null
wait_for 2 "settings-folder to read no folder" label_is settings-folder "no folder linked"
echo "ok: Clear removed the folder"

click settings-shared
wait_for 2 "the shared notebook to be on" field_is shared_notebook true
echo "ok: the shared notebook toggle reached the CLI"

has_element "settings-parent-$project" && fail "the picker offers the project itself"
has_element "settings-parent-$child" && fail "the picker offers the project's own child"
click "settings-parent-$parent"
wait_for 2 "the project to move under $parent" field_is parent_id "$parent"
wait_for 2 "settings-parent-$parent to read selected" label_is "settings-parent-$parent" "desktop-settings-live parent $$ (selected)"
click settings-parent-top
wait_for 2 "the project to be top level" field_is parent_id null
echo "ok: the parent picker moved the project and back"

click settings-archive
wait_for 2 "the project to be archived" field_is archived true
wait_for 5 "the app to land on the Dashboard" label_is screen-title "Dashboard"
echo "ok: archive archived the project and left for the Dashboard"
echo "desktop-settings-live: PASS"
