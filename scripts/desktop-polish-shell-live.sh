#!/usr/bin/env bash
# Live check of the shell polish (naru task 2942, crates/naru-desktop/VISUAL.md
# section Shell). macOS only, needs loki, khora, jq, sips and a display.
# Expects the app already running via scripts/dev-desktop.sh (the dev env,
# ~/.naru-dev) and the dev serve on :7771 (scripts/dev-env.sh). Runs in
# parallel with other worktrees' runs: own NARU_DEV_DIR/NARU_DEV_PORT, input
# serialized by desktop-live-lib.sh; pass NARU_DESKTOP_PID to pick an app
# other than this checkout's. Never the real install: it refuses :7777.
#
# On one throwaway project it asserts the header band's brand (`shell-brand`)
# and its hint (`shell-hint`) are in the accessibility tree, that the hint
# opens the switcher (`switcher-input`) with the project as a row and Escape
# closes it, then re-takes the shell pair the visual audit takes (the board
# with the switcher open, native window and the same web route in headless
# Chrome at the window's size) in the dark and light themes:
#   <out>/{dark,light}/shell-{native,web}.png
# <out> is $NARU_AUDIT_OUT or $TMPDIR/naru-polish-shell; never the repo. The
# theme in force before the run is put back and the project deleted on exit.
# Every naru command carries the dev NARU_HOME/NARU_DB.
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-polish-shell-live: skipped (macOS only)"; exit 0; fi
fail() { echo "FAIL: $*" >&2; exit 1; }

. "$(dirname "$0")/desktop-live-lib.sh"
[ "$((10#$PORT))" != 7777 ] || fail "refusing port 7777 (the real install's)"
SERVE="http://127.0.0.1:$PORT"
OUT="${NARU_AUDIT_OUT:-${TMPDIR:-/tmp}/naru-polish-shell}"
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

name="Polish shell $$"
project=$(naru_dev project create "$name" --no-git | jq -r '.id')
[ -n "$project" ] || fail "could not create the throwaway project"
naru_dev task create "Sketch the settings layout" --project "$project" --status backlog >/dev/null
naru_dev task create "Fix the flaky clock test" --project "$project" --status done >/dev/null
echo "ok: seeded project $project; window ${WW}x${WH} @${DPR}x"

S=$(khora launch --window-size "${WW}x${WH}" -f json | jq -r '.session_id // .id // empty')
[ -n "$S" ] || fail "khora launch gave no session"
khora set-viewport "$S" "${WW}x${WH}" "$DPR" >/dev/null

loki tree "$W" --depth 1 -f json >/dev/null   # the throwaway query
sleep 1
has_element() { [ -n "$(loki find "$W" --id "$1" -f json | jq -r '.[0].identifier // empty')" ]; }
# wait_for <ax id> [gone]: up to 5 s for the element to appear (or go).
wait_for() {
  for _ in $(seq 20); do
    if [ "${2:-}" = gone ]; then has_element "$1" || return 0
    else has_element "$1" && return 0; fi
    sleep 0.25
  done
  return 1
}
click() { wait_for "$1" || fail "no element $1"; loki click-element "$W" --id "$1" >/dev/null; }
key() { loki key --pid "$PID" "$1" >/dev/null; }
web() { khora navigate "$S" "$SERVE/#$1" >/dev/null; }
reload_web() { khora navigate "$S" about:blank >/dev/null; khora navigate --no-cache "$S" "$SERVE/#/" >/dev/null; sleep 2; }

# --- The header and the switcher ----------------------------------------------
wait_for shell-brand || fail "no shell-brand: the header band is not drawn"
echo "ok: shell-brand in the accessibility tree"
click "nav-project-$project"
click project-tab-board
click shell-hint
wait_for switcher-input || fail "clicking shell-hint did not open the switcher"
wait_for "switcher-row-$project" || fail "the switcher has no row for project $project"
echo "ok: shell-hint opens the switcher, with switcher-row-$project"
key escape
wait_for switcher-input gone || fail "Escape did not close the switcher"
echo "ok: Escape closes the switcher"

# --- The shell pair, as the visual audit takes it ------------------------------
for theme in dark light; do
  naru_dev theme use "$theme" >/dev/null
  dir="$OUT/$theme"
  rm -rf "${dir:?}"
  mkdir -p "$dir"
  reload_web
  sleep 1   # the app re-reads the theme on its next Changes
  click "nav-project-$project"
  click project-tab-board
  web "/projects/$project"
  sleep 1
  key cmd+k
  khora key "$S" Cmd+k >/dev/null
  wait_for switcher-input || fail "cmd+k did not open the switcher ($theme)"
  sleep "$SETTLE"
  loki screenshot --window "$W" -o "$dir/shell-native.png" >/dev/null
  khora screenshot "$S" --viewport -o "$dir/shell-web.png" >/dev/null
  [ -s "$dir/shell-native.png" ] && [ -s "$dir/shell-web.png" ] || fail "the $theme shell pair is missing an image"
  key escape
  khora key "$S" Escape >/dev/null
  wait_for switcher-input gone || fail "Escape did not close the switcher ($theme)"
  echo "ok: $dir/shell-{native,web}.png"
done
echo "desktop-polish-shell-live: PASS (pairs in $OUT)"
