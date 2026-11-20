#!/usr/bin/env bash
# Live check of hunk staging in the native desktop app's Git diff pane (naru
# task 2930, docs/desktop.md, "Git (phase 9)"). macOS only, needs loki, jq,
# git and a display. Expects the app already running via
# scripts/dev-desktop.sh (the dev env, ~/.naru-dev); pass NARU_DESKTOP_PID
# when several are running. Runs in parallel with other worktrees' runs: own
# NARU_DEV_DIR/NARU_DEV_PORT, input serialized by desktop-live-lib.sh. Never
# the real install.
#
# Makes a fresh repo under mktemp with one committed file (f.txt, twenty
# lines) changed at lines 2 and 18 (two separate hunks), a throwaway dev
# project over it, then asserts:
#   - clicking the row `git-file-changes-f.txt` shows `git-hunk-0` and
#     `git-hunk-1`, each with Stage hunk / Discard hunk, and the lines bar;
#   - Stage hunk 1 (`git-hunk-stage-0`) leaves `git diff --cached` with
#     exactly that hunk (+TWO) and `git diff` with exactly the other
#     (+EIGHTEEN);
#   - Discard hunk 2 asks first (`git-confirm`) and Cancel changes nothing;
#   - the staged row's diff offers `git-hunk-unstage-0`, which empties the
#     index again.
# The project and the temp dir are deleted on exit.
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-git-hunks-live: skipped (macOS only)"; exit 0; fi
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
for i in $(seq 1 20); do echo "line $i"; done > "$repo/f.txt"
g add .
g commit -q -m init
for i in $(seq 1 20); do
  case $i in 2) echo TWO ;; 18) echo EIGHTEEN ;; *) echo "line $i" ;; esac
done > "$repo/f.txt"
[ "$(g status --porcelain)" = " M f.txt" ] || fail "the fixture is not 1 modified file"
hunks() { grep -c '^@@' || true; }
[ "$(g diff | hunks)" = 2 ] || fail "the fixture does not have 2 hunks"

name="desktop-git-hunks-live $$"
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
# A control is live when its label does not end "(unavailable)".
live() { has_element "$1" && [[ "$(label "$1")" != *"(unavailable)" ]]; }
staged_one() {
  local c u
  c=$(g diff --cached); u=$(g diff)
  [ "$(hunks <<<"$c")" = 1 ] && [ "$(hunks <<<"$u")" = 1 ] &&
    grep -q '^+TWO$' <<<"$c" && ! grep -q EIGHTEEN <<<"$c" &&
    grep -q '^+EIGHTEEN$' <<<"$u" && ! grep -q TWO <<<"$u"
}
nothing_staged() { [ -z "$(g diff --cached)" ] && [ "$(g diff | hunks)" = 2 ]; }

click "nav-project-$project"
wait_for 5 "screen-title to read the project's name" label_is screen-title "$name"
click project-tab-git
wait_for 5 "project-tab-git to read selected" label_is project-tab-git "Git (selected)"
wait_for 5 "the f.txt row" has_element git-file-changes-f.txt
click git-file-changes-f.txt
wait_for 5 "hunk 1's controls" live git-hunk-stage-0
wait_for 5 "hunk 2's controls" live git-hunk-stage-1
has_element git-hunk-discard-0 || fail "no Discard hunk on hunk 1"
has_element git-lines-bar || fail "no lines bar"
echo "ok: the diff shows 2 hunks with their controls"

# Discard asks first; Cancel keeps the file as it was.
click git-hunk-discard-1
wait_for 5 "the discard dialog" has_element git-confirm
label_is git-confirm "Discard this hunk?" || fail "git-confirm reads '$(label git-confirm)'"
click git-confirm-cancel
wait_for 5 "the dialog to close" gone git-confirm
nothing_staged || fail "Cancel changed the repo"
[ "$(g diff | hunks)" = 2 ] || fail "Cancel discarded a hunk"
echo "ok: Discard hunk asks first and Cancel changes nothing"

wait_for 5 "Stage hunk 1 to be live" live git-hunk-stage-0
click git-hunk-stage-0
wait_for 10 "git diff --cached to hold exactly hunk 1 and git diff the other" staged_one
echo "ok: Stage hunk 1 staged exactly that hunk"
echo "--- git diff --cached"; g diff --cached | grep '^[-+@]' | grep -v '^[-+][-+]'
echo "--- git diff"; g diff | grep '^[-+@]' | grep -v '^[-+][-+]'

wait_for 5 "the staged f.txt row" has_element git-file-staged-f.txt
click git-file-staged-f.txt
wait_for 5 "Unstage hunk on the staged diff" live git-hunk-unstage-0
gone git-hunk-stage-0 || fail "the staged diff offers Stage hunk"
click git-hunk-unstage-0
wait_for 10 "the index to be empty again" nothing_staged
echo "ok: Unstage hunk took it back"
echo "desktop-git-hunks-live: PASS"
