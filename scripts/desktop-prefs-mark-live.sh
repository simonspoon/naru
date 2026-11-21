#!/usr/bin/env bash
# Live check of the native desktop app's Appearance mark picker (naru task
# 2963, docs/desktop.md "Settings"): each skin card's preview is drawn and
# animates, and a custom skin's Export writes its document through the native
# save panel. macOS only, needs loki, jq, sips and python3 and a display.
# Expects the app already running via scripts/dev-desktop.sh (own
# NARU_DEV_DIR/NARU_DEV_PORT). Never the real install: every naru command and
# every file carries the dev NARU_* variables.
#
# Asserts:
#   - Settings > Appearance shows `prefs-skin-{waveform,face,blob}-preview`
#     (4rem squares) inside their cards, and a custom skin added through
#     `naru mark add` shows a card, a tile and an Export button;
#   - each built-in preview is drawn (many pixels differ from the card's
#     background) and moves (its pixels differ between samples over ~3 s), and
#     the three skins look different from each other;
#   - Export, accepted in the save panel as suggested (`<name>.html` in
#     ~/Downloads, deleted again on exit), writes a file byte-identical to the stored document, and the config is untouched.
# config.json is backed up first and restored on exit, and the skin removed.
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-prefs-mark-live: skipped (macOS only)"; exit 0; fi
fail() { echo "FAIL: $*" >&2; exit 1; }

. "$(dirname "$0")/desktop-live-lib.sh"
CFG="$DEV/config.json"
naru_dev() { NARU_HOME="$DEV" NARU_DB="$DEV/naru.db" NARU_CONFIG_FILE="$CFG" naru "$@"; }
PID=$(desktop_pid) || fail "naru-desktop is not running from $ROOT (scripts/dev-desktop.sh); or set NARU_DESKTOP_PID"
desktop_place "$PID"
W=$(loki windows --title Naru --pid "$PID" -f json | jq -r '.[0].window_id // empty')
[ -n "$W" ] || fail "no window titled Naru for pid $PID"
read -r WX WY WW WH < <(loki windows --pid "$PID" -f json | jq -r --argjson w "$W" '.[] | select(.window_id == $w) | .frame | "\(.x | floor) \(.y | floor) \(.width | floor) \(.height | floor)"') || fail "no frame for window $W"

tmp=$(mktemp -d)
had_cfg=0
[ -f "$CFG" ] && { had_cfg=1; cp -p "$CFG" "$tmp/config.json"; }
skin_name="live probe $$"
skin_id=""
cleanup() {
  [ -n "$skin_id" ] && naru_dev mark remove "$skin_id" >/dev/null 2>&1
  [ -n "${out:-}" ] && rm -f "$out"
  if [ "$had_cfg" = 1 ]; then cp -p "$tmp/config.json" "$CFG"; else rm -f "$CFG"; fi
  rm -rf "${tmp:?}"
  true
}
trap cleanup EXIT

loki tree "$W" --depth 1 -f json >/dev/null   # the throwaway query
sleep 1

element() { loki find "$W" --id "$1" -f json | jq -c '.[0] // empty'; }
has_element() { [ -n "$(loki find "$W" --id "$1" -f json | jq -r '.[0].identifier // empty')" ]; }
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
label() { loki find "$W" --id "$1" -f json | jq -r '.[0].title // empty'; }
shot() { loki screenshot --window "$W" -o "/tmp/desktop-prefs-mark-live-fail-$$.png" >/dev/null 2>&1 && echo "screenshot: /tmp/desktop-prefs-mark-live-fail-$$.png" >&2; true; }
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

# --- Pixels ----------------------------------------------------------------------
# `sig <png> x y w h` prints "<changed> <hash>": how many pixels in the region
# differ from its commonest colour by more than 40 in total, and a hash of the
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
# sample <ax id>: shoots the window and prints "<changed> <hash>" for the element's frame.
sample() {
  local fr x y w h
  fr=$(element "$1" | jq -r --argjson wx "$WX" --argjson wy "$WY" --argjson d "$DPR" \
    '.frame | "\(((.x - $wx) * $d) | floor) \(((.y - $wy) * $d) | floor) \((.width * $d) | floor) \((.height * $d) | floor)"')
  loki screenshot --window "$W" -o "$tmp/s.png" >/dev/null
  python3 -I "$pix" "$tmp/s.png" $fr
}

