#!/usr/bin/env bash
# Live check of the Settings polish (naru task 2948,
# crates/naru-desktop/VISUAL.md section "Settings (project + global prefs)").
# macOS only, needs loki, khora, jq, sips and a display. Expects the app
# already running via scripts/dev-desktop.sh (the dev env, ~/.naru-dev) and
# the dev serve on :7771 (scripts/dev-env.sh). Runs in parallel with other
# worktrees' runs: own NARU_DEV_DIR/NARU_DEV_PORT, input serialized by
# desktop-live-lib.sh. Never the real install: it refuses :7777.
#
# It re-takes the group's web/native pairs, the web viewport set to the native
# window's size at its pixel ratio and the same theme:
#   <out>/dark/settings-{native,web}.png (the project's Settings tab) and
#   settings--prefs-{native,web}.png (the global Settings, Hooks tab)
#   <out>/light/settings--prefs-{native,web}.png
# <out> is $NARU_AUDIT_OUT or $TMPDIR/naru-polish-settings; screenshots never go
# in the repo. Along the way it asserts what the polish must keep: the project
# Settings tab draws its folder, parent and archive controls with their AX ids,
# the global Settings draws its seven tabs, the config-path intro, the hook
# textarea and its save button. One throwaway project is created and deleted on
# exit; the theme in force before the run is put back. Every
# naru command carries the dev NARU_HOME/NARU_DB.
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-polish-settings-live: skipped (macOS only)"; exit 0; fi
fail() { echo "FAIL: $*" >&2; exit 1; }

. "$(dirname "$0")/desktop-live-lib.sh"
[ "$((10#$PORT))" != 7777 ] || fail "refusing port 7777 (the real install's)"
SERVE="http://127.0.0.1:$PORT"
OUT="${NARU_AUDIT_OUT:-${TMPDIR:-/tmp}/naru-polish-settings}"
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

# --- Seed ----------------------------------------------------------------------
# One throwaway project, for the project Settings tab.
project=$(naru_dev project create "Settings polish $$" --no-git | jq -r '.id')
[ -n "$project" ] || fail "could not create the throwaway project"
echo "ok: seeded project $project; window ${WW}x${WH} @${DPR}x"

# --- Drivers -------------------------------------------------------------------
S=$(khora launch --window-size "${WW}x${WH}" -f json | jq -r '.session_id // .id // empty')
[ -n "$S" ] || fail "khora launch gave no session"
khora set-viewport "$S" "${WW}x${WH}" "$DPR" >/dev/null

loki tree "$W" --depth 1 -f json >/dev/null   # the throwaway query
sleep 1
element() { loki find "$W" --id "$1" -f json | jq -c '.[0] // empty'; }
has_element() { [ -n "$(element "$1")" ]; }
click() {
  for _ in $(seq 20); do
    if has_element "$1"; then
      loki click-element "$W" --id "$1" >/dev/null && return 0
    fi
    sleep 0.25
  done
  fail "no element $1"
}
# wait_for <what> <command...>: polls for up to 60 s (a cold collect is slow).
wait_for() {
  local what=$1; shift
  for _ in $(seq 240); do "$@" && return 0; sleep 0.25; done
  fail "$what (not within 60 s)"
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


project_settings() {
  click "nav-project-$project"
  click project-tab-settings
  wait_for "the project Settings tab" has_element settings-folder-choose
  for id in settings-folder settings-folder-choose settings-shared settings-parent-top settings-archive; do
    has_element "$id" || fail "the project Settings tab has no $id"
  done
  echo "ok: the folder, notebook, parent and archive controls are drawn"
}
global_settings() {
  click nav-settings
  wait_for "the Hooks tab" has_element prefs-hooks-save
  for t in hooks keyboard appearance voice memory pricing system; do
    has_element "settings-tab-$t" || fail "the global Settings has no settings-tab-$t"
  done
  for id in prefs-config-path prefs-hook-queue-watcher prefs-hooks-save; do
    has_element "$id" || fail "the Hooks tab has no $id"
  done
  echo "ok: seven tabs, the config-path intro and the hook textarea are drawn: $(label prefs-config-path)"
}

# --- Dark: the pairs, and what the polish must keep ----------------------------
naru_dev theme use dark >/dev/null
dir="$OUT/dark"
rm -rf "${dir:?}"
mkdir -p "$dir"
reload_web
sleep 1   # the app re-reads the theme on its next Changes

project_settings
web "/projects/$project/settings"
snap settings

global_settings
web /settings
snap settings--prefs

# --- Light spot-check ----------------------------------------------------------
naru_dev theme use light >/dev/null
dir="$OUT/light"
rm -rf "${dir:?}"
mkdir -p "$dir"
reload_web
sleep 1
global_settings
web /settings
snap settings--prefs

echo "desktop-polish-settings-live: PASS ($shots pairs in $OUT)"
