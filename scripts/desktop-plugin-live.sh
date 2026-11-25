#!/usr/bin/env bash
# Live check of the native desktop app's plugin panes (naru task 3029,
# docs/desktop.md "Plugin panes", docs/plugins.md "Built in 3029"). macOS only,
# needs loki, sips, curl, jq and a display. Expects the app already running via
# scripts/dev-desktop.sh (the dev env, ~/.naru-dev) against the dev serve on
# :7771, or deployed in a VM (scripts/vm/live.sh plugin). Runs in parallel
# with other worktrees' runs: own NARU_DEV_DIR/NARU_DEV_PORT, input serialized
# by desktop-live-lib.sh. Never the real install.
#
# The bundled `cc-dashboard` plugin is the subject. Asserts:
#   - GET <serve>/api/plugins lists cc-dashboard `running`;
#   - the header's `⋯` menu (`panels-menu`) lists its page,
#     `panels-menu-plugin-page-cc-dashboard`, and choosing it docks
#     `dock-panel-plugin-page-cc-dashboard`;
#   - the frame area `plugin-frame-cc-dashboard` reads "CC Dashboard: ready, N
#     calls answered" with N >= 1: WKWebView content is not in the
#     accessibility tree, so this label (frame said hello, the plugin answered
#     a call through serve) is what proves the bridge;
#   - the app's own Main panel (`dock-panel-main`) is still there (the native
#     dashboard is untouched);
#   - the web view really shows the page: its area is cropped out of a window
#     screenshot and must hold real content (many distinct colours, not a flat
#     fill). The shot is kept at $NARU_PLUGIN_SHOT when set;
#   - the pane is closed again when this run opened it, so the layout is left
#     as found.
# Exits 1 on a mismatch.
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-plugin-live: skipped (macOS only)"; exit 0; fi
fail() { echo "FAIL: $*" >&2; exit 1; }

. "$(dirname "$0")/desktop-live-lib.sh"
[ "$((10#$PORT))" != 7777 ] || fail "refusing port 7777 (the real install's)"

PID=$(desktop_pid) || fail "naru-desktop is not running from $ROOT (scripts/dev-desktop.sh); or set NARU_DESKTOP_PID"
desktop_place "$PID"
W=$(loki windows --title Naru --pid "$PID" -f json | jq -r '.[0].window_id // empty')
[ -n "$W" ] || fail "no window titled Naru for pid $PID"

tmp=""
cleanup() { [ -n "$tmp" ] && rm -rf "${tmp:?}"; true; }
trap cleanup EXIT
tmp=$(mktemp -d)

loki tree "$W" --depth 1 -f json >/dev/null   # the throwaway query
sleep 1

has() { [ "$(loki find "$W" --id "$1" -f json | jq length)" -gt 0 ]; }
gone() { ! has "$1"; }
wait_for() { # wait_for <seconds> <what> <command...>
  local secs=$1 what=$2; shift 2
  for _ in $(seq 1 $((secs * 2))); do "$@" && return 0; sleep 0.5; done
  fail "timed out after ${secs}s waiting for $what"
}
label() { loki find "$W" --id "$1" -f json | jq -r '.[0].title // empty'; }

PAGE=dock-panel-plugin-page-cc-dashboard
FRAME=plugin-frame-cc-dashboard

# (a) serve lists the plugin running.
serve_state() {
  curl -fsS "http://127.0.0.1:$PORT/api/plugins" |
    jq -r '[.[] | select(.id == "cc-dashboard")][0].status // empty'
}
serve_running() { [ "$(serve_state 2>/dev/null || true)" = running ]; }
wait_for 30 "cc-dashboard to be running in GET /api/plugins (is the dev serve this build?)" serve_running
echo "ok: GET /api/plugins lists cc-dashboard running"

# (b) the menu lists it; choosing it docks the pane.
wait_for 15 "nav-toggle" has nav-toggle
opened=""
if gone "$PAGE"; then
  opened=1
  loki click-element "$W" --id panels-menu >/dev/null
  wait_for 15 "the plugin row in the panels menu" has panels-menu-plugin-page-cc-dashboard
  has panels-menu-main || fail "the panels menu lost its built-in rows"
  echo "ok: the panels menu lists panels-menu-plugin-page-cc-dashboard"
  loki click-element "$W" --id panels-menu-plugin-page-cc-dashboard >/dev/null
