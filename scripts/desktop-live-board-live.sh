#!/usr/bin/env bash
# Live check of the native desktop app's live whiteboard (naru task 2896 part
# C, docs/desktop.md). macOS only, needs loki, sips and a display. Expects the
# app already running via scripts/dev-desktop.sh (the dev env, ~/.naru-dev)
# and the dev serve on :7771. Runs in parallel with other worktrees' runs: own
# NARU_DEV_DIR/NARU_DEV_PORT, input serialized by desktop-live-lib.sh. Never
# the real install.
#
# Starts a throwaway session (`naru live start --no-agent`), pushes a markdown
# board "Notes" and an html board "Page", opens Live and asserts:
#   - the native label `live-board` reads "N/N: Page" (a push shows the newest;
#     N counts the global board history too, as the web panel does, task
#     2979), and `live-board-prev` / `live-board-next` step it ("N-1/N: Notes",
#     no wrap past the last);
#   - the markdown board is drawn natively (`live-board-markdown`, task 2979);
#   - the web view really shows each board: WKWebView content is not in the
#     accessibility tree, so the board area is cropped out of a window
#     screenshot and must hold real content (many distinct colours: drawn text
#     on the board's background), a different picture for each board, and the
#     picture follows a third board pushed while stepped back;
#   - leaving the Live screen takes the web view off the window (the area no
#     longer holds the board's picture).
# The session (and its boards) end on exit.
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-live-board-live: skipped (macOS only)"; exit 0; fi
fail() { echo "FAIL: $*" >&2; exit 1; }

. "$(dirname "$0")/desktop-live-lib.sh"
[ "$((10#$PORT))" != 7777 ] || fail "refusing port 7777 (the real install's)"
case "$DEV" in
  "$HOME/.naru"|"$HOME/.naru/"*|"$HOME/.mesa"|"$HOME/.mesa/"*|"$HOME/Library/Application Support/naru"*|"$HOME/Library/Application Support/Naru"*|"$HOME/Library/Application Support/mesa"*)
    echo "FAIL: refusing NARU_DEV_DIR=$DEV (the real install's data)" >&2; exit 1 ;;
esac
naru_dev() { NARU_HOME="$DEV" NARU_DB="$DEV/naru.db" naru "$@"; }

PID=$(desktop_pid) || fail "naru-desktop is not running from $ROOT (scripts/dev-desktop.sh); or set NARU_DESKTOP_PID"
desktop_place "$PID"
W=$(loki windows --title Naru --pid "$PID" -f json | jq -r '.[0].window_id // empty')
[ -n "$W" ] || fail "no window titled Naru for pid $PID"

tmp=""
started=""
cleanup() {
  [ -n "$started" ] && naru_dev live stop >/dev/null 2>&1
  [ -n "$tmp" ] && rm -rf "${tmp:?}"
  true
}
trap cleanup EXIT
tmp=$(mktemp -d)
[ "$(naru_dev live status | jq -r '.id // empty')" = "" ] || fail "a live session is already running on the dev db; end it first"
# Set first: stopping when nothing started is harmless, a leaked session is not.
started=1
sid=$(naru_dev live start --no-agent | jq -r '.id')
[ -n "$sid" ] || fail "could not start the throwaway live session"
echo "ok: started live session $sid"
naru_dev live board push --title Notes "Markdown board text, ZEBRA-MD." >/dev/null
naru_dev live board push --kind html --title Page '<html><body style="background:#fff"><h1>HELLO-HTML-ZEBRA</h1><p>second board</p></body></html>' >/dev/null

loki tree "$W" --depth 1 -f json >/dev/null   # the throwaway query
sleep 1

