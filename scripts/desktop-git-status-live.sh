#!/usr/bin/env bash
# Live check of the native desktop app's project Git tab (naru task 2928,
# docs/desktop.md, "Git (phase 9)"). macOS only, needs loki, jq, git and a
# display. Expects the app already running via scripts/dev-desktop.sh (the dev
# env, ~/.naru-dev); pass NARU_DESKTOP_PID when several are running. Runs in
# parallel with other worktrees' runs: own NARU_DEV_DIR/NARU_DEV_PORT, input
# serialized by desktop-live-lib.sh. Never the real install.
#
# Discard is destructive: the only repo this touches is a fresh one under
# mktemp, made here. Creates a throwaway dev project over it, with one
# modified (a.txt) and one untracked (new.txt) file, then asserts:
#   - the project's tab row switches to Git (`project-tab-git` reads
#     "(selected)");
#   - exactly two `git-file-*` rows: `git-file-changes-a.txt` and
#     `git-file-untracked-new.txt`;
#   - Stage on a.txt -> `git status --porcelain` shows it staged within 2 s,
#     and its row moves to `git-file-staged-a.txt`;
#   - Delete on new.txt opens `git-confirm`; Cancel keeps the file;
#     confirmed, it is gone and the working tree is clean (nothing unstaged,
#     nothing untracked; the staged a.txt stays staged).
# The project and the temp dir are deleted on exit. Every naru command carries
# the dev NARU_HOME/NARU_DB.
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-git-status-live: skipped (macOS only)"; exit 0; fi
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
printf 'a changed\n' > "$repo/a.txt"
printf 'new\n' > "$repo/new.txt"
[ "$(g status --porcelain)" = "$(printf ' M a.txt\n?? new.txt')" ] || fail "the fixture is not 1 modified + 1 untracked"

name="desktop-git-status-live $$"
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
# The git-file rows on screen, sorted.
rows() {
  loki find "$W" --label 'git-file-' -f json \
    | jq -r '[.[].identifier | select(startswith("git-file-"))] | sort | join(" ")'
}
staged_a() { g status --porcelain | grep -qx 'M  a.txt'; }
# Nothing unstaged and nothing untracked.
tree_clean() { g diff --quiet && [ -z "$(g ls-files --others --exclude-standard)" ]; }

click "nav-project-$project"
wait_for 5 "screen-title to read the project's name" label_is screen-title "$name"
click project-tab-git
wait_for 5 "project-tab-git to read selected" label_is project-tab-git "Git (selected)"
wait_for 5 "the a.txt row" has_element git-file-changes-a.txt
wait_for 5 "the new.txt row" has_element git-file-untracked-new.txt
got=$(rows)
[ "$got" = "git-file-changes-a.txt git-file-untracked-new.txt" ] || fail "rows are '$got'"
echo "ok: 2 git-file rows, a.txt in Changes and new.txt in Untracked"

# Stage a.txt: git agrees within 2 s.
click git-stage-changes-a.txt
wait_for 2 "git status to show a.txt staged" staged_a
wait_for 5 "the a.txt row to move to Staged" has_element git-file-staged-a.txt
echo "ok: staged a.txt ($(g status --porcelain | tr '\n' ';'))"

# Delete new.txt asks first; Cancel keeps it.
click git-discard-untracked-new.txt
wait_for 5 "the confirm dialog" has_element git-confirm
[ "$(label git-confirm)" = "Delete untracked file?" ] || fail "the dialog reads '$(label git-confirm)'"
click git-confirm-cancel
wait_for 5 "the dialog to close" gone git-confirm
[ -f "$repo/new.txt" ] || fail "Cancel deleted new.txt"
echo "ok: Cancel kept new.txt"

# Confirmed, it is deleted and the working tree is clean.
click git-discard-untracked-new.txt
wait_for 5 "the confirm dialog" has_element git-confirm-confirm
click git-confirm-confirm
wait_for 5 "the working tree to be clean" tree_clean
wait_for 5 "the new.txt row to go" gone git-file-untracked-new.txt
staged_a || fail "a.txt is no longer staged: $(g status --porcelain)"
echo "ok: discarded new.txt; working tree clean, a.txt still staged"
echo "desktop-git-status-live: PASS"
