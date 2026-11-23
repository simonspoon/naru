#!/usr/bin/env bash
# Live check of the right dock's header toggle (naru task 3013,
# docs/desktop.md "Panes"). macOS only, needs loki and a display. Expects the
# app already running via scripts/dev-desktop.sh (the dev env) or in a VM
# (scripts/vm/live.sh dock-toggle).
#
# Opens Projects (it lands in the right dock), then asserts `dock-toggle-right`
# is in the shell header's top-right corner (level with `nav-toggle`, right of
# `shell-hint`, near the window's right edge), that clicking it hides the
# Projects panel and clicking again brings it back. Writes a screenshot of the
# window to $NARU_DESKTOP_SHOT when set. Exits 1 on a mismatch.
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-dock-toggle-live: skipped (macOS only)"; exit 0; fi
fail() { echo "FAIL: $*" >&2; exit 1; }

. "$(dirname "$0")/desktop-live-lib.sh"
PID=$(desktop_pid) || fail "naru-desktop is not running from $ROOT (scripts/dev-desktop.sh); or set NARU_DESKTOP_PID"
desktop_place "$PID"
W=$(loki windows --title Naru --pid "$PID" -f json | jq -r '.[0].window_id // empty')
[ -n "$W" ] || fail "no window titled Naru for pid $PID"

loki tree "$W" --depth 1 -f json >/dev/null   # the throwaway query
sleep 1

has() { [ "$(loki find "$W" --id "$1" -f json | jq length)" -gt 0 ]; }
gone() { ! has "$1"; }
wait_for() { # wait_for <what> <command...>
  local what=$1; shift
  for _ in $(seq 1 20); do "$@" && return 0; sleep 0.5; done
  fail "$what"
}
# x y width height of an element, whole points.
frame() { loki find "$W" --id "$1" -f json | jq -r '.[0].frame | "\(.x | floor) \(.y | floor) \(.width | floor) \(.height | floor)"'; }

wait_for "no nav-toggle" has nav-toggle
if gone dock-panel-projects; then
  loki click-element "$W" --id panels-menu >/dev/null
  wait_for "the panels menu did not open" has panels-menu-projects
  loki click-element "$W" --id panels-menu-projects >/dev/null
fi
wait_for "Projects did not open" has dock-panel-projects
wait_for "no dock-toggle-right with a right dock" has dock-toggle-right
echo "ok: Projects open, dock-toggle-right present"

read -r tx ty tw th < <(frame dock-toggle-right)
read -r nx ny nw nh < <(frame nav-toggle)
read -r hx _ _ _ < <(frame shell-hint)
read -r wx _ ww _ < <(loki windows --title Naru --pid "$PID" -f json | jq -r '.[0].frame | "\(.x | floor) \(.y | floor) \(.width | floor) \(.height | floor)"')
[ "$ty" = "$ny" ] && [ "$th" = "$nh" ] || fail "dock-toggle-right at y=$ty h=$th, nav-toggle at y=$ny h=$nh"
[ "$tx" -gt "$hx" ] || fail "dock-toggle-right (x=$tx) not right of shell-hint (x=$hx)"
right_gap=$((wx + ww - tx - tw))
[ "$right_gap" -ge 0 ] && [ "$right_gap" -le 40 ] || fail "dock-toggle-right ends $right_gap pt from the window's right edge"
echo "ok: top right, level with nav-toggle (y=$ty h=$th), ${right_gap} pt from the right edge"
if [ -n "${NARU_DESKTOP_SHOT:-}" ]; then
  loki screenshot --window "$W" -o "$NARU_DESKTOP_SHOT" >/dev/null
  echo "shot: $NARU_DESKTOP_SHOT"
fi

label() { loki find "$W" --id dock-toggle-right -f json | jq -r '.[0].title // empty'; }
loki click-element "$W" --id dock-toggle-right >/dev/null
wait_for "Projects still shown after hiding the right dock" gone dock-panel-projects
has dock-toggle-right || fail "the toggle went with the dock"
echo "ok: hidden ($(label))"
loki click-element "$W" --id dock-toggle-right >/dev/null
wait_for "Projects did not come back" has dock-panel-projects
echo "ok: shown again ($(label))"
echo "desktop-dock-toggle-live: PASS"
