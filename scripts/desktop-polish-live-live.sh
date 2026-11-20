#!/usr/bin/env bash
# Live check of the live-group polish (naru task 2947, crates/naru-desktop/
# VISUAL.md section Live). macOS only, needs loki, khora, jq, sips and a
# display. Expects the app already running via scripts/dev-desktop.sh (the dev
# env, ~/.naru-dev) and the dev serve on :7771 (scripts/dev-env.sh). Runs in
# parallel with other worktrees' runs: own NARU_DEV_DIR/NARU_DEV_PORT, input
# serialized by desktop-live-lib.sh; pass NARU_DESKTOP_PID to pick an app
# other than this checkout's. Never the real install: it refuses :7777.
#
# It asserts, by AX id, that the Live screen (`live`) draws its status line
# (`live-session`), that Ambient's title row
# carries `ambient-status` beside `screen-title`, and that the agent watcher
# shows a throwaway todo task as a queue chip (`watcher-queue-task-<id>`), the
# queue card (`watcher-queue`) and the four stats (`watcher-stat-*`); then it
# re-takes the pairs the visual audit takes for this group (native window and
# the same web route in headless Chrome at the window's size, dark theme):
#   <out>/dark/{live,live--ambient,live--agent-watcher}-{native,web}.png
# <out> is $NARU_AUDIT_OUT or $TMPDIR/naru-polish-live; never the repo. The
# theme in force before the run is put back and the project deleted on exit.
# Every naru command carries the dev NARU_HOME/NARU_DB.
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-polish-live-live: skipped (macOS only)"; exit 0; fi
fail() { echo "FAIL: $*" >&2; exit 1; }

. "$(dirname "$0")/desktop-live-lib.sh"
[ "$((10#$PORT))" != 7777 ] || fail "refusing port 7777 (the real install's)"
SERVE="http://127.0.0.1:$PORT"
OUT="${NARU_AUDIT_OUT:-${TMPDIR:-/tmp}/naru-polish-live}"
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
project=""
S=""
cleanup() {
  [ -n "$S" ] && khora kill "$S" >/dev/null 2>&1
  [ -n "$project" ] && naru_dev project delete "$project" >/dev/null 2>&1
  naru_dev theme use "$prev_theme" >/dev/null 2>&1
  true
}
trap cleanup EXIT

name="Polish live $$"
project=$(naru_dev project create "$name" --no-git | jq -r '.id')
[ -n "$project" ] || fail "could not create the throwaway project"
todo=$(naru_dev task create "Polish live queue chip" --project "$project" --status todo | jq -r '.id')
[ -n "$todo" ] || fail "could not create the throwaway todo task"
echo "ok: seeded project $project (todo #$todo); window ${WW}x${WH} @${DPR}x"

S=$(khora launch --window-size "${WW}x${WH}" -f json | jq -r '.session_id // .id // empty')
[ -n "$S" ] || fail "khora launch gave no session"
khora set-viewport "$S" "${WW}x${WH}" "$DPR" >/dev/null

loki tree "$W" --depth 1 -f json >/dev/null   # the throwaway query
sleep 1
has_element() { [ -n "$(loki find "$W" --id "$1" -f json | jq -r '.[0].identifier // empty')" ]; }
# wait_for <ax id> [seconds]: up to that long (default 5 s) for the element.
wait_for() {
  local n=$(( ${2:-5} * 4 ))
  for _ in $(seq "$n"); do has_element "$1" && return 0; sleep 0.25; done
  return 1
}
click() { wait_for "$1" || fail "no element $1"; loki click-element "$W" --id "$1" >/dev/null; }
web() { khora navigate "$S" "$SERVE/#$1" >/dev/null; }
snap() {
  sleep "$SETTLE"
  loki screenshot --window "$W" -o "$dir/$1-native.png" >/dev/null
  khora screenshot "$S" --viewport -o "$dir/$1-web.png" >/dev/null
  [ -s "$dir/$1-native.png" ] && [ -s "$dir/$1-web.png" ] || fail "the $1 pair is missing an image"
  echo "ok: $dir/$1-{native,web}.png"
}

naru_dev theme use dark >/dev/null
dir="$OUT/dark"
rm -rf "${dir:?}"
mkdir -p "$dir"
khora navigate "$S" about:blank >/dev/null
khora navigate --no-cache "$S" "$SERVE/#/" >/dev/null
sleep 2

# --- Live -----------------------------------------------------------------------
click nav-live
wait_for live || fail "the Live screen (live) is not drawn"
wait_for live-session || fail "the Live screen has no live-session status line"
echo "ok: live and live-session drawn"
web /cc; sleep 1; web /live
snap live

# --- Ambient ----------------------------------------------------------------------
click nav-ambient
wait_for ambient-status || fail "Ambient has no ambient-status"
wait_for screen-title || fail "Ambient has no screen-title"
# The status sits beside the title, on its row: their frames overlap vertically.
frame() { loki find "$W" --id "$1" -f json | jq -r '.[0].frame | "\(.y) \(.height)"'; }
read -r ty th < <(frame screen-title)
read -r sy sh < <(frame ambient-status)
awk -v ty="$ty" -v th="$th" -v sy="$sy" -v sh="$sh" 'BEGIN { exit !(sy < ty + th && ty < sy + sh) }' ||
  fail "ambient-status (y $sy) is not on the title row (y $ty, h $th)"
echo "ok: ambient-status sits beside screen-title"
web /ambient
snap live--ambient

# --- Agent watcher -------------------------------------------------------------------
click nav-agent-watcher
wait_for "watcher-queue-task-$todo" 15 || fail "no queue chip watcher-queue-task-$todo"
for id in watcher-queue watcher-stat-cpu watcher-stat-mem watcher-stat-gpu watcher-stat-disk; do
  wait_for "$id" 10 || fail "the agent watcher has no $id"
done
echo "ok: watcher-queue-task-$todo, watcher-queue and the four stats drawn"
web /agent-watcher
snap live--agent-watcher

echo "desktop-polish-live-live: PASS (pairs in $OUT)"
