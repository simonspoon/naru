#!/usr/bin/env bash
# Live check of the native desktop app's live hub (naru task 2896,
# docs/desktop.md). macOS only, needs loki and a display. Expects the dev
# environment up: the app via scripts/dev-desktop.sh, `naru serve` on :7771
# (scripts/dev-env.sh) and naru-audio on :7871 (scripts/dev-audio.sh), since
# the mic mode lives in naru-audio and is read through serve's /v1/audio/live
# proxy. Runs in parallel with other worktrees' runs: own
# NARU_DEV_DIR/NARU_DEV_PORT, input serialized by desktop-live-lib.sh. Never
# the real install: it refuses :7777.
#
# Starts a throwaway live session on the dev db (`naru live start --no-agent`),
# opens Live, reads the mic mode through a second control socket
# (examples/live-mode.rs), brings Finder to the front, presses Ctrl-Opt-Cmd-M
# and asserts the mode flipped within 2 s while Finder stays frontmost (no
# focus steal) and the app's `live-mic` / `live-mic-indicator` labels agree;
# presses it again and asserts the mode is back. The session is ended on exit.
# NOTE: the chord is global: do not run this while the real naru-mac (or any
# other app that binds Ctrl-Opt-Cmd-M) is running.
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-live-hub-live: skipped (macOS only)"; exit 0; fi
fail() { echo "FAIL: $*" >&2; exit 1; }

root="$(cd "$(dirname "$0")/.." && pwd)"
. "$(dirname "$0")/desktop-live-lib.sh"
case "$DEV" in
  "$HOME/.naru"|"$HOME/.naru/"*|"$HOME/.mesa"|"$HOME/.mesa/"*|"$HOME/Library/Application Support/naru"*|"$HOME/Library/Application Support/Naru"*|"$HOME/Library/Application Support/mesa"*)
    echo "FAIL: refusing NARU_DEV_DIR=$DEV (the real install's data)" >&2; exit 1 ;;
esac
[ "$((10#$PORT))" != 7777 ] || fail "refusing port 7777 (the real install's)"
export NARU_SERVE_URL="http://127.0.0.1:$PORT"
naru_dev() { NARU_HOME="$DEV" NARU_DB="$DEV/naru.db" naru "$@"; }

PID=$(desktop_pid) || fail "naru-desktop is not running from $ROOT (scripts/dev-desktop.sh); or set NARU_DESKTOP_PID"
desktop_place "$PID"
# naru-audio and the audio devices are shared by every run: one at a time.
audio_lock_hold
W=$(loki windows --title Naru --pid "$PID" -f json | jq -r '.[0].window_id // empty')
[ -n "$W" ] || fail "no window titled Naru for pid $PID"

(cd "$root" && cargo build --quiet -p naru-desktop --examples)
MODE="$root/target/debug/examples/live-mode"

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
# mode: the mode naru-audio holds for the session, through a second socket.
mode() { "$MODE" 2>/dev/null | jq -r '.mode // empty'; }
# wait_label <ax id> <want>: waits up to 2 s for the label.
wait_label() {
  for _ in 1 2 3 4; do
    [ "$(label "$1")" = "$2" ] && return 0
    sleep 0.5
  done
  fail "$1 reads '$(label "$1")', wanted '$2'"
}

for _ in 1 2 3 4 5 6 7 8 9 10; do
  if [ -n "$(loki find "$W" --id nav-live -f json | jq -r '.[0].identifier // empty')" ]; then
    loki click-element "$W" --id nav-live >/dev/null && break
  fi
  sleep 0.5
done
# The app polls serve every 1.5 s, then joins the conversation.
initial=""
for _ in $(seq 1 20); do
  initial=$(label live-mic)
  case "$initial" in live|muted) break ;; esac
  sleep 0.5
done
case "$initial" in live|muted) ;; *) fail "live-mic reads '$initial' 10 s after the session started (is naru-audio up on :7871?)" ;; esac
[ "$(mode)" = "$initial" ] || fail "the app shows '$initial' but naru-audio holds '$(mode)'"
echo "ok: the app and naru-audio agree the mic is $initial"
other=live; [ "$initial" = live ] && other=muted

# front: the name of the frontmost process (loki app-info's is_active stays
# false for Finder even when it is frontmost).
front() { osascript -e 'tell application "System Events" to name of first process whose frontmost is true'; }
# Finder must stay frontmost through the chord: no other run's input between.
ui_lock_hold
osascript -e 'tell application "Finder" to activate' >/dev/null
for _ in 1 2 3 4 5 6; do
  [ "$(front)" = Finder ] && break
  sleep 0.5
done
[ "$(front)" = Finder ] || fail "could not bring Finder to the front (frontmost: $(front))"

# press <want mode>: presses the chord and waits up to 2 s for the mode. The
# chord goes to whatever is frontmost (`command loki`: no --pid, which would
# activate the app), since it is a global shortcut.
press() {
  command loki key "ctrl+alt+cmd+m" >/dev/null
  for _ in 1 2 3 4; do
    [ "$(mode)" = "$1" ] && return 0
    sleep 0.5
  done
  fail "Ctrl-Opt-Cmd-M did not move the mic to '$1' within 2 s (it reads '$(mode)')"
}
press "$other"
echo "ok: Ctrl-Opt-Cmd-M moved the mic to $other with Finder frontmost"
[ "$(front)" = Finder ] || fail "the shortcut stole the focus from Finder (frontmost: $(front))"
wait_label live-mic "$other"
wait_label live-mic-indicator "$other"
echo "ok: live-mic and live-mic-indicator read $other"
press "$initial"
wait_label live-mic "$initial"
echo "ok: pressing it again put the mic back to $initial"
ui_lock_release
echo "desktop-live-hub-live: PASS"
