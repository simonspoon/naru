#!/usr/bin/env bash
# Live check of the native desktop app's inbox and knowledge base (naru task
# 2895, docs/desktop.md). macOS only, needs loki and a display. Expects the
# app already running via scripts/dev-desktop.sh (the dev env, ~/.naru-dev).
# Runs in parallel with other worktrees' runs: own NARU_DEV_DIR/NARU_DEV_PORT,
# input serialized by desktop-live-lib.sh.
#
# Inbox: files a throwaway item from a throwaway project's task, opens Inbox,
# the item and clicks `inbox-archive`, then asserts `naru inbox list` shows the
# item archived within 2 s. KB: writes a throwaway note with two headings (and
# a `#` line inside a code fence) under the dev kb, opens Knowledge base and
# the note, and asserts `kb-heading-1` / `kb-heading-2` carry the two heading
# texts and there is no `kb-heading-3`. Everything it made is removed on exit.
# Every naru command carries the dev NARU_HOME/NARU_DB.
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-inbox-live: skipped (macOS only)"; exit 0; fi
fail() { echo "FAIL: $*" >&2; exit 1; }

. "$(dirname "$0")/desktop-live-lib.sh"
naru_dev() { NARU_HOME="$DEV" NARU_DB="$DEV/naru.db" naru "$@"; }
PID=$(desktop_pid) || fail "naru-desktop is not running from $ROOT (scripts/dev-desktop.sh); or set NARU_DESKTOP_PID"
desktop_place "$PID"
W=$(loki windows --title Naru --pid "$PID" -f json | jq -r '.[0].window_id // empty')
[ -n "$W" ] || fail "no window titled Naru for pid $PID"

topic="desktop-live-$$"
note_dir="$DEV/kb/topics/$topic"
project="" item=""
cleanup() {
  [ -n "$item" ] && naru_dev inbox delete "$item" >/dev/null 2>&1
  [ -n "$project" ] && naru_dev project delete "$project" >/dev/null 2>&1
  rm -rf "${note_dir:?}"
  true
}
trap cleanup EXIT

project=$(naru_dev project create "desktop-inbox-live $$" --no-git | jq -r '.id')
[ -n "$project" ] || fail "could not create the throwaway project"
task=$(naru_dev task create "desktop-inbox-live origin $$" --project "$project" | jq -r '.id')
item=$(naru_dev inbox add --task "$task" --kind change-request --author desktop-inbox-live "desktop-inbox-live item $$" | jq -r '.id')
[ -n "$item" ] || fail "could not file the throwaway inbox item"
echo "ok: filed inbox item $item"

mkdir -p "$note_dir"
cat > "$note_dir/headings.md" <<NOTE
---
title: desktop-inbox-live note $$
tags: live
updated: 2099-01-01T00:00:00Z
---
Intro line.

# First heading $$

Some text.

\`\`\`
# not a heading
\`\`\`

## Second heading $$

- item
NOTE

loki tree "$W" --depth 1 -f json >/dev/null   # the throwaway query
sleep 1

# click <ax id>: waits up to 5 s for the element, then clicks it.
click() {
  for _ in 1 2 3 4 5 6 7 8 9 10; do
    if [ -n "$(loki find "$W" --id "$1" -f json | jq -r '.[0].identifier // empty')" ]; then
      case "$1" in kb-*) reveal_in kb "$1" ;; esac
      loki click-element "$W" --id "$1" >/dev/null && return 0
    fi
    sleep 0.5
  done
  fail "no element $1"
}
# label <ax id>: the element's title (its aria label).
label() { loki find "$W" --id "$1" -f json | jq -r '.[0].title // empty'; }

click nav-inbox
click inbox-tab-new
click "inbox-item-$item"
click inbox-archive
got=""
for _ in 1 2 3 4; do
  got=$(naru_dev inbox list | jq -r --argjson id "$item" '.[] | select(.id == $id) | .archived_at // empty')
  [ -n "$got" ] && break
  sleep 0.5
done
[ -n "$got" ] || fail "naru inbox list does not show item $item archived 2 s after clicking inbox-archive"
echo "ok: clicking archive moved item $item to archived in naru inbox list ($got)"
click inbox-tab-archived
click "inbox-item-$item"   # it is in the Archived view
echo "ok: item $item is in the Archived view"

click nav-kb
click kb-refresh
click "kb-note-topics/$topic/headings.md"
click kb-heading-1
[ "$(label kb-heading-1)" = "First heading $$" ] || fail "kb-heading-1 reads '$(label kb-heading-1)'"
[ "$(label kb-heading-2)" = "Second heading $$" ] || fail "kb-heading-2 reads '$(label kb-heading-2)'"
[ -z "$(loki find "$W" --id kb-heading-3 -f json | jq -r '.[0].identifier // empty')" ] || fail "a fenced # line became kb-heading-3"
echo "ok: the note renders its two headings"
click kb-back
echo "desktop-inbox-live: PASS"
