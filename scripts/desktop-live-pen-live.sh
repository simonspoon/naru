#!/usr/bin/env bash
# Live check of the native desktop app's whiteboard pen (naru task 2984,
# docs/desktop.md "The pen"). macOS only, needs loki, sips, curl and a display.
# Expects the app already running via scripts/dev-desktop.sh (the dev env,
# ~/.naru-dev) and the dev serve on :7771. Never the real install.
#
# Starts a throwaway session (`naru live start --no-agent`), pushes a markdown
# board, opens Live and asserts:
#   - the pen (`live-board-pen`) turns on, and a real mouse drag on the board
#     draws a stroke (`live-board-ink` reads "ink: 1 strokes, 0 pictures,
#     unsent"), which serve's ink-state holds within 3 s in the web's shape;
#   - undo takes it back, clear wipes a redrawn board;
#   - a PNG on the clipboard pasted with cmd+v lands as a picture (the person's
#     clipboard text is saved and restored; skipped when it holds an image);
#   - a typed line sent with new ink carries it: the turn's ink PNG holds the
#     pen's magenta, and the ink is no longer unsent;
# then pushes an html board and asserts the pen shows its still
# (`live-board-still`, the web view hidden), a drag draws on it, and the turn
# sent carries a PNG with the html board's own pixels under the magenta ink.
# NARU_PEN_SHOT=<path> keeps a window screenshot of the html board with ink.
# The session (and its boards) end on exit.
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-live-pen-live: skipped (macOS only)"; exit 0; fi
fail() { echo "FAIL: $*" >&2; exit 1; }

. "$(dirname "$0")/desktop-live-lib.sh"
[ "$((10#$PORT))" != 7777 ] || fail "refusing port 7777 (the real install's)"
case "$DEV" in
  "$HOME/.naru"|"$HOME/.naru/"*|"$HOME/.mesa"|"$HOME/.mesa/"*|"$HOME/Library/Application Support/naru"*|"$HOME/Library/Application Support/Naru"*|"$HOME/Library/Application Support/mesa"*)
    echo "FAIL: refusing NARU_DEV_DIR=$DEV (the real install's data)" >&2; exit 1 ;;
esac
naru_dev() { NARU_HOME="$DEV" NARU_DB="$DEV/naru.db" naru "$@"; }
SERVE="http://127.0.0.1:$PORT"

PID=$(desktop_pid) || fail "naru-desktop is not running from $ROOT (scripts/dev-desktop.sh); or set NARU_DESKTOP_PID"
desktop_place "$PID"
W=$(loki windows --title Naru --pid "$PID" -f json | jq -r '.[0].window_id // empty')
[ -n "$W" ] || fail "no window titled Naru for pid $PID"

