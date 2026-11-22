#!/usr/bin/env bash
# Live check of the inbox and knowledge base polish (naru task 2945,
# crates/naru-desktop/VISUAL.md section "Inbox + KB"). macOS only, needs loki,
# khora, jq, sips and a display. Expects the app already running via
# scripts/dev-desktop.sh (the dev env, ~/.naru-dev) and the dev serve on :7771
# (scripts/dev-env.sh). Runs in parallel with other worktrees' runs: own
# NARU_DEV_DIR/NARU_DEV_PORT, input serialized by desktop-live-lib.sh. Never
# the real install: it refuses :7777.
#
# On a throwaway project with one task, two inbox items naming it (an unread
# task summary and a read change request) and one kb note in its own topic, it
# re-takes the group's web/native pairs, the web viewport set to the native
# window's size at its pixel ratio and the same theme:
#   <out>/dark/inbox-{native,web}.png, inbox--open, inbox--kb, inbox--kb-note
#   <out>/light/inbox-{native,web}.png (the Read view), inbox--kb
# <out> is $NARU_AUDIT_OUT or $TMPDIR/naru-polish-inbox-kb; screenshots never
# go in the repo. Along the way it asserts what the polish must keep: the
# three view tabs and their labels, both items in their views, an item opening
# to its body and actions and closing again, the kb's topic chips, the note
# row, the note page's title and its way back. The theme in force before the
# run is put back, and the project, items and note are deleted, on exit. Every
# naru command carries the dev NARU_HOME/NARU_DB.
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-polish-inbox-kb-live: skipped (macOS only)"; exit 0; fi
fail() { echo "FAIL: $*" >&2; exit 1; }

. "$(dirname "$0")/desktop-live-lib.sh"
[ "$((10#$PORT))" != 7777 ] || fail "refusing port 7777 (the real install's)"
SERVE="http://127.0.0.1:$PORT"
OUT="${NARU_AUDIT_OUT:-${TMPDIR:-/tmp}/naru-polish-inbox-kb}"
SETTLE="${NARU_AUDIT_SETTLE:-1.5}"
naru_dev() { NARU_HOME="$DEV" NARU_DB="$DEV/naru.db" naru "$@"; }

PID=$(desktop_pid) || fail "naru-desktop is not running from $ROOT (scripts/dev-desktop.sh); or set NARU_DESKTOP_PID"
desktop_place "$PID"
W=$(loki windows --title Naru --pid "$PID" -f json | jq -r '.[0].window_id // empty')
[ -n "$W" ] || fail "no window titled Naru for pid $PID"
curl -fsS "$SERVE/api/projects" >/dev/null || fail "dev serve is not answering at $SERVE"

# The web viewport is the native window's size (points) at its pixel ratio.
read -r WW WH < <(loki windows --pid "$PID" -f json | jq -r --argjson w "$W" '.[] | select(.window_id == $w) | .frame | "\(.width | floor) \(.height | floor)"') || fail "no frame for window $W"
mkdir -p "$OUT"
loki screenshot --window "$W" -o "$OUT/.probe.png" >/dev/null
px=$(sips -g pixelWidth "$OUT/.probe.png" | awk '/pixelWidth/ {print $2}')
DPR=$(( (px + WW / 2) / WW ))
[ "$DPR" -ge 1 ] || DPR=1
rm -f "$OUT/.probe.png"

prev_theme=$(jq -r '.appearance.theme // "system"' "$DEV/config.json" 2>/dev/null || echo system)
[ -n "$prev_theme" ] || prev_theme=system
topic="polish-inbox-kb-$$"
note_dir="$DEV/kb/topics/$topic"
note="topics/$topic/checklist.md"
project="" summary="" request="" S=""
cleanup() {
  [ -n "$S" ] && khora kill "$S" >/dev/null 2>&1
  [ -n "$summary" ] && naru_dev inbox delete "$summary" >/dev/null 2>&1
  [ -n "$request" ] && naru_dev inbox delete "$request" >/dev/null 2>&1
  [ -n "$project" ] && naru_dev project delete "$project" >/dev/null 2>&1
  rm -rf "${note_dir:?}"
  naru_dev theme use "$prev_theme" >/dev/null 2>&1
  true
}
trap cleanup EXIT

# --- Seed ----------------------------------------------------------------------
project=$(naru_dev project create "Inbox polish $$" --no-git | jq -r '.id')
[ -n "$project" ] || fail "could not create the throwaway project"
task=$(naru_dev task create "Draft the onboarding checklist" --project "$project" | jq -r '.id')
request=$(naru_dev inbox add --task "$task" --kind change-request --author polish-live $'The board\'s tag chips look cramped on narrow windows.\n\nGive them a little more room.' | jq -r '.id')
naru_dev inbox read "$request" >/dev/null
summary=$(naru_dev inbox add --task "$task" --kind task-summary --author polish-live $'Drafted the onboarding checklist: install, first project, and the board.\n\n- install\n- first project\n- the board' | jq -r '.id')
[ -n "$summary" ] && [ -n "$request" ] || fail "could not file the inbox items"
mkdir -p "$note_dir"
today=$(date -u +%Y-%m-%dT%H:%M:%SZ)
cat > "$note_dir/checklist.md" <<NOTE
---
title: Onboarding checklist conventions
tags: docs, ux
updated: $today
---
How the onboarding checklist is laid out.

