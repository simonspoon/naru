#!/usr/bin/env bash
# Live check of the native desktop app's Git diff pane (naru task 2929,
# docs/desktop.md, "Git (phase 9)"). macOS only, needs loki, jq, git and a
# display. Expects the app already running via scripts/dev-desktop.sh (the dev
# env, ~/.naru-dev); pass NARU_DESKTOP_PID when several are running. Runs in
# parallel with other worktrees' runs: own NARU_DEV_DIR/NARU_DEV_PORT, input
# serialized by desktop-live-lib.sh. Never the real install.
#
# Makes a fresh repo under mktemp with one committed file (f.txt) whose one
# line is changed ('old line' -> 'new line'), a throwaway dev project over
# it, then asserts:
#   - clicking the row `git-file-changes-f.txt` shows `git-diff`, split by
#     default (`git-diff-split`);
#   - Inline (`git-diff-mode-inline`) shows `git-diff-unified` with the
#     removed and the added line both on screen (read by their label);
#   - Split again shows `git-diff-split` with both lines still there.
# The mode is left at split (the default). The project and the temp dir are
# deleted on exit.
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-git-diff-live: skipped (macOS only)"; exit 0; fi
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
printf 'keep\nold line\nkeep too\n' > "$repo/f.txt"
g add .
g commit -q -m init
printf 'keep\nnew line\nkeep too\n' > "$repo/f.txt"
[ "$(g status --porcelain)" = " M f.txt" ] || fail "the fixture is not 1 modified file"

name="desktop-git-diff-live $$"
project=$(naru_dev project create "$name" --no-git --path "$repo" | jq -r '.id')
[ -n "$project" ] || fail "could not create the throwaway project"
echo "ok: created project $project over $repo"

loki tree "$W" --depth 1 -f json >/dev/null   # the throwaway query
sleep 1

# exact <ax id>: the elements whose id is exactly <ax id>.
exact() { loki find "$W" --id "$1" -f json | jq --arg id "$1" '[.[] | select(.identifier == $id)]'; }
has_element() { [ -n "$(exact "$1" | jq -r '.[0].identifier // empty')" ]; }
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
label() { exact "$1" | jq -r '.[0].title // empty'; }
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
gone() { ! has_element "$1"; }
# text_present <text>: an element labelled with this text is on screen.
text_present() { [ "$(loki find "$W" --label "$1" -f json | jq length)" -gt 0 ]; }
both_lines() { text_present 'old line' && text_present 'new line'; }

click "nav-project-$project"
wait_for 5 "screen-title to read the project's name" label_is screen-title "$name"
click project-tab-git
wait_for 5 "project-tab-git to read selected" label_is project-tab-git "Git (selected)"
wait_for 5 "the f.txt row" has_element git-file-changes-f.txt
click git-file-changes-f.txt
wait_for 5 "the diff pane" has_element git-diff
# The mode is kept in the layout across runs: start from split, whatever an
# earlier (failed) run left.
click git-diff-mode-split
wait_for 5 "the split diff" has_element git-diff-split
echo "ok: the row shows git-diff"

click git-diff-mode-inline
wait_for 5 "the inline diff" has_element git-diff-unified
wait_for 5 "git-diff-split to go in inline mode" gone git-diff-split
wait_for 5 "both changed lines on screen" both_lines
echo "ok: inline shows both lines"

click git-diff-mode-split
wait_for 5 "the split diff" has_element git-diff-split
wait_for 5 "git-diff-unified to go in split mode" gone git-diff-unified
wait_for 5 "both changed lines on screen" both_lines
# Split puts the old line on the left side and the new one on the right.
x_of() { loki find "$W" --label "$1" -f json | jq -r '[.[].frame.x] | min'; }
ox=$(x_of 'old line'); nx=$(x_of 'new line')
[ "${ox%.*}" -lt "${nx%.*}" ] || fail "split: old line at x=$ox is not left of new line at x=$nx"
echo "ok: split shows old line (x=$ox) left of new line (x=$nx)"
echo "desktop-git-diff-live: PASS"
