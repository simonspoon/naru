#!/usr/bin/env bash
# Live check that a following Chat transcript keeps its newest turn in view
# when the transcript shrinks under it (naru task 3009, docs/desktop.md "The
# Chat panel"). macOS only, needs loki, curl and a display. Expects the app
# already running via scripts/dev-desktop.sh (the dev env, ~/.naru-dev) and
# the dev serve on :7771. Never the real install. No audio device is opened.
#
# Starts a throwaway session, posts 24 long turns, opens the Chat panel and
# asserts the newest turn is inside the transcript (`live-turns`); then makes
# the window 250 points shorter and asserts the newest turn is still inside
# the transcript and no "Jump to latest" pill shows (before the fix the end
# stayed where it was and slid below the fold). The window size is put back
# and the session ended on exit.
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-chat-follow-live: skipped (macOS only)"; exit 0; fi
fail() { echo "FAIL: $*" >&2; exit 1; }

. "$(dirname "$0")/desktop-live-lib.sh"
[ "$((10#$PORT))" != 7777 ] || fail "refusing port 7777 (the real install's)"
case "$DEV" in
  "$HOME/.naru"|"$HOME/.naru/"*|"$HOME/.mesa"|"$HOME/.mesa/"*|"$HOME/Library/Application Support/naru"*|"$HOME/Library/Application Support/Naru"*|"$HOME/Library/Application Support/mesa"*)
    echo "FAIL: refusing NARU_DEV_DIR=$DEV (the real install's data)" >&2; exit 1 ;;
esac
naru_dev() { NARU_HOME="$DEV" NARU_DB="$DEV/naru.db" naru "$@"; }
SERVE="http://127.0.0.1:$PORT"

PID=$(desktop_pid) || fail "naru-desktop is not running from $ROOT (scripts/dev-desktop.sh); or set NARU_DESKTOP_PID"
desktop_place "$PID"
W=$(loki windows --title Naru --pid "$PID" -f json | jq -r '.[0].window_id // empty')
[ -n "$W" ] || fail "no window titled Naru for pid $PID"
read -r WW WH < <(loki windows --title Naru --pid "$PID" -f json | jq -r '.[0].frame | "\(.width|floor) \(.height|floor)"')

started=""
cleanup() {
  NARU_DESKTOP_SIZE="${WW}x${WH}" desktop_place "$PID" >/dev/null 2>&1 || true
  [ -n "$started" ] && naru_dev live stop >/dev/null 2>&1
  true
}
trap cleanup EXIT

frame() { loki find "$W" --id "$1" -f json | jq -r '.[0].frame // empty | "\(.x) \(.y) \(.width) \(.height)"'; }
has_element() { [ -n "$(loki find "$W" --id "$1" -f json | jq -r '.[0].identifier // empty')" ]; }
wait_for() {
  local secs=$1 what=$2; shift 2
  for _ in $(seq 1 $((secs * 2))); do "$@" && return 0; sleep 0.5; done
  fail "timed out after ${secs}s waiting for $what"
}
in_transcript() {
  local t l
  t=$(frame live-turns); l=$(frame "live-turn-$1")
  [ -n "$t" ] && [ -n "$l" ] || return 1
  python3 - "$t" "$l" <<'PY'
import sys
tx, ty, tw, th = map(float, sys.argv[1].split())
lx, ly, lw, lh = map(float, sys.argv[2].split())
sys.exit(0 if ly >= ty - 1 and ly + lh <= ty + th + 1 else 1)
PY
}

[ "$(naru_dev live status | jq -r '.id // empty')" = "" ] || fail "a live session is already running on the dev db; end it first"
started=1
naru_dev live start --no-agent >/dev/null
long="a long line of words that wraps across several lines in a narrow chat panel"
for i in $(seq 1 24); do
  if [ $((i % 2)) = 1 ]; then
    curl -fsS -X POST "$SERVE/api/live/utterance" -H 'Content-Type: application/json' \
      -d "{\"text\":\"follow check turn $i, $long\"}" >/dev/null
  else
    naru_dev live say --quiet "follow check turn $i, $long, $long" >/dev/null
  fi
done
last=$(curl -fsS "$SERVE/api/live" | jq -r '.turns | last | .id')
echo "ok: posted 24 turns"

if ! has_element dock-panel-chat; then
  read -r x y w h <<<"$(frame layout-talk)"
  loki click --pid "$PID" "$(python3 -c "print(int($x + $w / 2))")" "$(python3 -c "print(int($y + $h / 2))")" >/dev/null
fi
wait_for 15 "the Chat panel" has_element dock-panel-chat
wait_for 15 "the newest turn ($last) on screen" in_transcript "$last"
echo "ok: the newest turn is in the transcript ($(frame live-turns) / $(frame "live-turn-$last"))"

NARU_DESKTOP_SIZE="${WW}x$((WH - 250))" desktop_place "$PID"
sleep 1.5
in_transcript "$last" || fail "after the window shrank the newest turn left the transcript ($(frame live-turns) / $(frame "live-turn-$last"))"
has_element live-jump-latest && fail "after the window shrank the transcript stopped following (the pill shows)"
echo "ok: the window 250 points shorter, the newest turn stays in view ($(frame live-turns) / $(frame "live-turn-$last"))"
echo "PASS"
