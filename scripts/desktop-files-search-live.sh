#!/usr/bin/env bash
# Live check of the native desktop app's Files quick open and project search
# (naru task 2924, docs/desktop.md, "Files (phase 9)"). macOS only, needs
# loki, jq and a display. Expects the app already running via
# scripts/dev-desktop.sh (the dev env, ~/.naru-dev); pass NARU_DESKTOP_PID
# when more than one naru-desktop runs. Runs in parallel with other worktrees'
# runs: own NARU_DEV_DIR/NARU_DEV_PORT, input serialized by
# desktop-live-lib.sh. Never the real install.
#
# Creates a throwaway dev project whose folder holds zebra.txt,
# docs/zebra-notes.md, docs/the-zeb.txt and two files mentioning OKAPI-<pid>
# (a.txt line 2, sub/b.md line 3), then:
#   - Cmd-P, types zeb: the first row is zebra.txt; Escape closes the box;
#   - Cmd-Shift-F, types OKAPI-<pid>, Return: the summary reads
#     `2 results in 2 files` and exactly the two fixture hits are listed;
#   - clicking the sub/b.md hit opens that file (its markdown preview) and,
#     with Source on, the caret is at 3:1;
#   - Escape closes the panel and the tree is back;
#   - the tree head's ⇢ opens the box, ⌕ opens the panel and closes it again.
# The project and the temp dir are deleted on exit. Every naru command carries
# the dev NARU_HOME/NARU_DB.
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-files-search-live: skipped (macOS only)"; exit 0; fi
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

folder="$tmp/search"
mkdir -p "$folder/docs" "$folder/sub"
needle="OKAPI-$$"
printf 'stripes\n' > "$folder/zebra.txt"
printf 'notes\n' > "$folder/docs/zebra-notes.md"
printf 'zeb\n' > "$folder/docs/the-zeb.txt"
printf 'one\nhere %s is\nthree\n' "$needle" > "$folder/a.txt"
printf 'x\ny\nand %s\n' "$needle" > "$folder/sub/b.md"

name="desktop-files-search-live $$"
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
# The search hit rows on screen, by id, sorted.
hits() {
  loki find "$W" --label 'file-search-hit-*' -f json \
    | jq -r '[.[] | .identifier // empty | select(startswith("file-search-hit-"))] | unique | sort | join(" ")'
}
hits_are() { [ "$(hits)" = "$1" ]; }

click "nav-project-$project"
wait_for 5 "screen-title to read the project's name" label_is screen-title "$name"
click project-tab-files
wait_for 5 "file-row-zebra.txt to show" has_element file-row-zebra.txt
click file-row-a.txt
wait_for 5 "the editor's status bar" has_element file-status
click file-view
echo "ok: a.txt opened in the editor"

key cmd+p
wait_for 5 "the quick open box" has_element files-quick-open
typ zeb
wait_for 5 "zebra.txt to rank first" \
  label_is quick-open-row-0 "zebra.txt (selected)"
echo "ok: Cmd-P zeb lists zebra.txt first"
key escape
wait_for 5 "the box to close" no_element files-quick-open
echo "ok: Escape closed the box"

key cmd+shift+f
wait_for 5 "the search panel" has_element files-search
typ "$needle"
key return
wait_for 10 "the summary to read 2 results in 2 files" \
  label_is files-search-summary "2 results in 2 files"
want="file-search-hit-a.txt-0 file-search-hit-sub/b.md-0"
for _ in $(seq 20); do hits_are "$want" && break; sleep 0.25; done
hits_are "$want" || fail "the hits are not exactly the two fixture ones: $(hits)"
echo "ok: project search $needle lists exactly the 2 fixture hits"

click file-search-hit-sub/b.md-0
wait_for 5 "sub/b.md to open" label_is file-view-path "sub/b.md"
# A .md opens as its preview (task 2926); the caret shows once Source is on.
wait_for 5 "the toggle to read Source" label_is file-preview-toggle Source
click file-preview-toggle
wait_for 5 "the caret at 3:1" label_is file-status-caret "3:1"
echo "ok: clicking the hit opened sub/b.md at line 3"

click files-search-input
key escape
wait_for 5 "the panel to close" no_element files-search
wait_for 5 "the tree to come back" has_element file-row-zebra.txt
echo "ok: Escape closed the panel"

# The tree head's mouse routes to the same two (task 2996).
click files-tree-quick-open
wait_for 5 "the quick open box from ⇢" has_element files-quick-open
key escape
wait_for 5 "the box to close" no_element files-quick-open
click files-tree-search
wait_for 5 "the search panel from ⌕" has_element files-search
click files-tree-search
wait_for 5 "⌕ again to close the panel" no_element files-search
wait_for 5 "the tree to come back" has_element file-row-zebra.txt
echo "ok: the head's ⇢ opens Go to file, ⌕ opens and closes the search"
echo "desktop-files-search-live: PASS"
