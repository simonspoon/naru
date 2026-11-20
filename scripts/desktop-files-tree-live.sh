#!/usr/bin/env bash
# Live check of the native desktop app's project Files tab (naru task 2919,
# docs/desktop.md, "Files (phase 9)"). macOS only, needs loki, jq and a
# display. Expects the app already running via scripts/dev-desktop.sh (the dev
# env, ~/.naru-dev). Runs in parallel with other worktrees' runs: own
# NARU_DEV_DIR/NARU_DEV_PORT, input serialized by desktop-live-lib.sh. Never
# the real install.
#
# Creates a throwaway dev project whose folder is a temp dir with a known
# tree, then asserts:
#   - the project's tab row switches to Files (`project-tab-files` reads
#     "(selected)");
#   - the `file-row-*` rows at the root equal the folder's listing as
#     `core::files::tree_level` returns it (excluded directories such as
#     node_modules left out, directories first, each group alphabetical), top
#     to bottom;
#   - a click on a directory shows its children (one level), and a second
#     click folds them;
#   - a click on a file shows its exact first line in `file-view`;
#   - the open file and the expanded directory are still there after a trip to
#     the Board tab and back.
# The project and the temp dir are deleted on exit. Every naru command carries
# the dev NARU_HOME/NARU_DB.
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-files-tree-live: skipped (macOS only)"; exit 0; fi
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

folder="$tmp/tree"
mkdir -p "$folder/alpha" "$folder/src/inner" "$folder/node_modules/skipped"
printf 'FILES-LIVE-ZEBRA first line\nsecond line\n' > "$folder/zeta.txt"
printf '# readme\n' > "$folder/README.md"
printf 'plain\n' > "$folder/notes.txt"
printf 'fn main() {}\n' > "$folder/src/main.rs"
printf 'in alpha\n' > "$folder/alpha/a.txt"

name="desktop-files-tree-live $$"
project=$(naru_dev project create "$name" --no-git --path "$folder" | jq -r '.id')
[ -n "$project" ] || fail "could not create the throwaway project"
echo "ok: created project $project over $folder"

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
# label <ax id>: the element's title (its aria label).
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
# rows <prefix>: the file-row ids on screen that sit directly under <prefix>
# ("" for the root), top to bottom, with the file-row- stripped.
rows() {
  loki find "$W" --label 'file-row-' -f json \
    | jq -r --arg p "$1" '[.[] | select(.identifier | startswith("file-row-" + $p))
        | {id: (.identifier | ltrimstr("file-row-" + $p)), y: .frame.y}
        | select(.id | contains("/") | not)] | sort_by(.y) | [.[].id] | join(" ")'
}
# want <dir>: what tree_level lists under <dir> of the fixture: directories
# first then files, each byte-ordered, the excluded names left out.
want() {
  local d="$folder/$1" e out="" dirs="" files=""
  for e in $(ls -A "$d" | LC_ALL=C sort); do
    case "$e" in .git|node_modules|target|dist|build|.venv|venv|__pycache__|.next|vendor|.cache) continue ;; esac
    if [ -d "$d/$e" ]; then dirs="$dirs $e"; else files="$files $e"; fi
  done
  out="$dirs $files"
  # shellcheck disable=SC2086  # word splitting squeezes the blanks
  echo $out
}

click "nav-project-$project"
wait_for 5 "screen-title to read the project's name" label_is screen-title "$name"
click project-tab-files
wait_for 5 "project-tab-files to read selected" label_is project-tab-files "Files (selected)"
wait_for 5 "file-row-zeta.txt to show" has_element file-row-zeta.txt
echo "ok: the tab row opened Files"

# The root rows equal the listing, in its order.
expect=$(want "")
got=$(rows "")
[ "$got" = "$expect" ] || fail "the app lists '$got', tree_level lists '$expect'"
has_element file-row-node_modules && fail "the excluded node_modules is listed"
echo "ok: the root rows equal the tree_level listing ($got)"

# A directory expands one level; a second click folds it.
click file-row-src
wait_for 5 "src's children to show" has_element file-row-src/main.rs
got=$(rows "src/")
[ "$got" = "$(want src)" ] || fail "src lists '$got', tree_level lists '$(want src)'"
echo "ok: expanding src showed its children ($got)"
click file-row-src
for _ in $(seq 20); do has_element file-row-src/main.rs || break; sleep 0.25; done
has_element file-row-src/main.rs && fail "src's children stay after the second click"
echo "ok: a second click folded src"

# A file's exact first line shows in file-view.
click file-row-zeta.txt
wait_for 5 "file-view to show" has_element file-view
first=$(label file-view | head -1)
[ "$first" = "FILES-LIVE-ZEBRA first line" ] || fail "file-view starts with '$first'"
echo "ok: file-view shows the file's first line"

# The open file and an expanded directory survive a tab switch.
click file-row-src
wait_for 5 "src's children to show again" has_element file-row-src/main.rs
click project-tab-board
wait_for 5 "project-tab-board to read selected" label_is project-tab-board "Board (selected)"
click project-tab-files
wait_for 5 "src's children after the tab switch" has_element file-row-src/main.rs
wait_for 5 "file-view after the tab switch" has_element file-view
[ "$(label file-view | head -1)" = "FILES-LIVE-ZEBRA first line" ] || fail "file-view lost the open file"
echo "ok: the open file and the expanded directory survived a tab switch"
echo "desktop-files-tree-live: PASS"
