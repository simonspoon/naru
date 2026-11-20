#!/usr/bin/env bash
# Live check of the native desktop app's Ambient screen (naru task 2907,
# docs/desktop.md). macOS only, needs loki, jq, curl and a display. Expects
# the app already running via scripts/dev-desktop.sh (the dev env,
# ~/.naru-dev) and the dev serve on :7771. Runs in parallel with other
# worktrees' runs: own NARU_DEV_DIR/NARU_DEV_PORT, input serialized by
# desktop-live-lib.sh.
#
# Opens Ambient (`nav-ambient`) and asserts, against dev serve's own
# `GET /api/live/ambient/log` (naru-audio's ring, relayed): when the relay
# answers, the app's `ambient-line-*` rows equal its lines (`ambientLog.ts`'s
# rules: an object with trimmed text, of type utterance / ambient_flag / wake /
# ambient_verdict, labelled `<speaker>: <text>`), or `ambient-empty` when it
# has none; when it fails (no dev naru-audio on :7871), `ambient-error` shows.
# Then `ambient-status` says `Listening` exactly when dev serve's
# `GET /api/live` session reports `ambient: true`. The ring moves on a real
# listener, so each comparison retries for up to 10 s. Writes nothing.
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-ambient-live: skipped (macOS only)"; exit 0; fi
fail() { echo "FAIL: $*" >&2; exit 1; }

. "$(dirname "$0")/desktop-live-lib.sh"
SERVE="${NARU_DEV_SERVE_URL:-http://127.0.0.1:$PORT}"
PID=$(desktop_pid) || fail "naru-desktop is not running from $ROOT (scripts/dev-desktop.sh); or set NARU_DESKTOP_PID"
desktop_place "$PID"
W=$(loki windows --title Naru --pid "$PID" -f json | jq -r '.[0].window_id // empty')
[ -n "$W" ] || fail "no window titled Naru for pid $PID"
curl -sf -H "Host: ${SERVE#http://}" "$SERVE/api/live" >/dev/null || fail "dev serve is not answering on $SERVE"

loki tree "$W" --depth 1 -f json >/dev/null   # the throwaway query
sleep 1

has() { [ -n "$(loki find "$W" --id "$1" -f json | jq -r '.[0].identifier // empty')" ]; }
wait_for() {
  for _ in $(seq 1 20); do
    has "$1" && return 0
    sleep 0.5
  done
  fail "no element $1"
}
label() { loki find "$W" --id "$1" -f json | jq -r '.[0].title // empty'; }

wait_for nav-ambient
loki click-element "$W" --id nav-ambient >/dev/null
wait_for ambient

# The relay's lines as the app labels them, one JSON array, or "error".
expected() {
  local body
  body=$(curl -s -w '\n%{http_code}' -H "Host: ${SERVE#http://}" "$SERVE/api/live/ambient/log")
  [ "${body##*$'\n'}" = 200 ] || { echo error; return; }
  printf '%s' "${body%$'\n'*}" | jq -c '
    def who: if (.person | type) == "string" and (.person | test("\\S")) then .person
      elif .reason == "scored" then (if .is_him == true then "You" else "Someone else" end)
      else "Unknown" end;
    [(.events // [])[] | objects
      | (if (.text | type) == "string" then (.text | sub("^\\s+"; "") | sub("\\s+$"; "")) else "" end) as $t
      | select($t != "")
      | if .type == "utterance" or .type == "ambient_flag" then "\((.speaker // {}) | who): \($t)"
        elif .type == "wake" then "Wake word: \($t)"
        elif .type == "ambient_verdict" then (if .kind == "idea" then "Idea flagged" else "Naru can help" end) + ": \($t)"
        else empty end]'
}
# The app's rows in order, one JSON array.
shown() {
  loki find "$W" --label "ambient-line-" -f json |
    jq -c '[.[] | select(.identifier | startswith("ambient-line-"))
      | {n: (.identifier | ltrimstr("ambient-line-") | tonumber), t: .title}] | sort_by(.n) | map(.t)'
}

ok=""
for _ in $(seq 1 20); do
  want=$(expected)
  if [ "$want" = error ]; then
    has ambient-error && { ok="error: $(label ambient-error)"; break; }
  elif [ "$want" = "[]" ]; then
    has ambient-empty && { ok="no lines"; break; }
  else
    got=$(shown)
    [ "$got" = "$want" ] && { ok="$(printf '%s' "$want" | jq length) lines: $want"; break; }
  fi
  sleep 0.5
done
[ -n "$ok" ] || fail "the app's Ambient rows ($(shown)) never matched dev serve's log ($(expected)) in 10 s"
echo "ok: the app's Ambient view equals dev serve's log ($ok)"

status=""
for _ in $(seq 1 20); do
  on=$(curl -s -H "Host: ${SERVE#http://}" "$SERVE/api/live" | jq -r '.session.ambient == true')
  want=$([ "$on" = true ] && echo Listening || echo "Not listening")
  status=$(label ambient-status)
  [ "$status" = "$want" ] && break
  sleep 0.5
done
[ "$status" = "$want" ] || fail "ambient-status is '$status', dev serve's session says '$want'"
echo "ok: ambient-status is '$status', as dev serve's session reports"
echo "desktop-ambient-live: PASS"
