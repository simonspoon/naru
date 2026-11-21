#!/usr/bin/env bash
# Live check of the native desktop app's Git tab worktree selector and
# working-tree list (naru task 2966, docs/desktop.md, "Git (phase 9)"). macOS
# only, needs loki, jq, git and a display. Expects the app already running via
# scripts/dev-desktop.sh (the dev env, ~/.naru-dev); pass NARU_DESKTOP_PID when
# several are running. Runs in parallel with other worktrees' runs: own
# NARU_DEV_DIR/NARU_DEV_PORT, input serialized by desktop-live-lib.sh. Never
# the real install.
#
# The only repo this touches is a fresh one under mktemp (one commit, a.txt,
# b.txt, src/x.rs, src/y.rs) with a linked worktree (`git worktree add`, branch
# lnk-<pid>) that changes a.txt, src/x.rs and src/y.rs, behind a throwaway dev
# project; the main checkout changes b.txt. Through the project's Git tab it:
#   - shows Refs and picks the linked worktree's row (`git-worktree-row-<path>`):
#     `git-branch` reads the linked branch and the list shows a.txt but not b.txt;
#   - stages a.txt (`git-stage-changes-a.txt`): `git -C <linked> diff --cached
#     --name-only` is a.txt, the main checkout has nothing staged and still
#     changes b.txt;
#   - switches to Tree (`git-wt-mode-tree`): a `git-dir-changes-src/` row;
#   - clicks x.rs, cmd-clicks y.rs: the selection bar (`git-selbar`) reads "2
#     selected"; its Stage (`git-sel-stage`) stages both in git;
#   - types into the filter (`git-files-filter`): the row that does not match
#     goes.
# NARU_LIVE_SHOT=<png> saves a screenshot of the Tree layout with the
# multi-selection and the picked worktree. The project and the temp dir are
# deleted on exit. Every naru command carries the dev NARU_HOME/NARU_DB.
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-git-worktree-live: skipped (macOS only)"; exit 0; fi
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
br="lnk-$$"
g() { git -C "$repo" -c user.name=t -c user.email=t@t -c commit.gpgsign=false "$@"; }
mkdir -p "$repo/src"
g init -q -b main
for f in a.txt b.txt src/x.rs src/y.rs; do printf '1\n' > "$repo/$f"; done
g add .
g commit -q -m init
g worktree add -q -b "$br" "$tmp/linked"
# git lists the physical path (/private/var/...).
linked=$(cd "$tmp/linked" && pwd -P)
l() { git -C "$linked" -c user.name=t -c user.email=t@t -c commit.gpgsign=false "$@"; }
for f in a.txt src/x.rs src/y.rs; do printf '2\n' > "$linked/$f"; done
printf 'main change\n' > "$repo/b.txt"

name="desktop-git-worktree-live $$"
project=$(naru_dev project create "$name" --no-git --path "$repo" | jq -r '.id')
[ -n "$project" ] || fail "could not create the throwaway project"
echo "ok: created project $project over $repo (linked worktree $linked on $br)"

loki tree "$W" --depth 1 -f json >/dev/null   # the throwaway query
sleep 1

