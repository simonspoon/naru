#!/usr/bin/env bash
# Live check of the native desktop app's Agent watcher hover history and
# tool-call bursts (naru task 2974, docs/desktop.md). macOS only, needs loki,
# jq, swiftc and a display. Expects the app already running via
# scripts/dev-desktop.sh (the dev env, ~/.naru-dev unless NARU_DEV_DIR) with
# `claude` on PATH; no dev serve is needed (the watcher reads core directly).
#
# NARU_WATCH_SESSION must name a running Claude Code session (one `claude
# agents --json` lists) that keeps making tool calls while this runs: run it in
# the background from that session and go on working. The script seeds a
# throwaway project with one in_progress task claimed by that session, so the
# app draws it as a job whose session is that one, opens Agent watcher and
# asserts, with real input on the real window:
#   - pointing at the job (a real mouse move, posted by a small Swift helper:
#     loki has no move) opens `watcher-hover` labelled with the task's name,
#     showing `watcher-hover-turn-0` (`asked: …` or `agent: …`), the session's
#     transcript read through `cc::session_chat`, not an empty state;
#   - pointing at Naru shows its block (Naru not live on the dev db: the
#     `Nothing said yet.` empty line), and moving off the map closes it;
#   - within NARU_WATCH_BURST_SECS (default 60) a tool call of that session
#     bursts from the job: a `watcher-chip-task-<id>-…` element appears beside
#     the job's disc (not over it), its label the chip text.
# A screenshot of the first chip goes to NARU_WATCH_SHOT when set. Everything
# it made is deleted on exit. Every naru command carries the dev NARU_HOME/NARU_DB.
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-agent-watcher-hover-live: skipped (macOS only)"; exit 0; fi
fail() { echo "FAIL: $*" >&2; exit 1; }

. "$(dirname "$0")/desktop-live-lib.sh"
naru_dev() { NARU_HOME="$DEV" NARU_DB="$DEV/naru.db" naru "$@"; }
SID="${NARU_WATCH_SESSION:-}"
[ -n "$SID" ] || fail "set NARU_WATCH_SESSION to a running Claude Code session id that makes tool calls while this runs"
PID=$(desktop_pid) || fail "naru-desktop is not running from $ROOT (scripts/dev-desktop.sh); or set NARU_DESKTOP_PID"
desktop_place "$PID"
W=$(loki windows --title Naru --pid "$PID" -f json | jq -r '.[0].window_id // empty')
[ -n "$W" ] || fail "no window titled Naru for pid $PID"

project=""
T=$(mktemp -d)
cleanup() {
  [ -n "$project" ] && naru_dev project delete "$project" >/dev/null 2>&1
  rm -rf "${T:?}"
  true
}
trap cleanup EXIT

# move <x> <y>: a real mouseMoved event at screen point (x, y).
cat >"$T/move.swift" <<'SWIFT'
import CoreGraphics
let a = CommandLine.arguments
let p = CGPoint(x: Double(a[1])!, y: Double(a[2])!)
CGEvent(mouseEventSource: nil, mouseType: .mouseMoved, mouseCursorPosition: p, mouseButton: .left)!.post(tap: .cghidEventTap)
SWIFT
swiftc -O -o "$T/move" "$T/move.swift" 2>"$T/swiftc.err" || fail "swiftc could not build the mouse-move helper: $(cat "$T/swiftc.err")"
# Other dev apps' windows may overlap this one, and only the frontmost app
# gets the move: under the input lock, a loki click on this window's own title
# bar (loki activates the pid first) brings it to the front, then the move.
move() {
  ui_lock_hold
  command loki click --pid "$PID" $((wx + 600)) $((wy + 10)) >/dev/null
  sleep 0.2
  "$T/move" "$1" "$2"
  sleep 0.1
  "$T/move" "$(($1 + 1))" "$2"
  ui_lock_release
}

name="desktop-agent-watcher-hover-live $$"
project=$(naru_dev project create "$name" --no-git | jq -r '.id')
[ -n "$project" ] || fail "could not create the throwaway project"
title="desktop-agent-watcher-hover-live running $$"
run=$(naru_dev task create --project "$project" "$title" --status in_progress | jq -r '.id')
naru_dev task claim "$run" --owner "$SID" >/dev/null
echo "ok: project $project, running #$run claimed by session $SID"

loki tree "$W" --depth 1 -f json >/dev/null   # the throwaway query
sleep 1

has() { [ -n "$(loki find "$W" --id "$1" -f json | jq -r '.[0].identifier // empty')" ]; }
# wait_for <ax id> [seconds]: up to that long (default 10 s) for the element.
wait_for() {
  for _ in $(seq 1 $((${2:-10} * 2))); do
    has "$1" && return 0
    sleep 0.5
  done
  fail "no element $1"
}
label() { loki find "$W" --id "$1" -f json | jq -r '.[0].title // empty'; }
# frame <ax id>: "x y w h" (screen points).
frame() { loki find "$W" --id "$1" -f json | jq -r '.[0].frame | "\(.x|floor) \(.y|floor) \(.width|floor) \(.height|floor)"'; }