tmp=""
started=""
CLIP_PREV=""
CLIP_SAVED=""
restore() { if [ -s "$CLIP_PREV" ]; then pbcopy <"$CLIP_PREV"; else osascript -e 'set the clipboard to ""' >/dev/null; fi; }
cleanup() {
  [ -n "$CLIP_SAVED" ] && restore
  [ -n "$started" ] && naru_dev live stop >/dev/null 2>&1
  [ -n "$tmp" ] && rm -rf "${tmp:?}"
  true
}
trap cleanup EXIT
tmp=$(mktemp -d)
[ "$(naru_dev live status | jq -r '.id // empty')" = "" ] || fail "a live session is already running on the dev db; end it first"
started=1
sid=$(naru_dev live start --no-agent | jq -r '.id')
[ -n "$sid" ] || fail "could not start the throwaway live session"
echo "ok: started live session $sid"
md=$(naru_dev live board push --title PenNotes "# Pen check

Draw over this markdown board, ZEBRA-PEN." | jq -r '.id')

loki tree "$W" --depth 1 -f json >/dev/null   # the throwaway query
sleep 1

# The Live route and a docked Whiteboard panel each draw the tools strip, so
# a tool id can match twice: pick <id> answers the one just above the board
# that is drawn (the ink overlay), as "x y w h<TAB>title".
pick() {
  local all ink
  all=$(loki find "$W" --id "$1" -f json)
  ink=$(loki find "$W" --id live-board-ink -f json | jq -c '.[0].frame // null')
  python3 - "$all" "$ink" <<'PY'
import json, sys
els = json.loads(sys.argv[1] or "[]")
ink = json.loads(sys.argv[2] or "null")
if not els:
    sys.exit(0)
def score(e):
    f = e["frame"]
    if ink is None:
        return 0
    above = f["y"] <= ink["y"] and ink["x"] - 5 <= f["x"] <= ink["x"] + ink["width"] + 5
    return (0 if above else 1, abs(ink["y"] - f["y"]))
e = min(els, key=score)
f = e["frame"]
print(f'{f["x"]} {f["y"]} {f["width"]} {f["height"]}\t{e.get("title") or ""}')
PY
}
label() { pick "$1" | cut -f2; }
wait_for() {
  local secs=$1 what=$2; shift 2
  for _ in $(seq 1 $((secs * 2))); do "$@" && return 0; sleep 0.5; done
  fail "timed out after ${secs}s waiting for $what (live-board-ink: $(label live-board-ink))"
}
has_element() { [ -n "$(loki find "$W" --id "$1" -f json | jq -r '.[0].identifier // empty')" ]; }
click() {
  local f
  wait_for 10 "$1" has_element "$1"
  f=$(pick "$1" | cut -f1)
  read -r x y w h <<<"$f"
  loki click --pid "$PID" "$(python3 -c "print(int($x + $w / 2))")" "$(python3 -c "print(int($y + $h / 2))")" >/dev/null
}
label_is() { [ "$(label "$1")" = "$2" ]; }
board_named() { local l; l=$(label live-board); [ "${l#*: }" = "$1" ]; }
# draw <dy>: a real drag across the ink overlay, <dy> points below its top.
draw() {
  local f
  f=$(loki find "$W" --id live-board-ink -f json | jq -r '.[0].frame | "\(.x) \(.y) \(.width) \(.height)"')
  read -r x y w h <<<"$f"
  loki drag --pid "$PID" --steps 20 \
    "$(python3 -c "print(int($x + $w * 0.2))")" "$(python3 -c "print(int($y + $1))")" \
    "$(python3 -c "print(int($x + $w * 0.6))")" "$(python3 -c "print(int($y + $1 + 40))")" >/dev/null
}
saved_strokes() { curl -fsS "$SERVE/api/live/boards/$1/ink-state" | jq -r '"\(.state.strokes | length) \(.state.dirty)"'; }
saved_is() { [ "$(saved_strokes "$1")" = "$2" ]; }
# last_ink_turn: the newest user turn's id when it carries a picture.
last_ink_turn() {
  curl -fsS "$SERVE/api/live" | jq -r '[.turns[] | select(.role == "user" and .image_path != null)] | last | .id // empty'
}
# magenta <png>: how many pixels are the pen's colour; colours <png>: how many
# distinct colours.
png_stats() {
  sips -s format bmp "$1" --out "$1.bmp" >/dev/null
  python3 - "$1.bmp" <<'PY'
import struct, sys
d = open(sys.argv[1], "rb").read()
off = struct.unpack_from("<I", d, 10)[0]
w, h = struct.unpack_from("<ii", d, 18)
bpp = struct.unpack_from("<H", d, 28)[0] // 8
h = abs(h)
row = (w * bpp + 3) // 4 * 4
seen, pink = set(), 0
for y in range(h):
    base = off + y * row
    for x in range(w):
        b, g, r = d[base + x * bpp: base + x * bpp + 3]
        seen.add((r, g, b))
        if r > 230 and g < 90 and b > 180:
            pink += 1
print(pink, len(seen))
PY
}
# newer_ink_turn: a user turn with a picture newer than $prev_turn exists.
prev_turn=""
newer_ink_turn() { local t; t=$(last_ink_turn); [ -n "$t" ] && [ "$t" != "$prev_turn" ]; }
send_line() {
  click live-input
  loki type --window "$W" "$1" >/dev/null
  click live-send
}

click nav-live
wait_for 15 "the markdown board to show" board_named PenNotes
has_element live-board-markdown || fail "the markdown board is not drawn natively"

# ---- the pen on a markdown board ----
click live-board-pen
wait_for 5 "the pen to turn on" label_is live-board-pen "put the pen down"
has_element live-board-undo || fail "no undo while the pen is on"
draw 60
wait_for 5 "a stroke" label_is live-board-ink "ink: 1 strokes, 0 pictures, unsent"
echo "ok: a drag drew a stroke on the markdown board"
wait_for 5 "the stroke to be saved" saved_is "$md" "1 true"
echo "ok: serve's ink-state holds the stroke (dirty)"
click live-board-undo
wait_for 5 "undo" label_is live-board-ink "ink: 0 strokes, 0 pictures"
draw 60
draw 120
wait_for 5 "two strokes" label_is live-board-ink "ink: 2 strokes, 0 pictures, unsent"
click live-board-clear
wait_for 5 "clear" label_is live-board-ink "ink: 0 strokes, 0 pictures"
echo "ok: undo and clear"

# ---- a pasted picture ----
if osascript -e 'clipboard info' | grep -Eq 'PNGf|TIFF|furl|JPEG'; then
  echo "skip: the clipboard holds an image or files; not pasting"
else
  CLIP_PREV="$tmp/clip.txt"
  pbpaste >"$CLIP_PREV" 2>/dev/null || true
  base64 -D >"$tmp/pixel.png" <<<'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGP4z8DwHwAFAAH/q842iQAAAABJRU5ErkJggg=='
  sips -z 60 60 "$tmp/pixel.png" >/dev/null
  osascript -e "set the clipboard to (read (POSIX file \"$tmp/pixel.png\") as «class PNGf»)"
  CLIP_SAVED=1
  click live-board-ink
  loki key --window "$W" cmd+v >/dev/null
  wait_for 5 "the pasted picture" label_is live-board-ink "ink: 0 strokes, 1 pictures, unsent"
  restore; CLIP_SAVED=""
  has_element live-board-ink-image-1 || fail "the picture is not drawn"
  label_is live-board-pen "draw on the whiteboard" || fail "the pen did not go up after the paste"
  click live-board-ink-image-remove-1
  wait_for 5 "the picture removed" label_is live-board-ink "ink: 0 strokes, 0 pictures"
  echo "ok: cmd+v placed a picture on the board, x removed it"
  click live-board-pen
  wait_for 5 "the pen back on" label_is live-board-pen "put the pen down"
fi

# ---- the turn carries the ink ----
draw 80
wait_for 5 "a stroke to send" label_is live-board-ink "ink: 1 strokes, 0 pictures, unsent"
send_line "pen check markdown"
wait_for 10 "the turn with ink" newer_ink_turn
turn=$(last_ink_turn)
curl -fsS "$SERVE/api/live/turns/$turn/ink" -o "$tmp/md.png"
read -r pink n <<<"$(png_stats "$tmp/md.png")"
[ "$pink" -ge 20 ] || fail "the markdown turn's ink PNG holds $pink magenta pixels"
[ "$n" -ge 12 ] || fail "the markdown turn's ink PNG holds $n colours: no board under the ink"
echo "ok: the typed turn $turn carried the board with the ink ($pink magenta px, $n colours)"
wait_for 5 "the ink marked sent" label_is live-board-ink "ink: 1 strokes, 0 pictures"
wait_for 5 "the sent ink saved" saved_is "$md" "1 false"
echo "ok: sent ink stays on the board, no longer unsent"

# ---- an html board: the still ----
html=$(naru_dev live board push --kind html --title PenPage '<html><body style="background:#fff"><h1 style="color:#1a5">HELLO-HTML-PEN</h1><p style="color:#24c">a web board under the pen</p></body></html>' | jq -r '.id')
wait_for 10 "the html board to show" board_named PenPage
wait_for 10 "the still" has_element live-board-still
echo "ok: with the pen on the html board shows its still"
draw 70
wait_for 5 "a stroke on the still" label_is live-board-ink "ink: 1 strokes, 0 pictures, unsent"
if [ -n "${NARU_PEN_SHOT:-}" ]; then
  loki screenshot --window "$W" -o "$NARU_PEN_SHOT" >/dev/null
  echo "ok: screenshot $NARU_PEN_SHOT"
fi
send_line "pen check html"
prev_turn=$turn
wait_for 10 "the html turn with ink" newer_ink_turn
turn=$(last_ink_turn)
curl -fsS "$SERVE/api/live/turns/$turn/ink" -o "$tmp/html.png"
read -r pink n <<<"$(png_stats "$tmp/html.png")"
[ "$pink" -ge 20 ] || fail "the html turn's ink PNG holds $pink magenta pixels"
[ "$n" -ge 12 ] || fail "the html turn's ink PNG holds $n colours: not the board's pixels"
echo "ok: the html turn $turn carried the still with the ink ($pink magenta px, $n colours)"
saved_is "$html" "1 false" || wait_for 5 "the html ink saved" saved_is "$html" "1 false"
echo "PASS: desktop whiteboard pen"
