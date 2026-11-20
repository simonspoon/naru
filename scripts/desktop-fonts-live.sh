#!/usr/bin/env bash
# Live check of the native desktop app's bundled fonts (naru task 2941,
# docs/desktop.md "Styling tokens"). macOS only, needs loki and a display.
# Expects the app already running via scripts/dev-desktop.sh (the dev env,
# ~/.naru-dev); pass NARU_DESKTOP_PID when several are running. Its binary is
# the one checked. Runs in parallel with other worktrees' runs: own
# NARU_DEV_DIR/NARU_DEV_PORT, input serialized by desktop-live-lib.sh.
#
# Creates a throwaway project (so the nav has a known row), then starts three
# copies of that binary on the dev env, one after another, each under its own
# throwaway HOME (a first launch: dashboard, default size; nothing of the
# person's layout is read or written): two with the bundled fonts and one with
# NARU_DESKTOP_SYSTEM_FONTS=1 (the fonts not registered, so "Inter" falls back
# to the system font). Each one's nav is cropped below the title bar and the
# copy quit. PASS when every crop holds text (more than one colour), the two
# bundled crops are identical (so nothing but the fonts differs between runs)
# and the fallback crop differs from them. The project is deleted and a running
# copy killed on exit. Every naru command carries the dev
# NARU_HOME/NARU_DB/NARU_CONFIG_FILE.
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-fonts-live: skipped (macOS only)"; exit 0; fi
fail() { echo "FAIL: $*" >&2; exit 1; }

. "$(dirname "$0")/desktop-live-lib.sh"
naru_dev() { NARU_HOME="$DEV" NARU_DB="$DEV/naru.db" NARU_CONFIG_FILE="$DEV/config.json" naru "$@"; }
PID=$(desktop_pid) || fail "naru-desktop is not running from $ROOT (scripts/dev-desktop.sh); or set NARU_DESKTOP_PID"
desktop_place "$PID"
BIN=$(ps -o comm= -p "$PID")
[ -x "$BIN" ] || fail "cannot find pid $PID's binary ($BIN)"
window_of() { loki windows --title Naru --pid "$1" -f json | jq -r '.[0].window_id // empty'; }

TMP=$(mktemp -d)
project=""
copy=""
cleanup() {
  [ -z "$copy" ] || kill "$copy" 2>/dev/null || true
  [ -z "$project" ] || naru_dev project delete "$project" >/dev/null 2>&1 || true
  rm -rf "${TMP:?}"
}
trap cleanup EXIT
project=$(naru_dev project create "desktop-fonts-live $$" --no-git | jq -r '.id')
[ -n "$project" ] || fail "could not create the throwaway project"

# wait_row <window>: the throwaway project's nav row is in the tree.
wait_row() {
  loki tree "$1" --depth 1 -f json >/dev/null   # the throwaway query
  for _ in $(seq 1 20); do
    [ -n "$(loki find "$1" --id "nav-project-$project" -f json | jq -r '.[0].identifier // empty')" ] && return 0
    sleep 0.5
  done
  return 1
}

# crop <window> <out> <pid>: the nav's 240 x 360 pt below the 40 pt title bar
# (its traffic lights follow focus, so they stay out) of a `screencapture -l`
# of the window (the same pt box in every window), as raw pixels; prints the
# number of distinct colours in it.
crop() {
  screencapture -x -o -l "$1" "$TMP/shot.png" || return 1
  sips -s format bmp "$TMP/shot.png" --out "$TMP/shot.bmp" >/dev/null 2>&1 || return 1
  python3 - "$TMP/shot.bmp" "$2" "$(loki windows --title Naru --pid "$3" -f json | jq -r '.[0].frame.width // empty')" <<'EOF'
import struct, sys
d = open(sys.argv[1], 'rb').read()
off, = struct.unpack_from('<I', d, 10)
w, h, _, bpp = struct.unpack_from('<iiHH', d, 18)
pt_w = float(sys.argv[3]) if sys.argv[3] else w / 2
s = w / pt_w
cw, top, ch = int(240 * s), int(40 * s), min(int(400 * s), abs(h))
stride = (w * bpp // 8 + 3) & ~3
out, colours = bytearray(), set()
for y in range(top, ch):
    row = y if h < 0 else abs(h) - 1 - y
    i = off + row * stride
    for x in range(cw):
        p = d[i + x * bpp // 8:i + x * bpp // 8 + 3]
        out += p
        colours.add(bytes(p))
open(sys.argv[2], 'wb').write(out)
print(len(colours))
EOF
}

# shoot <name> [VAR=value...]: start a copy under $TMP/home-<name>, crop its
# nav into $TMP/<name>.raw (its colour count into $TMP/<name>.n), quit it.
# Run in this shell, not a $(...), so the EXIT trap still sees $copy.
shoot() {
  local name=$1 w=""; shift
  mkdir -p "$TMP/home-$name"
  env HOME="$TMP/home-$name" NARU_HOME="$DEV" NARU_DB="$DEV/naru.db" NARU_CONFIG_FILE="$DEV/config.json" \
    NARU_KB_DIR="$DEV/kb" NARU_HOOKS_FILE="$DEV/hooks.json" NARU_ATTACHMENTS_DIR="$DEV/attachments" \
    NARU_AUDIO_URL="http://127.0.0.1:7871" NARU_SERVE_URL="http://127.0.0.1:$PORT" \
    "$@" "$BIN" >"$TMP/$name.log" 2>&1 &
  copy=$!
  for _ in $(seq 1 40); do
    w=$(window_of "$copy")
    [ -n "$w" ] && break
    sleep 0.5
  done
  [ -n "$w" ] || fail "$name: the copy (pid $copy) opened no window: $(tail -3 "$TMP/$name.log")"
  wait_row "$w" || fail "$name: no nav row for project $project"
  sleep 1
  crop "$w" "$TMP/$name.raw" "$copy" >"$TMP/$name.n" || fail "$name: could not capture the window"
  kill "$copy" 2>/dev/null || true
  wait "$copy" 2>/dev/null || true
  copy=""
}

shoot bundled
shoot again
shoot fallback NARU_DESKTOP_SYSTEM_FONTS=1
n_bundled=$(cat "$TMP/bundled.n") n_again=$(cat "$TMP/again.n") n_fallback=$(cat "$TMP/fallback.n")

for n in "$n_bundled" "$n_again" "$n_fallback"; do
  [ "$n" -gt 1 ] || fail "a nav crop is one flat colour (bundled $n_bundled, again $n_again, fallback $n_fallback)"
done
cmp -s "$TMP/bundled.raw" "$TMP/again.raw" ||
  fail "two runs with the bundled fonts gave different nav crops, so a difference proves nothing"
cmp -s "$TMP/bundled.raw" "$TMP/fallback.raw" &&
  fail "the nav crops with the bundled fonts and with the system fallback are identical"
echo "ok: two bundled runs crop identical; the fallback differs (bundled $n_bundled colours, fallback $n_fallback)"
echo "desktop-fonts-live: PASS"
