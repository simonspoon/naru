#!/usr/bin/env bash
# Live check of the native desktop app's inbox read-aloud (naru task 2994,
# docs/desktop.md). macOS only, needs loki, a display, the dev serve AND the
# dev naru-audio daemon (scripts/dev-audio.sh, :7871) for real synthesis, and
# the app already running via scripts/dev-desktop.sh. A debug build plays only
# on "BlackHole 2ch" (devices.rs), so nothing reaches the speakers.
#
# Files a throwaway item, opens Inbox, presses `inbox-speak-<id>` and asserts
# the row goes pending → sounding (label "stop reading this item", the
# `inbox-rewind` / `inbox-pause` transport appear), that hearing it marked it
# read in `naru inbox list`, that pause flips to "resume reading" and back,
# rewind answers, and stop removes the transport (the read item leaves New). Then "read all aloud"
# (`inbox-readall`) starts the run and its stop ends it. Removes what it made.
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-inbox-speech-live: skipped (macOS only)"; exit 0; fi
fail() { echo "FAIL: $*" >&2; exit 1; }

. "$(dirname "$0")/desktop-live-lib.sh"
naru_dev() { NARU_HOME="$DEV" NARU_DB="$DEV/naru.db" naru "$@"; }
PID=$(desktop_pid) || fail "naru-desktop is not running from $ROOT (scripts/dev-desktop.sh); or set NARU_DESKTOP_PID"
desktop_place "$PID"
W=$(loki windows --title Naru --pid "$PID" -f json | jq -r '.[0].window_id // empty')
[ -n "$W" ] || fail "no window titled Naru for pid $PID"
audio_lock_hold

project="" item=""
cleanup() {
  [ -n "$item" ] && naru_dev inbox delete "$item" >/dev/null 2>&1
  [ -n "$project" ] && naru_dev project delete "$project" >/dev/null 2>&1
  audio_lock_release
  true
}
trap cleanup EXIT

project=$(naru_dev project create "desktop-inbox-speech-live $$" --no-git | jq -r '.id')
task=$(naru_dev task create "desktop-inbox-speech-live origin $$" --project "$project" | jq -r '.id')
item=$(naru_dev inbox add --task "$task" --kind change-request --author desktop-inbox-speech-live \
  "This is a throwaway inbox item, read aloud by the desktop live check. It runs long enough to pause, rewind and resume it before it ends, so the transport can be driven while it sounds." | jq -r '.id')
[ -n "$item" ] || fail "could not file the throwaway inbox item"
echo "ok: filed inbox item $item"

loki tree "$W" --depth 1 -f json >/dev/null
sleep 1
present() { [ -n "$(loki find "$W" --id "$1" -f json | jq -r '.[0].identifier // empty')" ]; }
label() { loki find "$W" --id "$1" -f json | jq -r '.[0].title // empty'; }
# wait_for <seconds> <description> <command…>
wait_for() {
  local n=$(($1 * 2)) what=$2; shift 2
  for _ in $(seq 1 "$n"); do "$@" && return 0; sleep 0.5; done
  fail "timed out waiting for $what"
}
click() { wait_for 5 "element $1" present "$1"; loki click-element "$W" --id "$1" >/dev/null; }
label_is() { [ "$(label "$1")" = "$2" ]; }
read_mark() { [ -n "$(naru_dev inbox list | jq -r --argjson id "$item" '.[] | select(.id == $id) | .read_at // empty')" ]; }
absent() { ! present "$1"; }

click nav-inbox
click inbox-tab-new
label_is "inbox-speak-$item" "read this item aloud" || fail "the row's button reads '$(label "inbox-speak-$item")'"
click "inbox-speak-$item"
label_is "inbox-speak-$item" "stop reading this item" || fail "after the press the button reads '$(label "inbox-speak-$item")'"
echo "ok: pressed play; the button now stops"
wait_for 60 "the item to sound (inbox-pause)" present inbox-pause
present inbox-rewind || fail "no rewind while sounding"
label_is inbox-rewind "go back 10 seconds" || fail "rewind reads '$(label inbox-rewind)'"
echo "ok: sounding, with rewind and pause"
wait_for 5 "the read mark" read_mark
echo "ok: hearing it marked item $item read"
click inbox-pause
wait_for 3 "resume reading" label_is inbox-pause "resume reading"
click inbox-rewind
click inbox-pause
wait_for 3 "pause reading" label_is inbox-pause "pause reading"
echo "ok: pause, rewind, resume"
click "inbox-speak-$item"
wait_for 3 "the transport to go" absent inbox-pause
# Heard, so read, and no longer held on New once stopped (the web's rule).
wait_for 5 "the read item to leave New" absent "inbox-item-$item"
echo "ok: stopped; the read item left New"

# Read all: the item is read now, so file a fresh unread one for the run.
naru_dev inbox delete "$item" >/dev/null
item=$(naru_dev inbox add --task "$task" --kind change-request --author desktop-inbox-speech-live \
  "A second throwaway item, for the read all run." | jq -r '.id')
wait_for 10 "the read-all button" present inbox-readall
label_is inbox-readall "read every new item aloud, oldest first" || fail "read all reads '$(label inbox-readall)'"
click inbox-readall
label_is inbox-readall "stop reading the inbox" || fail "a running read all reads '$(label inbox-readall)'"
click inbox-readall
wait_for 3 "the run to stop" absent inbox-pause
echo "ok: read all starts and stops"
echo "desktop-inbox-speech-live: PASS"
