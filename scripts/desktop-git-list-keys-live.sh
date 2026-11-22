#!/usr/bin/env bash
# Live check of the native desktop app's Git tab list keys (naru task 3000,
# docs/desktop.md, "Git (phase 9)", Keys sheet). macOS only, needs loki, jq,
# git and a display. Expects the app already running via scripts/dev-desktop.sh
# (the dev env, NARU_DEV_DIR / NARU_DEV_PORT for a run of your own); pass
# NARU_DESKTOP_PID when several are running. Never the real install.
#
# Creates a throwaway dev project over a fresh repo under mktemp (two commits;
# a.txt and b.txt modified, new.txt untracked), opens its Git tab and drives
# only the keyboard (the cursor is a ring, not in the accessibility tree, so
# each step is asserted through what Enter / Escape then open):
#   - j j j puts the cursor on b.txt (header, a.txt, b.txt); Enter opens its
#     diff (`git-diff` "Diff of b.txt ...") and Escape closes it (git-diff-empty);
#   - ] ] opens a.txt then b.txt, [ back to a.txt;
#   - / focuses the files filter: typing b hides a.txt's row; Escape hands
#     focus back to the list, where j + Enter opens b.txt again;
#   - History: j on the log, Enter opens the newest commit (git-history-detail)
#     with the cursor on its first file, Escape closes the commit again.
# The input lock is held across each key sequence (kb: hold it between inputs).
# NARU_LIVE_SHOT=<png> saves a screenshot at the end. The project and the temp
# dir are deleted on exit. Every naru command carries the dev NARU_HOME/NARU_DB.
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-git-list-keys-live: skipped (macOS only)"; exit 0; fi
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
  ui_lock_release 2>/dev/null || true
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
printf 'a two\n' > "$repo/a.txt"
g add .
g commit -q -m second
printf 'a changed\n' > "$repo/a.txt"
printf 'b changed\n' > "$repo/b.txt"
printf 'new\n' > "$repo/new.txt"

name="desktop-git-list-keys-live $$"
project=$(naru_dev project create "$name" --no-git --path "$repo" | jq -r '.id')
[ -n "$project" ] || fail "could not create the throwaway project"
echo "ok: created project $project over $repo"

loki tree "$W" --depth 1 -f json >/dev/null   # the throwaway query
sleep 1

exact() { loki find "$W" --id "$1" -f json | jq --arg id "$1" '[.[] | select(.identifier == $id)]'; }
has_element() { [ -n "$(exact "$1" | jq -r '.[0].identifier // empty')" ]; }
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
wait_for() {
  local secs=$1 what=$2; shift 2
  local n=$((secs * 4))
  for _ in $(seq "$n"); do
    "$@" && return 0
    sleep 0.25
  done
  fail "$what (not within ${secs} s)"
}
gone() { ! has_element "$1"; }
diff_of() { case "$(label git-diff)" in "Diff of $1 "*) return 0 ;; *) return 1 ;; esac; }
# key <name>: a named key (escape, enter); ch <text>: printable characters.
key() { loki key --window "$W" "$1" >/dev/null; }
ch() { loki type --window "$W" "$1" >/dev/null; }

wait_for 120 "the project in the nav" has_element "nav-project-$project"
click "nav-project-$project"
click project-tab-git
wait_for 10 "the changed files" has_element git-file-untracked-new.txt

# Working tree. The click leaves focus on the Git screen.
click git-branch
ui_lock_hold
ch j; ch j; ch j
key enter
wait_for 5 "b.txt's diff after j j j Enter" diff_of b.txt
echo "ok: j j j then Enter opens b.txt"
key escape
wait_for 5 "Escape to close the diff" has_element git-diff-empty
echo "ok: Escape closes the diff"

ch "]"
wait_for 5 "] to open a.txt" diff_of a.txt
ch "]"
wait_for 5 "] to open b.txt" diff_of b.txt
ch "["
wait_for 5 "[ to open a.txt" diff_of a.txt
echo "ok: ] ] [ open a.txt, b.txt, a.txt"
ui_lock_release

# / and the files filter.
key escape 2>/dev/null || true
click git-branch
ui_lock_hold
ch "/"
ch "b"
wait_for 5 "the filter to hide a.txt" gone git-file-changes-a.txt
has_element git-file-changes-b.txt || fail "b.txt's row is gone under the filter b"
key escape
ch j; ch j
key enter
wait_for 5 "b.txt's diff from the filtered list" diff_of b.txt
echo "ok: / types into the filter, Escape hands focus to the list"
ui_lock_release

# History.
click git-mode-history
newest=$(g log -1 --format=%H)
wait_for 10 "the newest commit row" has_element "git-commit-$newest"
click git-history
ui_lock_hold
ch j
key enter
wait_for 5 "the commit's detail" has_element git-history-detail
wait_for 5 "its first file row" has_element git-history-file-a.txt
echo "ok: j then Enter opens the newest commit"
key escape
wait_for 5 "Escape to close the commit" gone git-history-detail
echo "ok: Escape closes the commit"
ui_lock_release

if [ -n "${NARU_LIVE_SHOT:-}" ]; then loki screenshot --window "$W" --output "$NARU_LIVE_SHOT" >/dev/null; fi
echo "desktop-git-list-keys-live: PASS"