# Sections

Install, first project, the board.
NOTE
echo "ok: seeded project $project, inbox items $summary/$request, note $note; window ${WW}x${WH} @${DPR}x"

# --- Drivers -------------------------------------------------------------------
S=$(khora launch --window-size "${WW}x${WH}" -f json | jq -r '.session_id // .id // empty')
[ -n "$S" ] || fail "khora launch gave no session"
khora set-viewport "$S" "${WW}x${WH}" "$DPR" >/dev/null

loki tree "$W" --depth 1 -f json >/dev/null   # the throwaway query
sleep 1
element() { loki find "$W" --id "$1" -f json | jq -c '.[0] // empty'; }
has_element() { [ -n "$(element "$1")" ]; }
no_element() { ! has_element "$1"; }
# click <ax id>: waits up to 5 s for the element, then clicks it.
click() {
  for _ in $(seq 20); do
    if has_element "$1"; then
      case "$1" in kb-*) reveal_in kb "$1" ;; esac
      loki click-element "$W" --id "$1" >/dev/null && return 0
    fi
    sleep 0.25
  done
  fail "no element $1"
}
# wait_for <what> <command...>: polls for 5 s.
wait_for() {
  local what=$1; shift
  for _ in $(seq 20); do "$@" && return 0; sleep 0.25; done
  fail "$what (not within 5 s)"
}
label() { element "$1" | jq -r '.title // empty'; }
web() { khora navigate "$S" "$SERVE/#$1" >/dev/null; }
reload_web() { khora navigate "$S" about:blank >/dev/null; khora navigate --no-cache "$S" "$SERVE/#/" >/dev/null; sleep 2; }

dir=""
shots=0
# snap <shot>: the native window and the web viewport, after $SETTLE.
snap() {
  sleep "$SETTLE"
  loki screenshot --window "$W" -o "$dir/$1-native.png" >/dev/null
  khora screenshot "$S" --viewport -o "$dir/$1-web.png" >/dev/null
  [ -s "$dir/$1-native.png" ] && [ -s "$dir/$1-web.png" ] || fail "shot $1 is missing an image"
  shots=$((shots + 1))
  echo "ok: $dir/$1-{native,web}.png"
}
inbox_new() { click nav-inbox; click inbox-tab-new; wait_for "item $summary in New" has_element "inbox-item-$summary"; }
kb_list() { click nav-kb; wait_for "the kb list" has_element kb-refresh; click kb-refresh; wait_for "note $note" has_element "kb-note-$note"; }

# --- Dark: the pairs, and what the polish must keep ----------------------------
naru_dev theme use dark >/dev/null
dir="$OUT/dark"
rm -rf "${dir:?}"
mkdir -p "$dir"
reload_web
sleep 1   # the app re-reads the theme on its next Changes

inbox_new
for v in new:New read:Read archived:Archived; do
  [ "$(label "inbox-tab-${v%%:*}")" = "${v#*:}" ] || fail "inbox-tab-${v%%:*} reads '$(label "inbox-tab-${v%%:*}")', want ${v#*:}"
done
no_element "inbox-item-$request" || fail "the read item $request shows in New"
echo "ok: three view tabs; the unread item in New"
web /inbox
snap inbox

click "inbox-item-$summary"
wait_for "the open item's actions" has_element inbox-archive
for id in inbox-assign inbox-delete; do
  has_element "$id" || fail "the open item has no $id"
done
snap inbox--open
sleep 3   # held open past the 3 s read dwell, so it is read when closed
click "inbox-item-$summary"
wait_for "the item to close" no_element inbox-archive
echo "ok: the item opens to its body and actions and closes"

click inbox-tab-read
wait_for "item $request in Read" has_element "inbox-item-$request"
wait_for "item $summary in Read after the dwell" has_element "inbox-item-$summary"
echo "ok: both items in Read (the opened one read by the dwell)"

kb_list
no_element kb-topic-all || fail "the web has no All chip"
click "kb-topic-$topic"
wait_for "note $note under its topic" has_element "kb-drill-note-$note"
click kb-drill-close
wait_for "the drill-down to close" no_element "kb-drill-note-$note"
echo "ok: topic chips and the note row"
web /kb
snap inbox--kb

click "kb-note-$note"
wait_for "the note page" has_element kb-note-title
[ "$(label kb-note-title)" = "Onboarding checklist conventions" ] || fail "kb-note-title reads '$(label kb-note-title)'"
[ "$(label kb-heading-1)" = Sections ] || fail "kb-heading-1 reads '$(label kb-heading-1)'"
web "/kb/topics/$topic/checklist.md"
snap inbox--kb-note
click kb-back
wait_for "the list again" has_element "kb-note-$note"
echo "ok: the note page opens with its title and heading and goes back"

# --- Light spot-check ----------------------------------------------------------
naru_dev theme use light >/dev/null
dir="$OUT/light"
rm -rf "${dir:?}"
mkdir -p "$dir"
reload_web
sleep 1
click nav-inbox
click inbox-tab-read
wait_for "item $summary in Read" has_element "inbox-item-$summary"
web /inbox/read
snap inbox
kb_list
web /kb
snap inbox--kb

echo "desktop-polish-inbox-kb-live: PASS ($shots pairs in $OUT)"