fi

# (c) the pane, and the frame's label.
wait_for 15 "$PAGE" has "$PAGE"
echo "ok: $PAGE is docked"
calls_answered() {
  local l n
  l=$(label "$FRAME")
  case "$l" in "CC Dashboard: ready, "*" calls answered") ;; *) return 1 ;; esac
  n=${l#CC Dashboard: ready, } n=${n%% *}
  case "$n" in '' | *[!0-9]*) return 1 ;; esac
  [ "$n" -ge 1 ]
}
wait_for 30 "$FRAME to read 'CC Dashboard: ready, N calls answered' with N >= 1 (last: '$(label "$FRAME")')" calls_answered
echo "ok: $FRAME reads '$(label "$FRAME")'"

# (d) the native views are still there.
has dock-panel-main || fail "dock-panel-main is gone: the native Main panel must not be affected"
echo "ok: dock-panel-main is still there"

# (e) the web view is really drawn: crop its area out of a window screenshot.
sleep 1
loki screenshot --window "$W" -o "$tmp/window.png" >/dev/null
frame=$(loki windows --title Naru --pid "$PID" -f json | jq -r '.[0].frame | "\(.x) \(.y) \(.width)"')
area=$(loki find "$W" --id "$FRAME" -f json | jq -r '.[0].frame | "\(.x) \(.y) \(.width) \(.height)"')
[ -n "$area" ] && [ "$area" != null ] || fail "no frame for $FRAME"
python3 - "$tmp/window.png" "$tmp/area.bmp" "$frame" "$area" <<'PY'
import subprocess, sys
png, bmp, window, area = sys.argv[1:5]
wx, wy, ww = [float(v) for v in window.split()]
ax, ay, aw, ah = [float(v) for v in area.split()]
width_px = int(subprocess.check_output(["sips", "-g", "pixelWidth", png]).split()[-1])
# Points to pixels from the window's own width (2x on a retina display).
scale = round(width_px / ww) or 1
subprocess.check_call(["sips", "-c", str(int(ah * scale)), str(int(aw * scale)),
                       "--cropOffset", str(int((ay - wy) * scale)), str(int((ax - wx) * scale)),
                       "-s", "format", "bmp", png, "--out", bmp],
                      stdout=subprocess.DEVNULL)
PY
colours=$(python3 - "$tmp/area.bmp" <<'PY'
import struct, sys
d = open(sys.argv[1], "rb").read()
off = struct.unpack_from("<I", d, 10)[0]
w, h = struct.unpack_from("<ii", d, 18)
bpp = struct.unpack_from("<H", d, 28)[0] // 8
h = abs(h)
row = (w * bpp + 3) // 4 * 4
seen = set()
for y in range(h):
    base = off + y * row
    for x in range(w):
        seen.add(d[base + x * bpp: base + x * bpp + 3])
print(len(seen))
PY
)
[ "$colours" -ge 12 ] || fail "the pane's area holds $colours colours: the plugin page is not drawn"
echo "ok: the plugin page is drawn in the web view ($colours colours)"
if [ -n "${NARU_PLUGIN_SHOT:-}" ]; then
  cp "$tmp/window.png" "$NARU_PLUGIN_SHOT"
  echo "shot: $NARU_PLUGIN_SHOT"
fi

# (f) leave the layout as found: close the pane this run opened. The tab's x is
# gpui-component's own (no id of ours), so it is looked for by its AX label.
if [ -n "$opened" ]; then
  close=$(loki find "$W" --role AXButton --label close -f json 2>/dev/null |
    jq -r '[.[] | select((.identifier // "" | test("close-tab|dock-tab-close")) or (.title // "" | test("^Close$"; "i")))][0].identifier // empty' || true)
  if [ -n "$close" ]; then
    loki click-element "$W" --id "$close" >/dev/null
    wait_for 10 "the plugin pane to close" gone "$PAGE"
    echo "ok: the pane is closed again"
  else
    echo "WARN: the tab's close button is not in the accessibility tree; $PAGE was left docked" >&2
  fi
fi
echo "desktop-plugin-live: PASS"