# exact <ax id>: the elements whose id is exactly <ax id>.
exact() { loki find "$W" --id "$1" -f json | jq --arg id "$1" '[.[] | select(.identifier == $id)]'; }
has_element() { [ -n "$(exact "$1" | jq -r '.[0].identifier // empty')" ]; }
# frame <ax id>: "y height" of the element, whole points.
frame() { exact "$1" | jq -r '.[0].frame | "\(.y | floor) \(.height | floor)"'; }
# scroll_into <ax id> <container id> <top>: wheel-scrolls the container until
# the element sits between <top> and the container's bottom (and the window's).
scroll_into() {
  local top=$3 bottom y h dy x wb
  read -r y h <<<"$(loki windows --title Naru --pid "$PID" -f json | jq -r '.[0].frame | "\(.y | floor) \(.height | floor)"')"
  wb=$((y + h))
  for _ in $(seq 20); do
    read -r y h <<<"$(frame "$2")"
    bottom=$((y + h))
    [ "$bottom" -le "$wb" ] || bottom=$wb
    read -r y h <<<"$(frame "$1")"
    if [ "$y" -ge "$top" ] && [ $((y + h)) -le "$bottom" ]; then return 0; fi
    # Aim the element at the middle; the next pass corrects any clamp.
    dy=$((y + h / 2 - (top + bottom) / 2))
    x=$(exact "$2" | jq -r '.[0].frame | (.x + 40) | floor')
    loki wheel --window "$W" "$x" $((top + 20)) "0,$dy" >/dev/null
    sleep 0.25
  done
  fail "could not scroll $1 into view"
}
# reveal <ax id>: the Refs panel and the file list scroll; a click on a row
# below the window's bottom lands outside it (naru task 2961).
reveal() {
  local top h
  case "$1" in
    git-worktree-*)
      has_element git-refs || return 0
      read -r top h <<<"$(frame git-refs)"
      scroll_into "$1" git-refs "$top" ;;
    git-file-* | git-dir-* | git-stage-* | git-unstage-* | git-discard-*)
      has_element git-files || return 0
      read -r top h <<<"$(frame git-files)"
      scroll_into "$1" git-files "$top" ;;
  esac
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
# cmd_click <ax id>: a click with Command held (loki has no modifier option):
# System Events holds the key while loki clicks the element's centre.
cmd_click() {
  local x y
  for _ in 1 2 3 4 5 6 7 8 9 10; do has_element "$1" && break; sleep 0.5; done
  has_element "$1" || fail "no element $1"
  reveal "$1"
  read -r x y <<<"$(exact "$1" | jq -r '.[0].frame | "\((.x + .width / 2) | floor) \((.y + .height / 2) | floor)"')"
  ui_lock_hold || fail "no input lock"
  osascript -e 'tell application "System Events" to key down command' >/dev/null
  command loki click --pid "$PID" "$x" "$y" >/dev/null || { osascript -e 'tell application "System Events" to key up command' >/dev/null; ui_lock_release; fail "click on $1"; }
  osascript -e 'tell application "System Events" to key up command' >/dev/null
  ui_lock_release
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
label_has() { label "$1" | grep -q "$2"; }
gone() { ! has_element "$1"; }
typ() { loki type --window "$W" "$1" >/dev/null; }
# A write control is off ("(unavailable)") while the tab reads again after a
# write: press it only once it is live.
live() { has_element "$1" && ! label "$1" | grep -q unavailable; }
press() { wait_for 10 "$1 to be live" live "$1"; click "$1"; }
cached_is() { [ "$(l diff --cached --name-only | tr '\n' ' ')" = "$1 " ]; }

# A cold app on a fresh dev dir sees no outside commit for about a minute
# (core::cc::sync on the data thread, naru task 2959): wait for the project.
wait_for 120 "the project in the nav" has_element "nav-project-$project"
click "nav-project-$project"
wait_for 5 "screen-title to read the project's name" label_is screen-title "$name"
click project-tab-git
wait_for 5 "project-tab-git to read selected" label_is project-tab-git "Git (selected)"
# The main checkout first: b.txt, not a.txt.
wait_for 5 "the b.txt row" has_element git-file-changes-b.txt
has_element git-file-changes-a.txt && fail "a.txt (linked only) is listed before the pick"
click git-refs-toggle
wait_for 5 "git-refs-toggle to read selected" label_is git-refs-toggle "Refs (selected)"
wait_for 5 "the linked worktree's row" has_element "git-worktree-row-$linked"
echo "ok: the tab reads the main checkout (b.txt); the Refs panel lists the linked worktree"

# Pick the linked worktree: header, branch and list follow.
click "git-worktree-row-$linked"
wait_for 10 "the row to read selected" label_has "git-worktree-row-$linked" "(selected)"
wait_for 10 "the a.txt row" has_element git-file-changes-a.txt
wait_for 5 "git-branch to read $br" label_is git-branch "$br"
wait_for 5 "the b.txt row to go" gone git-file-changes-b.txt
echo "ok: picked the linked worktree: branch $br, a.txt listed, b.txt gone"

# A write acts there: stage a.txt.
press git-stage-changes-a.txt
wait_for 10 "git -C linked to have a.txt cached" cached_is "a.txt"
wait_for 5 "the a.txt row in Staged" has_element git-file-staged-a.txt
[ -z "$(g diff --cached --name-only)" ] || fail "the main checkout has something staged"
[ "$(g status --porcelain)" = " M b.txt" ] || fail "the main checkout changed: $(g status --porcelain)"
echo "ok: Stage acted in the linked worktree (cached: a.txt); the main checkout is untouched"

# Tree layout: a folder row.
click git-wt-mode-tree
wait_for 5 "git-wt-mode-tree to read selected" label_is git-wt-mode-tree "Tree (selected)"
wait_for 5 "the src/ folder row" has_element git-dir-changes-src/
wait_for 5 "the x.rs row" has_element git-file-changes-src/x.rs
echo "ok: Tree layout shows the src/ folder row"

# Multi-select: click x.rs, cmd-click y.rs.
click git-file-changes-src/x.rs
cmd_click git-file-changes-src/y.rs
wait_for 5 "the selection bar" has_element git-selbar
wait_for 5 "the bar to read 2 selected" label_is git-selbar "2 selected"
echo "ok: cmd-click made a 2-file selection (git-selbar: $(label git-selbar))"
if [ -n "${NARU_LIVE_SHOT:-}" ]; then
  loki screenshot --window "$W" -o "$NARU_LIVE_SHOT" >/dev/null
  echo "ok: screenshot $NARU_LIVE_SHOT"
fi

# Stage selected: both, in git.
press git-sel-stage
wait_for 10 "git -C linked to have all three cached" cached_is "a.txt src/x.rs src/y.rs"
wait_for 5 "the selection bar to go" gone git-selbar
[ -z "$(g diff --cached --name-only)" ] || fail "the main checkout has something staged"
echo "ok: Stage selected staged x.rs and y.rs in the linked worktree"

# The filter: only matching rows stay.
wait_for 5 "the y.rs row in Staged" has_element git-file-staged-src/y.rs
click git-files-filter
typ "x.rs"
wait_for 5 "the y.rs row to go" gone git-file-staged-src/y.rs
has_element git-file-staged-src/x.rs || fail "the x.rs row went with the filter"
has_element git-file-staged-a.txt && fail "the a.txt row survived the filter"
echo "ok: the filter x.rs left the x.rs row only"
echo "desktop-git-worktree-live: PASS"
