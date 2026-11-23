#!/usr/bin/env bash
# Live check of the agent watcher's System stats collapse (naru task 3010).
# macOS only, needs loki, jq and a display. Expects the app already running via
# scripts/dev-desktop.sh (or a Tart VM via scripts/vm/live.sh); pass
# NARU_DESKTOP_PID to pick an app other than this checkout's.
#
# On the agent watcher it reads the stats card (`watcher-stats`) expanded,
# clicks its head (`watcher-stats-toggle`) and asserts the collapsed card is
# the web's flat strip: under 90% of the watcher's width (the bug: all of it), at most half its
# expanded height, and the four percents (`watcher-stat-{cpu,mem,gpu,disk}`)
# left to right on one line. A second click must give back the expanded size.
# Window screenshots of both states go to $NARU_AUDIT_OUT or
# $TMPDIR/naru-watcher-stats; never the repo.
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-watcher-stats-live: skipped (macOS only)"; exit 0; fi
fail() { echo "FAIL: $*" >&2; exit 1; }

. "$(dirname "$0")/desktop-live-lib.sh"
OUT="${NARU_AUDIT_OUT:-${TMPDIR:-/tmp}/naru-watcher-stats}"
mkdir -p "$OUT"

PID=$(desktop_pid) || fail "naru-desktop is not running from $ROOT (scripts/dev-desktop.sh); or set NARU_DESKTOP_PID"
desktop_place "$PID"
W=$(loki windows --title Naru --pid "$PID" -f json | jq -r '.[0].window_id // empty')
[ -n "$W" ] || fail "no window titled Naru for pid $PID"

loki tree "$W" --depth 1 -f json >/dev/null   # the throwaway query
sleep 1
has_element() { [ -n "$(loki find "$W" --id "$1" -f json | jq -r '.[0].identifier // empty')" ]; }
wait_for() {
  local n=$(( ${2:-5} * 4 ))
  for _ in $(seq "$n"); do has_element "$1" && return 0; sleep 0.25; done
  return 1
}
click() { wait_for "$1" || fail "no element $1"; loki click-element "$W" --id "$1" >/dev/null; }
# frame <ax id>: "x y width height".
frame() { loki find "$W" --id "$1" -f json | jq -r '.[0].frame | "\(.x) \(.y) \(.width) \(.height)"'; }
# Collapsed = no sparkline rows: the card is a single line, under 60 pt tall.
collapsed() { read -r _ _ _ h < <(frame watcher-stats); awk -v h="$h" 'BEGIN { exit !(h < 60) }'; }

click nav-agent-watcher
wait_for watcher-stats 15 || fail "the agent watcher has no watcher-stats card"
wait_for watcher-stat-disk 10 || fail "the stats have no watcher-stat-disk"
# Start expanded (another test may have left it collapsed).
if collapsed; then click watcher-stats-toggle; sleep 0.5; fi
read -r _ _ ow oh < <(frame watcher-stats)
read -r _ _ ww _ < <(frame watcher)
echo "ok: expanded card ${ow}x${oh}, watcher ${ww} wide"
sleep 0.5
loki screenshot --window "$W" -o "$OUT/expanded.png" >/dev/null

click watcher-stats-toggle
sleep 0.8
read -r cx cy cw ch < <(frame watcher-stats)
echo "ok: collapsed card ${cw}x${ch} at ${cx},${cy}"
loki screenshot --window "$W" -o "$OUT/collapsed.png" >/dev/null
awk -v c="$cw" -v w="$ww" 'BEGIN { exit !(c < w * 0.9) }' ||
  fail "collapsed card is ${cw} wide, the watcher ${ww}: it stretches"
awk -v c="$ch" -v o="$oh" 'BEGIN { exit !(c <= o / 2) }' ||
  fail "collapsed card is ${ch} tall, expanded ${oh}: the rows still stack"
last=-1
for id in cpu mem gpu disk; do
  read -r x y w h < <(frame "watcher-stat-$id")
  awk -v x="$x" -v y="$y" -v w="$w" -v h="$h" -v cx="$cx" -v cy="$cy" -v cw="$cw" -v ch="$ch" -v last="$last" '
    BEGIN { mx = x + w / 2; my = y + h / 2
            dy = my - (cy + ch / 2)
            exit !(mx > cx && mx < cx + cw && my > cy && my < cy + ch && x > last && dy * dy < 16) }' ||
    fail "watcher-stat-$id ($x,$y ${w}x${h}) is not on the collapsed line ($cx,$cy ${cw}x${ch}) after x $last"
  last=$x
done
echo "ok: CPU MEM GPU DISK on one line inside the collapsed card"

click watcher-stats-toggle
sleep 0.8
read -r _ _ rw rh < <(frame watcher-stats)
[ "$rw $rh" = "$ow $oh" ] || fail "expanded again ${rw}x${rh}, was ${ow}x${oh}"
echo "ok: expands back to ${rw}x${rh}"

echo "desktop-watcher-stats-live: PASS (screenshots in $OUT)"
