#!/usr/bin/env bash
# Live check of the native desktop app's Git History mode (naru task 2932,
# docs/desktop.md, "Git (phase 9)"). macOS only, needs loki, jq, git and a
# display. Expects the app already running via scripts/dev-desktop.sh (the dev
# env, ~/.naru-dev); pass NARU_DESKTOP_PID when several are running. Runs in
# parallel with other worktrees' runs: own NARU_DEV_DIR/NARU_DEV_PORT, input
# serialized by desktop-live-lib.sh. Never the real install.
#
# Makes a fresh repo under mktemp with three commits on two branches (init and
# `main two` on main, `side` on the side branch, a second apart), a throwaway
# dev project over it, then asserts:
#   - History (`git-mode-history`) on All branches (`git-history-all`) shows
#     `git-commit-<hash>` rows, top to bottom, equal to `git log --all`;
#   - clicking the side commit's row lists `git-history-file-<path>` rows equal
#     to `git show --name-only` of it;
#   - clicking its a.txt shows the diff (`git-diff`) with the added line.
# The tab is put back on Current branch and Working tree. The project and the
# temp dir are deleted on exit.
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-git-history-live: skipped (macOS only)"; exit 0; fi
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
at() { GIT_AUTHOR_DATE="$1" GIT_COMMITTER_DATE="$1" g commit -q -m "$2"; }
mkdir -p "$repo"
g init -q -b main
printf 'a\n' > "$repo/a.txt"
printf 'b\n' > "$repo/b.txt"
g add .
at 2026-01-01T10:00:00Z init
g checkout -q -b side
printf 'side\n' > "$repo/s.txt"
printf 'a side\n' > "$repo/a.txt"
g add .
at 2026-01-01T10:00:01Z side
g checkout -q main
printf 'b two\n' > "$repo/b.txt"
g add .
at 2026-01-01T10:00:02Z 'main two'
want_log=$(g log --all --format=%H)
[ "$(echo "$want_log" | wc -l | tr -d ' ')" = 3 ] || fail "the fixture is not 3 commits"
side=$(g rev-parse side)
want_files=$(g show --name-only --format= "$side" | sed '/^$/d' | sort)

name="desktop-git-history-live $$"
project=$(naru_dev project create "$name" --no-git --path "$repo" | jq -r '.id')
[ -n "$project" ] || fail "could not create the throwaway project"
echo "ok: created project $project over $repo"

loki tree "$W" --depth 1 -f json >/dev/null   # the throwaway query
sleep 1

# exact <ax id>: the elements whose id is exactly <ax id>.
exact() { loki find "$W" --id "$1" -f json | jq --arg id "$1" '[.[] | select(.identifier == $id)]'; }
has_element() { [ -n "$(exact "$1" | jq -r '.[0].identifier // empty')" ]; }
gone() { ! has_element "$1"; }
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
text_present() { [ "$(loki find "$W" --label "$1" -f json | jq length)" -gt 0 ]; }
# ids_matching <id part> <regex>: the identifiers holding the part (`--label`
# matches it inside any text field, the identifier too; `--id` is exact) that
# match the regex, top to bottom on screen.
ids_matching() {
  loki find "$W" --label "$1" -f json \
    | jq -r --arg re "$2" '[.[] | select(.identifier | test($re))] | sort_by(.frame.y) | .[].identifier'
}
rows() { ids_matching git-commit- '^git-commit-[0-9a-f]{40}$' | sed 's/^git-commit-//'; }
files() { ids_matching git-history-file- '^git-history-file-' | sed 's/^git-history-file-//' | sort; }
rows_are_log() { [ "$(rows)" = "$want_log" ]; }
files_are_show() { [ "$(files)" = "$want_files" ]; }

click "nav-project-$project"
wait_for 5 "screen-title to read the project's name" label_is screen-title "$name"
click project-tab-git
wait_for 5 "project-tab-git to read selected" label_is project-tab-git "Git (selected)"
click git-mode-history
wait_for 5 "History to show" has_element git-history
click git-history-all
wait_for 5 "All branches to read selected" label_is git-history-all "All branches (selected)"
wait_for 10 "the rows to equal git log --all ($(echo $want_log)), got ($(echo $(rows)))" rows_are_log
echo "ok: git-commit-* rows equal git log --all"

click "git-commit-$side"
wait_for 5 "the commit detail" has_element git-history-detail
wait_for 10 "the files to equal git show --name-only ($(echo $want_files))" files_are_show
echo "ok: the side commit lists $(echo $want_files)"

click git-history-file-a.txt
wait_for 5 "the commit file's diff" has_element git-diff
wait_for 5 "the added line on screen" text_present 'a side'
echo "ok: a.txt's diff shows the added line"

click git-history-current
wait_for 5 "Current branch to read selected" label_is git-history-current "Current branch (selected)"
click git-mode-tree
wait_for 5 "History to go" gone git-history
echo "desktop-git-history-live: PASS"
