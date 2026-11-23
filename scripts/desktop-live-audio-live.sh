#!/usr/bin/env bash
# Live check of the native desktop app's live audio (naru task 2896 part B,
# docs/desktop.md). macOS only, needs loki, a display and the BlackHole 2ch
# loopback device. Expects the dev environment up: the app via
# scripts/dev-desktop.sh (a debug build, which opens ONLY "BlackHole 2ch" for
# input and output), `naru serve` on :7771 and naru-audio on :7871 with its
# speech models. Runs in parallel with other worktrees' runs: own
# NARU_DEV_DIR/NARU_DEV_PORT, input serialized by desktop-live-lib.sh. Never
# the real mic or speakers: without BlackHole 2ch this FAILs, it does not fall
# back to the defaults.
#
# Starts a throwaway session (`naru live start --no-agent`), opens Live, presses
# Join (`live-join` reads "joined"), then
#   1. `naru live say` a Naru turn: asserts it gets `played_at` within 40 s and
#      its `live-turn-<id>` row reaches the full text;
#   2. `say -a "BlackHole 2ch"` a sentence: asserts a user turn containing it
#      (roughly: one of its words) lands in the conversation within 40 s;
#   3. `say`s a sentence in two halves with a pause: asserts one user turn
#      holds both (task 3011; PAUSE_SECS, default 1.5);
#   4. presses Leave: `live-join` reads "not joined".
# Needs a speech section in the dev config ($DEV/config.json, e.g. {"speech":
# {"model":"kokoro-v1.0","voice":"bm_george"}}): naru-audio's default model is a
# cloning one with no voices, and `speak` then fails with unknown_voice.
# The session is ended on exit. Every naru command carries the dev env.
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-live-audio-live: skipped (macOS only)"; exit 0; fi
fail() { echo "FAIL: $*" >&2; exit 1; }

. "$(dirname "$0")/desktop-live-lib.sh"
[ "$((10#$PORT))" != 7777 ] || fail "refusing port 7777 (the real install's)"
case "$DEV" in
  "$HOME/.naru"|"$HOME/.naru/"*|"$HOME/.mesa"|"$HOME/.mesa/"*|"$HOME/Library/Application Support/naru"*|"$HOME/Library/Application Support/Naru"*|"$HOME/Library/Application Support/mesa"*)
    echo "FAIL: refusing NARU_DEV_DIR=$DEV (the real install's data)" >&2; exit 1 ;;
esac
naru_dev() { NARU_HOME="$DEV" NARU_DB="$DEV/naru.db" naru "$@"; }

jq -e '.speech.model' "$DEV/config.json" >/dev/null 2>&1 || fail "no speech.model in $DEV/config.json (a non-cloning model such as kokoro-v1.0 plus a voice): the daemon's default has no voices"
say -a '?' 2>&1 | grep -q 'BlackHole 2ch' || fail "no BlackHole 2ch audio device (brew install blackhole-2ch): this check never touches the real mic or speakers"

PID=$(desktop_pid) || fail "naru-desktop is not running from $ROOT (scripts/dev-desktop.sh); or set NARU_DESKTOP_PID"
desktop_place "$PID"
# naru-audio and the audio devices are shared by every run: one at a time.
audio_lock_hold
W=$(loki windows --title Naru --pid "$PID" -f json | jq -r '.[0].window_id // empty')
[ -n "$W" ] || fail "no window titled Naru for pid $PID"

[ "$(naru_dev live status | jq -r '.id // empty')" = "" ] || fail "a live session is already running on the dev db; end it first"
started=""
cleanup() {
  [ -n "$started" ] && naru_dev live stop >/dev/null 2>&1
  true
}
trap cleanup EXIT
# Set first: stopping when nothing started is harmless, a leaked session is not.
started=1
sid=$(naru_dev live start --no-agent | jq -r '.id')
[ -n "$sid" ] || fail "could not start the throwaway live session"
echo "ok: started live session $sid"

loki tree "$W" --depth 1 -f json >/dev/null   # the throwaway query
sleep 1

# label <ax id>: the element's title (its aria label).
label() { loki find "$W" --id "$1" -f json | jq -r '.[0].title // empty'; }
# wait_for <seconds> <description> <command...>: polls twice a second.
wait_for() {
  local secs=$1 what=$2; shift 2
  for _ in $(seq 1 $((secs * 2))); do "$@" && return 0; sleep 0.5; done
  fail "timed out after ${secs}s waiting for $what"
}
has_element() { [ -n "$(loki find "$W" --id "$1" -f json | jq -r '.[0].identifier // empty')" ]; }

wait_for 5 nav-live has_element nav-live
loki click-element "$W" --id nav-live >/dev/null
wait_for 10 live-join has_element live-join
loki click-element "$W" --id live-join >/dev/null
joined() { [ "$(label live-join)" = joined ]; }
wait_for 15 "live-join to read joined (live-error: '$(label live-error)')" joined
echo "ok: joined (live-join reads joined)"

# 1. A Naru turn is spoken, marked played, and its caption completes.
text="Hello from the desktop check, this is the native voice speaking."
turn=$(naru_dev live say "$text" | jq -r '.id')
[ -n "$turn" ] && [ "$turn" != null ] || fail "naru live say made no turn"
played() { [ -n "$(naru_dev live turns | jq -r --argjson id "$turn" '.[] | select(.id == $id) | .played_at // empty')" ]; }
wait_for 40 "turn $turn to get played_at" played
echo "ok: turn $turn was played"
caption_full() { [ "$(label "live-turn-$turn")" = "Naru: $text" ]; }
wait_for 5 "live-turn-$turn to read the full text" caption_full
echo "ok: live-turn-$turn reads the full text"

# 2. Speech into BlackHole 2ch becomes a user turn.
say -a "BlackHole 2ch" "testing the native microphone one two three"
heard() { naru_dev live turns | jq -r '.[] | select(.role == "user") | .text' | grep -qiE 'testing|microphone|native|one two three'; }
wait_for 40 "a user turn from the injected speech" heard
echo "ok: the injected speech landed as a user turn"

# 3. A pause mid-thought stays one turn (naru task 3011): naru-audio ends an
#    utterance at the pause, the app holds it for the silence wait.
users() { naru_dev live turns | jq '[.[] | select(.role == "user")] | length'; }
before=$(users)
say -a "BlackHole 2ch" "so I was thinking about the"
sleep "${PAUSE_SECS:-1.5}"
say -a "BlackHole 2ch" "build server for tomorrow morning."
tail_heard() { naru_dev live turns | jq -r '.[] | select(.role == "user") | .text' | grep -qiE 'tomorrow|morning'; }
wait_for 40 "a user turn with the words after the pause" tail_heard
sleep 6   # a split second half would land within the silence wait
new=$(naru_dev live turns | jq -c --argjson n "$before" '[.[] | select(.role == "user")] | .[$n:] | map(.text)')
[ "$(echo "$new" | jq length)" = 1 ] || fail "the paused sentence split into $(echo "$new" | jq length) turns: $new"
echo "$new" | jq -r '.[0]' | grep -qiE 'thinking' || fail "the turn lost the words before the pause: $new"
echo "ok: the paused sentence is one turn: $new"

# 4. Leave.
loki click-element "$W" --id live-join >/dev/null
not_joined() { [ "$(label live-join)" = "not joined" ]; }
wait_for 5 "live-join to read not joined" not_joined
echo "ok: left"
echo "desktop-live-audio-live: PASS"
