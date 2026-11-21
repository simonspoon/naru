#!/usr/bin/env bash
# Live check of the native desktop app's Git tab Refs panel (naru task 2933,
# docs/desktop.md, "Git (phase 9)"). macOS only, needs loki, jq, git and a
# display. Expects the app already running via scripts/dev-desktop.sh (the dev
# env, ~/.naru-dev); pass NARU_DESKTOP_PID when several are running. Runs in
# parallel with other worktrees' runs: own NARU_DEV_DIR/NARU_DEV_PORT, input
# serialized by desktop-live-lib.sh. Never the real install.
#
# Branch delete is destructive: the only repo this touches is a fresh one under
# mktemp, made here (one commit on main), behind a throwaway dev project.
# Through the project's Git tab it then:
#   - New branch (`git-branch-new`), types `desk-<pid>` into the form
#     (`git-form-input`), turns "Switch to it" off, submits: `git branch`
#     lists it and HEAD stays on main;
#   - Switch on its row (`git-branch-switch-<name>`); the main checkout asks
#     first (`git-ref-confirm`): HEAD is the new branch;
#   - with a.txt modified, Stash (`git-stash-push`) and submit: `git stash
#     list` has exactly 1 line and the tree is clean; Pop
#     (`git-stash-pop-0`): 0 lines and the change is back;
#   - Switch to main, then Delete the branch (`git-branch-delete-<name>`) and
#     confirm: `git branch` no longer lists it.
# The project and the temp dir are deleted on exit. Every naru command carries
# the dev NARU_HOME/NARU_DB.
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-git-refs-live: skipped (macOS only)"; exit 0; fi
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
printf 'a\n' > "$repo/a.txt"
printf 'b\n' > "$repo/b.txt"
g add .
g commit -q -m init
br="desk-$$"

name="desktop-git-refs-live $$"
project=$(naru_dev project create "$name" --no-git --path "$repo" | jq -r '.id')
[ -n "$project" ] || fail "could not create the throwaway project"
echo "ok: created project $project over $repo"

loki tree "$W" --depth 1 -f json >/dev/null   # the throwaway query
sleep 1

