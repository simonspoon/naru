#!/usr/bin/env bash
# Live check of the native desktop app's nav mark (naru task 3008,
# docs/desktop.md "The nav mark"). macOS only, needs loki, jq, sips and
# python3 and a display. Expects the app already running via
# scripts/dev-desktop.sh (own NARU_DEV_DIR/NARU_DEV_PORT). Never the real
# install: every file it touches is under the dev dir.
#
# Asserts:
#   - with appearance.nav-mark unset the nav shows `nav-mark`, drawn (many
#     pixels differ from its background) and moving between samples;
#   - Settings > Appearance `prefs-nav-mark` turns it off: `nav-mark` goes
#     within 3 s and config.json reads "nav-mark": "off";
#   - the same switch turns it back on: `nav-mark` returns within 3 s, drawn,
#     and the key is gone from config.json.
# config.json is backed up first and restored on exit.
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-nav-mark-live: skipped (macOS only)"; exit 0; fi
fail() { echo "FAIL: $*" >&2; exit 1; }

. "$(dirname "$0")/desktop-live-lib.sh"
CFG="$DEV/config.json"
PID=$(desktop_pid) || fail "naru-desktop is not running from $ROOT (scripts/dev-desktop.sh); or set NARU_DESKTOP_PID"
desktop_place "$PID"
W=$(loki windows --title Naru --pid "$PID" -f json | jq -r '.[0].window_id // empty')
[ -n "$W" ] || fail "no window titled Naru for pid $PID"
read -r WX WY WW WH < <(loki windows --pid "$PID" -f json | jq -r --argjson w "$W" '.[] | select(.window_id == $w) | .frame | "\(.x | floor) \(.y | floor) \(.width | floor) \(.height | floor)"') || fail "no frame for window $W"

tmp=$(mktemp -d)
had_cfg=0
[ -f "$CFG" ] && { had_cfg=1; cp -p "$CFG" "$tmp/config.json"; }
cleanup() {
  if [ "$had_cfg" = 1 ]; then cp -p "$tmp/config.json" "$CFG"; else rm -f "$CFG"; fi
  rm -rf "${tmp:?}"
  true
}
trap cleanup EXIT

loki tree "$W" --depth 1 -f json >/dev/null   # the throwaway query
sleep 1

element() { loki find "$W" --id "$1" -f json | jq -c '.[0] // empty'; }
has_element() { [ -n "$(loki find "$W" --id "$1" -f json | jq -r '.[0].identifier // empty')" ]; }
no_element() { ! has_element "$1"; }
reveal() {
  local fr wr y wx wy wh dy
  case "$1" in prefs-*) ;; *) return 0 ;; esac
  for _ in $(seq 40); do
    fr=$(loki find "$W" --id "$1" -f json | jq -r '.[0].frame | "\(.y|floor)"')
    wr=$(loki windows --title Naru --pid "$PID" -f json | jq -r '.[0].frame | "\(.x|floor) \(.y|floor) \(.height|floor)"')
    set -- "$1" "$fr" $wr
    y=$2 wx=$3 wy=$4 wh=$5
    if [ "$y" -lt $((wy + 175)) ]; then dy=-250
    elif [ "$y" -gt $((wy + wh - 90)) ]; then dy=250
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
shot() { loki screenshot --window "$W" -o "/tmp/desktop-nav-mark-live-fail-$$.png" >/dev/null 2>&1 && echo "screenshot: /tmp/desktop-nav-mark-live-fail-$$.png" >&2; true; }
wait_for() {
  local secs=$1 what=$2; shift 2
  local n=$((secs * 4))
  for _ in $(seq "$n"); do
    "$@" && return 0
    sleep 0.25
  done
  shot
  fail "$what (not within ${secs} s)"
}
nav_mark_cfg() { jq -r '.appearance["nav-mark"] // "unset"' "$CFG" 2>/dev/null || echo unset; }
cfg_is() { [ "$(nav_mark_cfg)" = "$1" ]; }

# --- Pixels ----------------------------------------------------------------------
# region. A tiny 8-bit PNG reader, since PIL is not a given.
pix="$tmp/pix.py"
cat > "$pix" <<'PY'
import sys, zlib, struct, hashlib

