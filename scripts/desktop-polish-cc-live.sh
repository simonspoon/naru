#!/usr/bin/env bash
# Live check of the CC polish (naru task 2946, crates/naru-desktop/VISUAL.md
# section "CC (dashboard, session, project dashboard)"). macOS only, needs
# loki, khora, jq, sips and a display. Expects the app already running via
# scripts/dev-desktop.sh (the dev env, ~/.naru-dev) and the dev serve on :7771
# (scripts/dev-env.sh). Runs in parallel with other worktrees' runs: own
# NARU_DEV_DIR/NARU_DEV_PORT, input serialized by desktop-live-lib.sh. Never
# the real install: it refuses :7777.
#
# It re-takes the group's web/native pairs, the web viewport set to the native
# window's size at its pixel ratio and the same theme:
#   <out>/dark/cc-{native,web}.png, cc--sessions, cc--session (only when this
#   machine has a Claude Code session), cc--project-dashboard
#   <out>/light/cc-{native,web}.png
# <out> is $NARU_AUDIT_OUT or $TMPDIR/naru-polish-cc; screenshots never go in
# the repo. Along the way it asserts what the polish must keep: the dashboard's
# window row, Refresh and four tabs are drawn with their AX ids, the Live
# Sessions card sits above the KPI strip (the web's order), a session opens
# with its title and KPI tiles and goes back, and the project dashboard draws
# its KPI strip. One throwaway project (for the project dashboard) is created
# and deleted on exit; the theme in force before the run is put back. Every
# naru command carries the dev NARU_HOME/NARU_DB.
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-polish-cc-live: skipped (macOS only)"; exit 0; fi
fail() { echo "FAIL: $*" >&2; exit 1; }

. "$(dirname "$0")/desktop-live-lib.sh"
[ "$((10#$PORT))" != 7777 ] || fail "refusing port 7777 (the real install's)"
SERVE="http://127.0.0.1:$PORT"
OUT="${NARU_AUDIT_OUT:-${TMPDIR:-/tmp}/naru-polish-cc}"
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
# One throwaway project, for the project dashboard.
project=$(naru_dev project create "CC polish $$" --no-git | jq -r '.id')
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
# edge <ax id> <x|y>: the element's left or top edge, in points.
edge() { element "$1" | jq -r --arg k "$2" '.frame[$k] | floor'; }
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
overview() { click nav-dashboard; click cc-tab-overview; wait_for "the KPI strip" has_element cc-kpi-sessions; }

sid=$(naru_dev cc sessions --window all --limit 1 2>/dev/null | jq -r '.[0].session_id // empty' || true)

# --- Dark: the pairs, and what the polish must keep ----------------------------
naru_dev theme use dark >/dev/null
dir="$OUT/dark"
rm -rf "${dir:?}"
mkdir -p "$dir"
reload_web
sleep 1   # the app re-reads the theme on its next Changes

overview
for id in cc-window-30d cc-window-7d cc-window-all cc-refresh cc-tab-overview cc-tab-skills-agents cc-tab-projects cc-tab-sessions cc-generated; do
  has_element "$id" || fail "the dashboard has no $id"
done
echo "ok: the window row, Refresh, the four tabs and the updated line are drawn"
wait_for "the Live Sessions picker" has_element cc-live-15
# The web opens with the Live / Subscription row; the KPI strip follows it.
[ "$(edge cc-live-15 y)" -lt "$(edge cc-kpi-sessions y)" ] \
  || fail "the KPI strip is not below the Live Sessions card"
echo "ok: the KPI strip sits below the Live Sessions card"
web /
snap cc

click cc-tab-sessions
wait_for "the Sessions table" has_element cc-sort-sessions-start
web /cc/sessions
snap cc--sessions

if [ -n "$sid" ]; then
  click "cc-session-$sid"
  wait_for "the session title" has_element cc-session-title
  wait_for "the session's KPI tiles" has_element cc-session-kpi-tokens
  for id in cc-session-back cc-session-refresh cc-session-view-detail cc-session-view-timeline; do
    has_element "$id" || fail "the session detail has no $id"
  done
  echo "ok: session $sid opens: $(label cc-session-title)"
  web "/cc/sessions/$sid"
  snap cc--session
  click cc-session-back
  wait_for "the Sessions table after Back" has_element cc-sort-sessions-start
else
  echo "skip: cc--session (no Claude Code session on this machine)"
fi

click "nav-project-$project"
click project-tab-dashboard
wait_for "the project dashboard" has_element cc-kpi-sessions
web "/projects/$project/dashboard"
snap cc--project-dashboard

# --- Light spot-check ----------------------------------------------------------
naru_dev theme use light >/dev/null
dir="$OUT/light"
rm -rf "${dir:?}"
mkdir -p "$dir"
reload_web
sleep 1
overview
web /
snap cc

echo "desktop-polish-cc-live: PASS ($shots pairs in $OUT)"
