#!/usr/bin/env bash
# Live check of the native desktop app's theme mapping (naru task 2940,
# docs/desktop.md "Styling tokens"). macOS only, needs loki and a display.
# Expects the app already running via scripts/dev-desktop.sh (the dev env,
# ~/.naru-dev); pass NARU_DESKTOP_PID when several are running. Runs in
# parallel with other worktrees' runs: own NARU_DEV_DIR/NARU_DEV_PORT, input
# serialized by desktop-live-lib.sh.
#
# For the dark and the light built-in: `naru theme use <id>` in the dev config,
# then a write to a throwaway project so the app's `Changes` fires and it
# re-reads the appearance; then, within 5 s, the window's background pixel (a
# bare spot of the open project's board) must equal core's `bg` and `panel` slots composited as the app stacks them (`naru
# theme show <id>`), to within the display's colour conversion (see pixel()). The prior theme setting is
# restored and the project deleted on exit. Every naru command carries the dev
# NARU_HOME/NARU_DB/NARU_CONFIG_FILE.
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-theme-live: skipped (macOS only)"; exit 0; fi
fail() { echo "FAIL: $*" >&2; exit 1; }

. "$(dirname "$0")/desktop-live-lib.sh"
naru_dev() { NARU_HOME="$DEV" NARU_DB="$DEV/naru.db" NARU_CONFIG_FILE="$DEV/config.json" naru "$@"; }
PID=$(desktop_pid) || fail "naru-desktop is not running from $ROOT (scripts/dev-desktop.sh); or set NARU_DESKTOP_PID"
desktop_place "$PID"
W=$(loki windows --title Naru --pid "$PID" -f json | jq -r '.[0].window_id // empty')
[ -n "$W" ] || fail "no window titled Naru for pid $PID"

TMP=$(mktemp -d)
prior=$(jq -r '.appearance.theme // "system"' "$DEV/config.json" 2>/dev/null || echo system)
project=""
cleanup() {
  naru_dev theme use "$prior" >/dev/null 2>&1 || true
  [ -z "$project" ] || naru_dev project delete "$project" >/dev/null 2>&1 || true
  rm -rf "${TMP:?}"
}
trap cleanup EXIT
project=$(naru_dev project create "desktop-theme-live $$" --no-git | jq -r '.id')
[ -n "$project" ] || fail "could not create the throwaway project"

loki tree "$W" --depth 1 -f json >/dev/null   # the throwaway query
sleep 1
for _ in 1 2 3 4 5 6 7 8 9 10; do
  [ -n "$(loki find "$W" --id "nav-project-$project" -f json | jq -r '.[0].identifier // empty')" ] && break
  sleep 0.5
done
loki click-element "$W" --id "nav-project-$project" >/dev/null || fail "no nav row for project $project"
sleep 1

# pixel: the window's colour as `#rrggbb` at 80% across, 85% down (the empty
# board's background; nothing of the board's own reaches there), read from a
# `screencapture -l` of the window. GPUI paints sRGB and the compositor converts
# it to the display's space (Display P3 here); an 8-bit capture cannot be
# converted back exactly (sRGB f4 is P3 244.6, captured f5; ColorSync and the
# compositor even round some channels differently), so a channel within 1/255
# of the expected value counts as equal. Bare bg or bare panel is several units away.
# `loki screenshot` re-converts and lands further off, so it is not used.
pixel() {
  screencapture -x -o -l "$W" "$TMP/shot.png" || return 1
  sips -s format bmp "$TMP/shot.png" --out "$TMP/shot.bmp" >/dev/null 2>&1 || return 1
  python3 - "$TMP/shot.bmp" <<'EOF'
import struct, sys
d = open(sys.argv[1], 'rb').read()
off, = struct.unpack_from('<I', d, 10)
w, h, _, bpp = struct.unpack_from('<iiHH', d, 18)
x, y = int(w * 0.8), int(abs(h) * 0.85)
row = y if h < 0 else abs(h) - 1 - y
stride = (w * bpp // 8 + 3) & ~3
i = off + row * stride + x * bpp // 8
b, g, r = d[i], d[i + 1], d[i + 2]
print('#%02x%02x%02x' % (r, g, b))
EOF
}
# near <#rrggbb> <#rrggbb>: every channel within 1.
near() {
  python3 -c 'import sys; a, b = (bytes.fromhex(v.lstrip("#")) for v in sys.argv[1:3]); sys.exit(0 if len(a) == len(b) == 3 and all(abs(x - y) <= 1 for x, y in zip(a, b)) else 1)' "$1" "$2"
}

n=0
for id in dark light; do
  # Since task 2953 the screen panel is translucent over the shell's opaque
  # bg: `background` (bg at .6) over the dock's panel fill (panel at .85),
  # which leaves bg x .66 + panel x .34.
  want=$(naru_dev theme show "$id" | jq -r '.slots | "\(.bg) \(.panel)"' | python3 -c 'import sys; b, p = (bytes.fromhex(v.lstrip("#")) for v in sys.stdin.read().split()); print("#" + "".join("%02x" % round(x * 0.66 + y * 0.34) for x, y in zip(b, p)))')
  naru_dev theme use "$id" >/dev/null
  n=$((n + 1))
  naru_dev project update "$project" --description "theme $id ($n)" >/dev/null
  got=""
  for _ in $(seq 1 10); do
    got=$(pixel) || got=""
    [ -n "$got" ] && near "$got" "$want" && break
    sleep 0.5
  done
  { [ -n "$got" ] && near "$got" "$want"; } ||
    fail "$id: the window's background pixel is '$got' 5 s after naru theme use, want core's bg/panel composite $want (within 1/255 a channel)"
  echo "ok: $id background pixel $got = core bg/panel composite $want (within 1/255 a channel)"
done
echo "desktop-theme-live: PASS"
