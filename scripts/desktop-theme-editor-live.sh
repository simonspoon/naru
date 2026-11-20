#!/usr/bin/env bash
# Live check of the desktop app's theme editor preview (naru task 2949,
# docs/desktop.md "Appearance"). macOS only, needs loki, jq and a display.
# Expects the app already running via scripts/dev-desktop.sh (the dev env,
# ~/.naru-dev); pass NARU_DESKTOP_PID when several are running. Runs in
# parallel with other worktrees' runs: own NARU_DEV_DIR/NARU_DEV_PORT, input
# serialized by desktop-live-lib.sh.
#
# Settings > Appearance: Duplicate `dark` (a new custom theme, picked), then
#   - type #102030 into the editor's Background box: within 5 s the window's
#     background pixel turns to the new bg, while config.json is byte-identical
#     and `naru theme show` still has the old bg (nothing written before Save);
#   - Cancel: the pixel is back to the original and the box holds the old bg;
#   - type it again and Save: `naru theme show` has bg #102030 and the pixel
#     still shows it 2 s later.
# The pixel is a bare spot of the window (see pixel()); like
# desktop-theme-live.sh it is core's `bg` and `panel` slots composited as the app
# stacks its translucent screen panel (bg x .66 + panel x .34), checked within
# 1/255 a channel. The prior theme setting and config.json are restored and the
# duplicated theme deleted on exit. Every naru command carries the dev
# NARU_HOME/NARU_DB/NARU_CONFIG_FILE.
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-theme-editor-live: skipped (macOS only)"; exit 0; fi
fail() { echo "FAIL: $*" >&2; exit 1; }

. "$(dirname "$0")/desktop-live-lib.sh"
CFG="$DEV/config.json"
naru_dev() { NARU_HOME="$DEV" NARU_DB="$DEV/naru.db" NARU_CONFIG_FILE="$CFG" naru "$@"; }
PID=$(desktop_pid) || fail "naru-desktop is not running from $ROOT (scripts/dev-desktop.sh); or set NARU_DESKTOP_PID"
desktop_place "$PID"
W=$(loki windows --title Naru --pid "$PID" -f json | jq -r '.[0].window_id // empty')
[ -n "$W" ] || fail "no window titled Naru for pid $PID"

TMP=$(mktemp -d)
had_cfg=0
[ -f "$CFG" ] && { had_cfg=1; cp -p "$CFG" "$TMP/config.json"; }
before_ids=$(naru_dev theme list | jq -c '[.[] | select(.builtin | not) | .id]')
cleanup() {
  # Every custom theme this run made, then the config file as it was.
  naru_dev theme list 2>/dev/null | jq -r --argjson before "$before_ids" \
    '.[] | select((.builtin | not) and (.id as $i | $before | index($i) | not)) | .id' |
    while read -r id; do naru_dev theme delete "$id" >/dev/null 2>&1 || true; done
  if [ "$had_cfg" = 1 ]; then cp -p "$TMP/config.json" "$CFG"; else rm -f "$CFG"; fi
  rm -rf "${TMP:?}"
  true
}
trap cleanup EXIT

loki tree "$W" --depth 1 -f json >/dev/null   # the throwaway query
sleep 1

has_element() { [ -n "$(loki find "$W" --id "$1" -f json | jq -r '.[0].identifier // empty')" ]; }
# reveal <ax id>: wheel-scrolls the Settings pane until the element sits inside
# the window (an offscreen or clipped element "clicks" without effect), as
# desktop-prefs-live.sh does.
reveal() {
  local fr wr y wx wy wh dy
  case "$1" in prefs-*) ;; *) return 0 ;; esac
  for _ in $(seq 40); do
    fr=$(loki find "$W" --id "$1" -f json | jq -r '.[0].frame | "\(.y|floor) \(.height|floor)"')
    wr=$(loki windows --title Naru --pid "$PID" -f json | jq -r '.[0].frame | "\(.x|floor) \(.y|floor) \(.height|floor)"')
    read -r y h <<<"$fr"
    read -r wx wy wh <<<"$wr"
    if [ "$y" -lt $((wy + 175)) ]; then dy=-250
    elif [ $((y + h)) -gt $((wy + wh - 70)) ]; then dy=250
    else return 0; fi
    loki wheel --window "$W" $((wx + 700)) $((wy + 400)) "0,$dy" >/dev/null
    sleep 0.15
  done
  return 0
}
click() {
  for _ in 1 2 3 4 5 6 7 8 9 10; do
    if has_element "$1"; then
      reveal "$1"
      loki click-element "$W" --id "$1" >/dev/null && return 0
    fi
    sleep 0.5
  done
  fail "no element $1"
}
value() { loki find "$W" --id "$1" -f json | jq -r '.[0].value // empty'; }
shot() { loki screenshot --window "$W" -o "/tmp/desktop-theme-editor-live-fail-$$.png" >/dev/null 2>&1 && echo "screenshot: /tmp/desktop-theme-editor-live-fail-$$.png" >&2; true; }
wait_for() {
  local secs=$1 what=$2; shift 2
  for _ in $(seq $((secs * 4))); do
    "$@" && return 0
    sleep 0.25
  done
  shot
  fail "$what (not within ${secs} s)"
}
# type_over <id> <text>: replace the box's text, checked through its AX value
# and retried (a select-all that lands before the box has focus appends).
type_over() {
  for _ in 1 2 3; do
    click "$1"; sleep 0.3
    loki key --window "$W" cmd+a >/dev/null; sleep 0.2
    loki type --window "$W" "$2" >/dev/null; sleep 0.3
    [ "$(value "$1")" = "$2" ] && return 0
  done
  shot; fail "could not type '$2' into $1 (it holds '$(value "$1")')"
}