# --- 1. the previews are there ------------------------------------------------------
click nav-settings
click settings-tab-appearance
for id in waveform face blob; do
  wait_for 8 "the $id preview" has_element "prefs-skin-$id-preview"
done
echo "ok: the three built-in skins show a preview"

# A custom skin: through the CLI, so the app picks it up on its db change.
cat > "$tmp/skin.html" <<EOF
<!doctype html>
<html><head><meta charset="utf-8"><title>$skin_name</title></head>
<body><svg viewBox="0 0 64 64"><circle cx="32" cy="32" r="20" fill="none" stroke="#fff"/></svg></body></html>
EOF
skin_id=$(naru_dev mark add "$skin_name" --file "$tmp/skin.html" --quiet | jq -r '.id')
case "$skin_id" in custom-*) ;; *) fail "naru mark add answered no skin id: '$skin_id'" ;; esac
wait_for 8 "the custom skin's card" has_element "prefs-skin-$skin_id"
wait_for 3 "the custom skin's tile" has_element "prefs-skin-$skin_id-preview"
wait_for 3 "the custom skin's Export" has_element "prefs-skin-$skin_id-export"
has_element prefs-skin-face-export && fail "a built-in skin offers an Export"
echo "ok: custom skin $skin_id has a card, a tile and Export; built-ins have no Export"

# --- 2. drawn and moving -------------------------------------------------------------
reveal prefs-skin-waveform-preview
for id in waveform face blob; do
  hashes=""
  best=0
  for _ in 1 2 3 4 5 6; do
    read -r changed hash <<<"$(sample "prefs-skin-$id-preview")"
    [ "$changed" -gt "$best" ] && best=$changed
    hashes="$hashes $hash"
    sleep 0.6
  done
  distinct=$(printf '%s\n' $hashes | sort -u | wc -l | tr -d ' ')
  [ "$best" -ge 150 ] || { shot; fail "the $id preview looks empty (at most $best pixels differ from its background)"; }
  [ "$distinct" -ge 2 ] || { shot; fail "the $id preview never moved over 3.6 s"; }
  echo "ok: the $id preview is drawn ($best px) and moves ($distinct distinct frames of 6)"
done
read -r _ cwave <<<"$(sample prefs-skin-waveform-preview)"
read -r _ cface <<<"$(sample prefs-skin-face-preview)"
read -r _ cblob <<<"$(sample prefs-skin-blob-preview)"
[ "$cwave" != "$cface" ] && [ "$cface" != "$cblob" ] && [ "$cwave" != "$cblob" ] || fail "two skins draw the same picture"
echo "ok: the three skins look different"
[ -n "${NARU_MARK_SHOT:-}" ] && loki screenshot --window "$W" -o "$NARU_MARK_SHOT" >/dev/null && echo "screenshot: $NARU_MARK_SHOT"

# --- 3. Export ------------------------------------------------------------------------
before_cfg=$(shasum "$CFG" 2>/dev/null | cut -d' ' -f1 || true)
# The app suggests `<name>.html` in the person's Downloads folder; the save
# panel is a window of the app (title "Save"). It is accepted as offered, so
# the file's name is unique to this run and removed again on exit.
dl="$HOME/Downloads"
[ -d "$dl" ] || fail "no $dl: the app would suggest the temp dir instead"
out="$dl/$skin_name.html"
rm -f "$out"
click "prefs-skin-$skin_id-export"
save_window() { loki windows --pid "$PID" -f json | jq -r '[.[] | select(.title == "Save")][0].window_id // empty'; }
has_save() { [ -n "$(save_window)" ]; }
wait_for 8 "the save panel" has_save
SW=$(save_window)
name_now=$(loki find "$SW" --id saveAsNameTextField -f json | jq -r '.[0].value // empty')
[ "$name_now" = "$skin_name.html" ] || fail "the save panel suggests '$name_now', not '$skin_name.html'"
echo "ok: the save panel suggests $name_now"
loki click-element "$SW" --id OKButton >/dev/null
wait_for 8 "the exported file" test -s "$out"
cmp -s "$out" "$tmp/skin.html" || fail "the exported file differs from the stored document"
echo "ok: Export wrote the stored document byte for byte"
after_cfg=$(shasum "$CFG" 2>/dev/null | cut -d' ' -f1 || true)
[ "$before_cfg" = "$after_cfg" ] || fail "config.json changed by exporting"
echo "ok: config.json untouched by Export"

echo "desktop-prefs-mark-live: PASS"
