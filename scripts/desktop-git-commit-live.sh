#!/usr/bin/env bash
# Live check of the native desktop app's Git commit box (naru task 2931,
# docs/desktop.md, "Git (phase 9)"). macOS only, needs loki, jq, git and a
# display. Expects the app already running via scripts/dev-desktop.sh (the dev
# env, ~/.naru-dev); pass NARU_DESKTOP_PID when several are running. Runs in
# parallel with other worktrees' runs: own NARU_DEV_DIR/NARU_DEV_PORT, input
# serialized by desktop-live-lib.sh. Never the real install.
#
# The only repo this commits to is a fresh one under mktemp, made here, with
# a local identity, no signing and an empty hooks directory (core.hooksPath),
# so no global or template hook runs. Creates a throwaway dev project over it
# with one staged change, then asserts:
#   - the Git tab shows the box (`git-commit-subject`, `git-commit-button`);
#   - typing `desktop commit <pid>` into the subject and Cmd-Enter ->
#     `git log -1 --format=%s` equals it within 2 s, and the commit count is 2;
#   - Amend (`git-commit-amend`) loads HEAD's subject; a new subject and
#     Cmd-Enter -> `git log -1 --format=%s` changes to it within 2 s and the
#     commit count is still 2.
# The project and the temp dir are deleted on exit. Every naru command carries
# the dev NARU_HOME/NARU_DB.
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-git-commit-live: skipped (macOS only)"; exit 0; fi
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
mkdir -p "$repo" "$tmp/hooks"
g() { git -C "$repo" "$@"; }
g init -q -b main
g config user.name "Desktop Live"
g config user.email live@example.invalid
g config commit.gpgsign false
g config core.hooksPath "$tmp/hooks"
printf 'a\n' > "$repo/a.txt"
g add .
g commit -q -m init
printf 'a changed\n' > "$repo/a.txt"
g add a.txt
[ "$(g status --porcelain)" = "M  a.txt" ] || fail "the fixture is not 1 staged change"

name="desktop-git-commit-live $$"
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
key() { loki key --window "$W" "$1" >/dev/null; }
subject() { g log -1 --format=%s; }
subject_is() { [ "$(subject)" = "$1" ]; }
commits() { g rev-list --count HEAD; }
# The subject field: clicked, everything selected, then typed over.
type_subject() {
  click git-commit-subject
  key cmd+a
  loki type --window "$W" "$1" >/dev/null
}

click "nav-project-$project"
wait_for 5 "screen-title to read the project's name" label_is screen-title "$name"
click project-tab-git
wait_for 5 "project-tab-git to read selected" label_is project-tab-git "Git (selected)"
wait_for 5 "the staged a.txt row" has_element git-file-staged-a.txt
wait_for 5 "the commit subject" has_element git-commit-subject
wait_for 5 "the commit button" has_element git-commit-button
echo "ok: the commit box is on the Git tab"

msg="desktop commit $PID"
type_subject "$msg"
key cmd+enter
wait_for 2 "git log -1 to read '$msg'" subject_is "$msg"
[ "$(commits)" = 2 ] || fail "the commit count is $(commits), not 2"
wait_for 5 "the success line" has_element git-commit-success
echo "ok: Cmd-Enter committed '$(subject)' ($(commits) commits)"

wait_for 5 "the amend switch" has_element git-commit-amend
click git-commit-amend
wait_for 5 "the amend switch to read on" label_is git-commit-amend "Amend last commit ($(g rev-parse --short HEAD)) (on)"
before=$(g rev-parse HEAD)
amended="desktop amend $PID"
type_subject "$amended"
key cmd+enter
wait_for 2 "git log -1 to read '$amended'" subject_is "$amended"
[ "$(commits)" = 2 ] || fail "the amend changed the commit count to $(commits)"
[ "$(g rev-parse HEAD)" != "$before" ] || fail "HEAD did not change"
echo "ok: amended to '$(subject)', still $(commits) commits"
echo "desktop-git-commit-live: PASS"