# pixel: the window's colour as `#rrggbb` at 90% across, 85% down (right of
# the Settings body, which is capped at 960px, so bare backdrop), from a
# `screencapture -l` of the window (desktop-theme-live.sh explains why not
# `loki screenshot`, and the 1/255 slack).
pixel() {
  screencapture -x -o -l "$W" "$TMP/shot.png" || return 1
  sips -s format bmp "$TMP/shot.png" --out "$TMP/shot.bmp" >/dev/null 2>&1 || return 1
  python3 - "$TMP/shot.bmp" <<'EOF'
import struct, sys
d = open(sys.argv[1], 'rb').read()
off, = struct.unpack_from('<I', d, 10)
w, h, _, bpp = struct.unpack_from('<iiHH', d, 18)
x, y = int(w * 0.9), int(abs(h) * 0.85)
row = y if h < 0 else abs(h) - 1 - y
stride = (w * bpp // 8 + 3) & ~3
i = off + row * stride + x * bpp // 8
b, g, r = d[i], d[i + 1], d[i + 2]
print('#%02x%02x%02x' % (r, g, b))
EOF
}
near() {
  python3 -c 'import sys; a, b = (bytes.fromhex(v.lstrip("#")) for v in sys.argv[1:3]); sys.exit(0 if len(a) == len(b) == 3 and all(abs(x - y) <= 1 for x, y in zip(a, b)) else 1)' "$1" "$2"
}
# composite <bg> <panel>: what a bare spot shows for those slots.
composite() {
  python3 -c 'import sys; b, p = (bytes.fromhex(v.lstrip("#")) for v in sys.argv[1:3]); print("#" + "".join("%02x" % round(x * 0.66 + y * 0.34) for x, y in zip(b, p)))' "$1" "$2"
}
got=""
pixel_near() { got=$(pixel) || got=""; [ -n "$got" ] && near "$got" "$1"; }

# --- open the tab and duplicate dark ---------------------------------------------
click nav-settings
click settings-tab-appearance
click prefs-theme-dark-copy
new_id() {
  id=$(jq -r '.appearance.theme // empty' "$CFG" 2>/dev/null)
  case "$id" in custom-*) echo "$before_ids" | jq -e --arg i "$id" 'index($i) | not' >/dev/null ;; *) return 1 ;; esac
}
wait_for 5 "config.json appearance.theme to name a new custom theme" new_id
echo "ok: Duplicate dark made $id and picked it"
wait_for 5 "the editor's Background box" has_element prefs-theme-slot-bg
read -r bg0 panel <<<"$(naru_dev theme show "$id" | jq -r '.slots | "\(.bg) \(.panel)"')"
want0=$(composite "$bg0" "$panel")
want1=$(composite "#102030" "$panel")
wait_for 5 "the window to show $id (pixel '$got', want $want0)" pixel_near "$want0"
echo "ok: window pixel $got = $id bg $bg0 composite $want0"

# --- live preview, nothing written -------------------------------------------------
cfg_sum=$(shasum "$CFG" | cut -d' ' -f1)
cp -p "$CFG" "$TMP/before-edit.json"
type_over prefs-theme-slot-bg "#102030"
wait_for 5 "the window to preview bg #102030 (pixel '$got', want $want1)" pixel_near "$want1"
[ "$(shasum "$CFG" | cut -d' ' -f1)" = "$cfg_sum" ] ||
  fail "config.json changed before Save: $(diff <(jq -S . "$TMP/before-edit.json") <(jq -S . "$CFG") | head -20)"
[ "$(naru_dev theme show "$id" | jq -r '.slots.bg')" = "$bg0" ] || fail "the theme's bg was stored before Save"
echo "ok: preview before Save: pixel $got = #102030 composite $want1; config.json and $id untouched"

# --- Cancel reverts ------------------------------------------------------------------
click prefs-theme-cancel
wait_for 5 "Cancel to put the window back (pixel '$got', want $want0)" pixel_near "$want0"
box_is() { [ "$(value prefs-theme-slot-bg)" = "$1" ]; }
wait_for 3 "the Background box back to $bg0" box_is "$bg0"
[ "$(naru_dev theme show "$id" | jq -r '.slots.bg')" = "$bg0" ] || fail "Cancel stored something"
echo "ok: Cancel: pixel $got = original $want0, box back to $bg0"

# --- Save persists -------------------------------------------------------------------
type_over prefs-theme-slot-bg "#102030"
wait_for 5 "the preview again (pixel '$got', want $want1)" pixel_near "$want1"
click prefs-theme-save
stored() { [ "$(naru_dev theme show "$id" | jq -r '.slots.bg')" = "#102030" ]; }
wait_for 5 "naru theme show $id to have bg #102030" stored
sleep 2
pixel_near "$want1" || { shot; fail "after Save the pixel is '$got', want $want1"; }
echo "ok: Save stored bg #102030 in $id and the pixel stays $got"

echo "desktop-theme-editor-live: PASS"