label() { loki find "$W" --id "$1" -f json | jq -r '.[0].title // empty'; }
wait_for() {
  local secs=$1 what=$2; shift 2
  for _ in $(seq 1 $((secs * 2))); do "$@" && return 0; sleep 0.5; done
  fail "timed out after ${secs}s waiting for $what"
}
has_element() { [ -n "$(loki find "$W" --id "$1" -f json | jq -r '.[0].identifier // empty')" ]; }
click() { wait_for 10 "$1" has_element "$1"; loki click-element "$W" --id "$1" >/dev/null; }
board_is() { [ "$(label live-board)" = "$1" ]; }
# board_at <from-last> <name>: the label is "<N-from-last>/N: <name>".
board_at() {
  local l n t
  l=$(label live-board)
  [ "${l#*: }" = "$2" ] || return 1
  n=${l%%/*} t=${l#*/} t=${t%%:*}
  case "$n$t" in *[!0-9]*|'') return 1 ;; esac
  [ "$n" -eq $((t - $1)) ]
}
total() { local l; l=$(label live-board); l=${l#*/}; echo "${l%%:*}"; }

click nav-live
wait_for 15 "live-board to read N/N: Page" board_at 0 Page
N=$(total)
echo "ok: live-board reads $N/$N: Page (the newest push)"

# The board area, in points relative to the window: below the step buttons,
# as wide as they are apart. Measured once, while the Live screen is open.
frame=$(loki windows --title Naru --pid "$PID" -f json | jq -r '.[0].frame | "\(.x) \(.y) \(.width)"')
prev=$(loki find "$W" --id live-board-prev -f json | jq -r '.[0].frame | "\(.x) \(.y) \(.height)"')
# The tools strip is right-aligned (task 2979): the area runs 500pt left of
# its last button, the fill/restore toggle.
next=$(loki find "$W" --id live-board-maximize -f json | jq -r '.[0].frame | "\(.x) \(.width)"')
AREA=$(python3 - "$frame" "$prev" "$next" <<'PY'
import sys
wx, wy, ww = [float(v) for v in sys.argv[1].split()]
px, py, ph = [float(v) for v in sys.argv[2].split()]
nx, nw = [float(v) for v in sys.argv[3].split()]
print(nx + nw - 500 - wx, py + ph + 12 - wy, 500, 300, ww)
PY
)
# area <name>: crops that area out of a window screenshot into $tmp/<name>.bmp.
area() {
  loki screenshot --window "$W" -o "$tmp/$1.png" >/dev/null
  python3 - "$tmp/$1.png" "$tmp/$1.bmp" "$AREA" <<'PY'
import subprocess, sys
png, bmp, area = sys.argv[1:4]
x0, y0, w, h, ww = [float(v) for v in area.split()]
width_px = int(subprocess.check_output(["sips", "-g", "pixelWidth", png]).split()[-1])
# Points to pixels from the window's own width (2x on a retina display);
# the window's size is whatever it was left at, not a fixed 1000 points.
scale = round(width_px / ww) or 1
subprocess.check_call(["sips", "-c", str(int(h * scale)), str(int(w * scale)),
                       "--cropOffset", str(int(y0 * scale)), str(int(x0 * scale)),
                       "-s", "format", "bmp", png, "--out", bmp],
                      stdout=subprocess.DEVNULL)
PY
}
# colours <name>: how many distinct colours the crop holds.
colours() {
  python3 - "$tmp/$1.bmp" <<'PY'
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
}
# same <a> <b>: the two crops are the same picture. Two shots of an unchanged
# web view can differ by 1 in a colour channel (screenshot colour conversion),
# so a byte-equal hash is too strict: allow a per-channel difference of 2.
same() {
  python3 - "$tmp/$1.bmp" "$tmp/$2.bmp" <<'PY'
import sys
a, b = (open(p, "rb").read() for p in sys.argv[1:3])
sys.exit(0 if len(a) == len(b) and all(abs(x - y) <= 2 for x, y in zip(a, b)) else 1)
PY
}

sleep 1
area page
n=$(colours page)
[ "$n" -ge 12 ] || fail "the board area holds $n colours: the html board is not drawn"
echo "ok: the html board is drawn in the web view ($n colours)"

click live-board-prev
wait_for 5 "live-board to read $((N - 1))/$N: Notes" board_at 1 Notes
has_element live-board-markdown || fail "the markdown board is not drawn natively (no live-board-markdown)"
sleep 1.5
area notes
[ "$(colours notes)" -ge 12 ] || fail "the markdown board is not drawn"
same page notes && fail "the web view shows the same picture for both boards"
echo "ok: stepping back shows the markdown board (a different picture)"
click live-board-next
wait_for 5 "live-board to read $N/$N: Page" board_at 0 Page
click live-board-next
sleep 0.5
board_at 0 Page || fail "stepping past the last board wrapped"
echo "ok: prev/next step without wrapping"

# A push replaces what is showing, even from a step back.
click live-board-prev
wait_for 5 "live-board to read $((N - 1))/$N: Notes" board_at 1 Notes
naru_dev live board push --kind html --title Third '<html><body style="background:#fff"><h1>THIRD-BOARD-ZEBRA</h1></body></html>' >/dev/null
wait_for 10 "live-board to follow the push to $((N + 1))/$((N + 1)): Third" board_is "$((N + 1))/$((N + 1)): Third"
sleep 1.5
area third
same third page && fail "the web view still shows the previous board after the push"
echo "ok: the new board replaced what was showing"

# Leaving the screen takes the web view away: the area must not still hold
# the board's picture (a native view stays put unless it is hidden).
click nav-inbox
sleep 1
area off
same third off && fail "the web view still floats over the Inbox"
click nav-live
wait_for 5 live-board has_element live-board
sleep 1.5
area back
[ "$(colours back)" -ge 12 ] || fail "the board is not drawn after returning to Live"
same off back && fail "the area is unchanged after returning to Live"
echo "ok: the web view leaves with the Live screen and returns with it"
# A board cannot send the web view elsewhere: this one tries, by script and by
# meta refresh, to navigate to another site. The view must keep showing it.
naru_dev live board push --kind html --title Escape '<html><head><meta http-equiv="refresh" content="1;url=https://example.com/"></head><body style="background:#fff"><h1>STAY-PUT-ZEBRA</h1><script>setTimeout(function(){location.href="https://example.com/"},500)</script></body></html>' >/dev/null
wait_for 10 "live-board to read $((N + 2))/$((N + 2)): Escape" board_is "$((N + 2))/$((N + 2)): Escape"
sleep 1
area esc1
[ "$(colours esc1)" -ge 12 ] || fail "the Escape board is not drawn"
sleep 4
area esc2
same esc1 esc2 || fail "the Escape board navigated the web view away"
echo "ok: a board that tries to navigate away stays put"
echo "desktop-live-board-live: PASS"