def load(path):
    d = open(path, 'rb').read()
    i, idat, w, h, ct = 8, b'', 0, 0, 2
    while i < len(d):
        n, t = struct.unpack('>I4s', d[i:i + 8])
        body = d[i + 8:i + 8 + n]
        if t == b'IHDR':
            w, h, depth, ct, _, _, il = struct.unpack('>IIBBBBB', body)
            assert depth == 8 and il == 0 and ct in (2, 6), (depth, ct, il)
        elif t == b'IDAT':
            idat += body
        i += 12 + n
    bpp = 4 if ct == 6 else 3
    raw = zlib.decompress(idat)
    stride = w * bpp
    rows, prev, p = [], bytearray(stride), 0
    for _ in range(h):
        f = raw[p]; line = bytearray(raw[p + 1:p + 1 + stride]); p += 1 + stride
        for x in range(stride):
            a = line[x - bpp] if x >= bpp else 0
            b = prev[x]
            c = prev[x - bpp] if x >= bpp else 0
            if f == 1: line[x] = (line[x] + a) & 255
            elif f == 2: line[x] = (line[x] + b) & 255
            elif f == 3: line[x] = (line[x] + (a + b) // 2) & 255
            elif f == 4:
                pa, pb, pc = abs(b - c), abs(a - c), abs(a + b - 2 * c)
                pr = a if pa <= pb and pa <= pc else (b if pb <= pc else c)
                line[x] = (line[x] + pr) & 255
        rows.append(line); prev = line
    return w, h, bpp, rows

w, h, bpp, rows = load(sys.argv[1])
x0, y0, rw, rh = (int(v) for v in sys.argv[2:6])
px = []
for y in range(max(0, y0), min(h, y0 + rh)):
    r = rows[y]
    for x in range(max(0, x0), min(w, x0 + rw)):
        o = x * bpp
        px.append((r[o], r[o + 1], r[o + 2]))
seen = {}
for p in px:
    seen[p] = seen.get(p, 0) + 1
bg = max(seen, key=seen.get)
changed = sum(1 for p in px if sum(abs(p[k] - bg[k]) for k in range(3)) > 40)
print(changed, hashlib.md5(bytes(v for p in px for v in p)).hexdigest())
PY
loki screenshot --window "$W" -o "$tmp/probe.png" >/dev/null
px_w=$(sips -g pixelWidth "$tmp/probe.png" | awk '/pixelWidth/ {print $2}')
DPR=$(( (px_w + WW / 2) / WW ))
[ "$DPR" -ge 1 ] || DPR=1
sample() {
  local fr
  fr=$(element "$1" | jq -r --argjson wx "$WX" --argjson wy "$WY" --argjson d "$DPR" \
    '.frame | "\(((.x - $wx) * $d) | floor) \(((.y - $wy) * $d) | floor) \((.width * $d) | floor) \((.height * $d) | floor)"')
  loki screenshot --window "$W" -o "$tmp/s.png" >/dev/null
  python3 -I "$pix" "$tmp/s.png" $fr
}
# drawn_and_moving <what>: the mark has >=150 changed pixels and >=2 distinct frames of 6.
drawn_and_moving() {
  local hashes="" best=0 changed hash distinct
  for _ in 1 2 3 4 5 6; do
    read -r changed hash <<<"$(sample nav-mark)"
    [ "$changed" -gt "$best" ] && best=$changed
    hashes="$hashes $hash"
    sleep 0.4
  done
  distinct=$(printf '%s\n' $hashes | sort -u | wc -l | tr -d ' ')
  [ "$best" -ge 150 ] || { shot; fail "$1: the nav mark looks empty (at most $best pixels differ)"; }
  [ "$distinct" -ge 2 ] || { shot; fail "$1: the nav mark never moved over 2.4 s"; }
  echo "ok: $1: the nav mark is drawn ($best px) and moves ($distinct distinct frames of 6)"
}

# --- 1. on by default -------------------------------------------------------------
if [ -f "$CFG" ]; then
  jq 'if .appearance then .appearance |= del(.["nav-mark"]) else . end' "$CFG" >"$tmp/c.json" && cp "$tmp/c.json" "$CFG"
fi
click nav-settings
click settings-tab-appearance
wait_for 8 "the nav mark with the setting unset" has_element nav-mark
drawn_and_moving "default"

# --- 2. off -----------------------------------------------------------------------
click prefs-nav-mark
wait_for 3 "the nav mark to go after the switch turned it off" no_element nav-mark
wait_for 3 "config.json to read nav-mark off" cfg_is off
echo "ok: the switch hides the nav mark and saves \"nav-mark\": \"off\""

# --- 3. back on -------------------------------------------------------------------
click prefs-nav-mark
wait_for 3 "the nav mark to return after the switch turned it on" has_element nav-mark
wait_for 3 "config.json to drop nav-mark" cfg_is unset
drawn_and_moving "re-enabled"
echo "PASS: desktop-nav-mark-live"