# exact <ax id>: the elements whose id is exactly <ax id>.
exact() { loki find "$W" --id "$1" -f json | jq --arg id "$1" '[.[] | select(.identifier == $id)]'; }
has_element() { [ -n "$(exact "$1" | jq -r '.[0].identifier // empty')" ]; }
# frame <ax id>: "y height" of the element, whole points.
frame() { exact "$1" | jq -r '.[0].frame | "\(.y | floor) \(.height | floor)"'; }
# reveal <ax id>: the Refs panel scrolls, and on a fresh dev dir's 712pt
# window its Stashes rows sit below the window's bottom, where a click lands
# outside it (naru task 2961). Wheel-scroll the panel until the element sits
# inside both the panel and the window (a no-op for anything outside it).
reveal() {
  local top bottom y h dy x wb
  case "$1" in git-branch-*|git-stash-*|git-worktree-*) ;; *) return 0 ;; esac
  has_element git-refs || return 0
  read -r y h <<<"$(loki windows --title Naru --pid "$PID" -f json | jq -r '.[0].frame | "\(.y | floor) \(.height | floor)"')"
  wb=$((y + h))
  for _ in $(seq 20); do
    read -r top h <<<"$(frame git-refs)"
    bottom=$((top + h))
    [ "$bottom" -le "$wb" ] || bottom=$wb
    read -r y h <<<"$(frame "$1")"
    if [ "$y" -ge "$top" ] && [ $((y + h)) -le "$bottom" ]; then return 0; fi
    # Aim the element at the panel's middle; the next pass corrects any clamp.
    dy=$((y + h / 2 - (top + bottom) / 2))
    x=$(exact git-refs | jq -r '.[0].frame | (.x + 40) | floor')
    loki wheel --window "$W" "$x" $((top + 20)) "0,$dy" >/dev/null
    sleep 0.25
  done
  fail "could not scroll $1 into view"
}
# click <ax id>: waits up to 5 s for the element, then clicks it.
click() {
  for _ in 1 2 3 4 5 6 7 8 9 10; do
    if has_element "$1"; then
      reveal "$1"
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
typ() { loki type --window "$W" "$1" >/dev/null; }
head_is() { [ "$(g symbolic-ref --short HEAD)" = "$1" ]; }
has_branch() { [ -n "$(g branch --list "$1")" ]; }
no_branch() { [ -z "$(g branch --list "$1")" ]; }
stash_lines() { g stash list | wc -l | tr -d ' '; }
stash_count_is() { [ "$(stash_lines)" = "$1" ]; }
# A write control is off ("(unavailable)") while the tab reads again after a
# write: press it only once it is live.
live() { has_element "$1" && ! label "$1" | grep -q unavailable; }
press() { wait_for 10 "$1 to be live" live "$1"; click "$1"; }
# The form's submit is off ("(unavailable)") until what is typed is fine.
submit_ready() { has_element git-form-submit && ! label git-form-submit | grep -q unavailable; }
a_is() { [ "$(cat "$repo/a.txt")" = "$1" ]; }

click "nav-project-$project"
wait_for 5 "screen-title to read the project's name" label_is screen-title "$name"
click project-tab-git
wait_for 5 "project-tab-git to read selected" label_is project-tab-git "Git (selected)"
# The panel is hidden until the header's toggle is pressed.
click git-refs-toggle
wait_for 5 "git-refs-toggle to read selected" label_is git-refs-toggle "Refs (selected)"
wait_for 5 "the main branch row" has_element git-branch-row-main
for id in git-refs git-refs-branches git-refs-stashes git-refs-worktrees; do
  has_element "$id" || fail "no $id"
done
echo "ok: the Refs panel shows (branches, stashes, worktrees), main's row is there"

# Create the branch with "Switch to it" off: it exists, HEAD stays on main.
press git-branch-new
wait_for 5 "the form" has_element git-form
typ "$br"
wait_for 5 "the submit button to be ready" submit_ready
click git-form-switch
wait_for 5 "Switch to it to read off" label_is git-form-switch "Switch to it (off)"
click git-form-submit
wait_for 5 "the form to close" gone git-form
wait_for 5 "git branch to list $br" has_branch "$br"
head_is main || fail "Create moved HEAD off main"
wait_for 5 "the $br row" has_element "git-branch-row-$br"
echo "ok: created $br through the form; HEAD stayed on main"

# A separate switch through the row: the main checkout asks first.
press "git-branch-switch-$br"
wait_for 5 "the switch confirm" has_element git-ref-confirm
[ "$(label git-ref-confirm)" = "Switch to $br?" ] || fail "the dialog reads '$(label git-ref-confirm)'"
click git-ref-confirm-confirm
wait_for 5 "HEAD to be $br" head_is "$br"
wait_for 5 "the dialog to close" gone git-ref-confirm
echo "ok: switched to $br (HEAD is $(g symbolic-ref --short HEAD))"

# Stash a modified tracked file through the form.
printf 'a changed\n' > "$repo/a.txt"
press git-stash-push
wait_for 5 "the stash form" has_element git-form
wait_for 5 "the submit button to be ready" submit_ready
click git-form-submit
wait_for 5 "git stash list to have 1 line" stash_count_is 1
g diff --quiet || fail "the tree is not clean after Stash"
a_is a || fail "a.txt is not back to its committed content after Stash"
wait_for 5 "the stash row" has_element git-stash-row-0
echo "ok: Stash made 1 stash entry and the tree is clean"

# Pop it back: 0 stashes, the change is back.
press git-stash-pop-0
wait_for 5 "git stash list to be empty" stash_count_is 0
wait_for 5 "a.txt to hold the change" a_is "a changed"
wait_for 5 "the stash row to go" gone git-stash-row-0
echo "ok: Pop left 0 stashes and a.txt is changed again"

# Back to main (the change comes along), then delete the branch (merged).
press git-branch-switch-main
wait_for 5 "the switch confirm" has_element git-ref-confirm
click git-ref-confirm-confirm
wait_for 5 "HEAD to be main" head_is main
wait_for 5 "the dialog to close" gone git-ref-confirm
press "git-branch-delete-$br"
wait_for 5 "the delete confirm" has_element git-ref-confirm
[ "$(label git-ref-confirm)" = "Delete branch $br?" ] || fail "the dialog reads '$(label git-ref-confirm)'"
click git-ref-confirm-confirm
wait_for 5 "git branch to drop $br" no_branch "$br"
wait_for 5 "the $br row to go" gone "git-branch-row-$br"
echo "ok: deleted $br (git branch: $(g branch --format='%(refname:short)' | tr '\n' ' '))"
echo "desktop-git-refs-live: PASS"