loki click-element "$W" --id nav-agent-watcher >/dev/null
wait_for watcher
# The job carries its session once the first full read (`claude agents`) lands.
wait_for "watcher-job-task-$run" 20
read -r wx wy _ _ <<<"$(loki windows --pid "$PID" -f json | jq -r '.[0].frame // .[0].bounds | "\(.x|floor) \(.y|floor) \(.width|floor) \(.height|floor)"')"
bgx=$((wx + 40)) bgy=$((wy + 220))   # the map's empty left side, under the zoom buttons

# Point at the job: its block with the session's newest messages.
read -r jx jy jw jh <<<"$(frame "watcher-job-task-$run")"
move $((jx + jw / 2)) $((jy + jh / 2))
wait_for watcher-hover
[ "$(label watcher-hover)" = "$title" ] || fail "watcher-hover is '$(label watcher-hover)', want '$title'"
turn=""
for _ in $(seq 1 30); do
  turn=$(label watcher-hover-turn-0)
  [ -n "$turn" ] && break
  empty=$(label watcher-hover-empty)
  case "$empty" in "No transcript to show." | "Transcript unavailable.") fail "the job's hover block says '$empty': its session's transcript was not read" ;; esac
  sleep 0.5
done
[ -n "$turn" ] || fail "no watcher-hover-turn-0 within 15 s (empty line: '$(label watcher-hover-empty)')"
case "$turn" in "asked: "* | "agent: "*) ;; *) fail "watcher-hover-turn-0 is '$turn', want 'asked: …' or 'agent: …'" ;; esac
n=$(loki find "$W" --label watcher-hover-turn- -f json | jq '[.[] | select(.identifier | startswith("watcher-hover-turn-"))] | length')
[ "$n" -le 4 ] || fail "the hover block shows $n turns, want at most 4"
echo "ok: the job's hover block shows $n of its session's messages, first '${turn:0:60}…'"

# Naru: not live on the dev db, so its block has nothing said yet.
read -r nx ny nw nh <<<"$(frame watcher-naru)"
move $((nx + nw / 2)) $((ny + nh / 2))
for _ in $(seq 1 20); do
  [ "$(label watcher-hover)" = Naru ] && break
  sleep 0.25
done
[ "$(label watcher-hover)" = Naru ] || fail "pointing at Naru shows '$(label watcher-hover)', want Naru's block"
[ "$(label watcher-hover-empty)" = "Nothing said yet." ] || fail "Naru's block says '$(label watcher-hover-empty)', want 'Nothing said yet.'"
echo "ok: Naru's hover block opens (Nothing said yet.)"

move "$bgx" "$bgy"
for _ in $(seq 1 20); do
  has watcher-hover || break
  sleep 0.25
done
has watcher-hover && fail "the hover block stayed open with the pointer off every node"
echo "ok: moving off the nodes closes the block"

# A tool call of the session bursts from its job.
deadline=$(($(date +%s) + ${NARU_WATCH_BURST_SECS:-60}))
chip=""
while [ "$(date +%s)" -lt "$deadline" ]; do
  chip=$(loki find "$W" --label "watcher-chip-task-$run-" -f json |
    jq -r --arg p "watcher-chip-task-$run-" '[.[] | select(.identifier | startswith($p))] | .[0] // empty | "\(.identifier)\t\(.title)\t\(.frame.x|floor) \(.frame.width|floor)"')
  [ -n "$chip" ] && break
  sleep 0.3
done
[ -n "$chip" ] || fail "no tool-call chip left job #$run within ${NARU_WATCH_BURST_SECS:-60} s (is session $SID making tool calls?)"
# The shot 0.7 s on, when the chip is out and opaque (it is found as it starts).
if [ -n "${NARU_WATCH_SHOT:-}" ]; then sleep 0.7; loki screenshot --window "$W" -o "$NARU_WATCH_SHOT" >/dev/null; fi
IFS=$'\t' read -r cid ctext cframe <<<"$chip"
read -r cx cw <<<"$cframe"
read -r jx _ jw _ <<<"$(frame "watcher-job-task-$run")"
[ -n "$jx" ] || fail "job #$run left the map"
[ "$cx" -ge $((jx + jw)) ] || [ $((cx + cw)) -le "$jx" ] || fail "chip $cid at x $cx..$((cx + cw)) overlaps the job's disc $jx..$((jx + jw))"
[ -n "$ctext" ] || fail "chip $cid has no text"
echo "ok: a tool call burst from job #$run: '$ctext' ($cid), beside the disc"
echo "desktop-agent-watcher-hover-live: PASS"
