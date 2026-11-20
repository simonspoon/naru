#!/usr/bin/env bash
# Live check of the Files, Git and Terminal polish (naru task 2952,
# crates/naru-desktop/VISUAL.md sections Files, Git, Terminal). macOS only,
# needs loki, khora, jq, git, sips, python3 and a display. Expects the app
# already running via scripts/dev-desktop.sh (the dev env, ~/.naru-dev) and the
# dev serve on :7771 (scripts/dev-env.sh). Runs in parallel with other
# worktrees' runs: own NARU_DEV_DIR/NARU_DEV_PORT, input serialized by
# desktop-live-lib.sh. Never the real install: it refuses :7777.
#
# It re-takes the three groups' web/native pairs, the web viewport set to the
# native window's size at its pixel ratio, dark then light:
#   <out>/<theme>/{files,files--editor,git,git--diff,git--history,git--refs,terminal}-{native,web}.png
# <out> is $NARU_AUDIT_OUT or $TMPDIR/naru-polish-phase9; screenshots never go
# in the repo. Along the way it asserts what the polish must keep, by AX id
# (the three tabs with "(selected)", the tree and its rows, an open file's
# editor and status bar, the git status rows and the diff in both modes, the
# history list, the terminal grid answering an echo) and that the theme reached
# the surface, by sampling the native screenshot's pixels:
#   - the editor shows the Prism keyword colour of the scheme (#569cd6 dark,
#     #0000ff light, task 2952 files #1) and string colour;
#   - the diff has green-tinted (added) and red-tinted (removed) rows;
#   - the terminal's background is the theme's --bg and a printed ANSI black block is
#     xterm's #2e3436 (red reads red), in both themes.
# It seeds a temp git repo (main.rs, README.md, two commits, one uncommitted
# edit) and a project over it on the dev db; both are deleted on exit and the
# theme in force before the run is put back. Every naru command carries the
# dev NARU_HOME/NARU_DB.
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-polish-phase9-live: skipped (macOS only)"; exit 0; fi
fail() { echo "FAIL: $*" >&2; exit 1; }

. "$(dirname "$0")/desktop-live-lib.sh"
[ "$((10#$PORT))" != 7777 ] || fail "refusing port 7777 (the real install's)"
SERVE="http://127.0.0.1:$PORT"
OUT="${NARU_AUDIT_OUT:-${TMPDIR:-/tmp}/naru-polish-phase9}"
SETTLE="${NARU_AUDIT_SETTLE:-1.5}"
naru_dev() { NARU_HOME="$DEV" NARU_DB="$DEV/naru.db" naru "$@"; }

PID=$(desktop_pid) || fail "naru-desktop is not running from $ROOT (scripts/dev-desktop.sh); or set NARU_DESKTOP_PID"
desktop_place "$PID"
W=$(loki windows --title Naru --pid "$PID" -f json | jq -r '.[0].window_id // empty')
[ -n "$W" ] || fail "no window titled Naru for pid $PID"
curl -fsS "$SERVE/api/projects" >/dev/null || fail "dev serve is not answering at $SERVE"

# The web viewport is the native window's size (points) at its pixel ratio.
read -r WX WY WW WH < <(loki windows --pid "$PID" -f json | jq -r --argjson w "$W" '.[] | select(.window_id == $w) | .frame | "\(.x | floor) \(.y | floor) \(.width | floor) \(.height | floor)"') || fail "no frame for window $W"
mkdir -p "$OUT"
loki screenshot --window "$W" -o "$OUT/.probe.png" >/dev/null
px=$(sips -g pixelWidth "$OUT/.probe.png" | awk '/pixelWidth/ {print $2}')
DPR=$(( (px + WW / 2) / WW ))
[ "$DPR" -ge 1 ] || DPR=1
rm -f "$OUT/.probe.png"

prev_theme=$(jq -r '.appearance.theme // "system"' "$DEV/config.json" 2>/dev/null || echo system)
[ -n "$prev_theme" ] || prev_theme=system
project=""
tmp=""
S=""
cleanup() {
  [ -n "$S" ] && khora kill "$S" >/dev/null 2>&1
  [ -n "$project" ] && naru_dev project delete "$project" >/dev/null 2>&1
  [ -n "$tmp" ] && rm -rf "${tmp:?}"
  naru_dev theme use "$prev_theme" >/dev/null 2>&1
  true
}
trap cleanup EXIT

# --- Seed ----------------------------------------------------------------------
tmp=$(mktemp -d /tmp/naru-p9.XXXXXX)
repo="$tmp/repo"
g() { git -C "$repo" -c user.name=t -c user.email=t@t -c commit.gpgsign=false "$@"; }
mkdir -p "$repo"
g init -q -b main
cat > "$repo/main.rs" <<'RS'
//! A small tally of word lengths.
use std::collections::HashMap;

struct Tally {
    counts: HashMap<usize, u32>,
    label: &'static str,
}

impl Tally {
    fn new(label: &'static str) -> Self {
        Tally { counts: HashMap::new(), label }
    }
}

fn main() {
    let mut t = Tally::new("words");
    let pi: f64 = 3.14159; // not quite
    println!("{} {pi:.2} {}", t.label, 0x2a);
}
RS
printf '# Audit repo\n\nA **small** project with `code` and a list:\n\n- one\n- two\n' > "$repo/README.md"
printf 'keep\nold line\nkeep too\n' > "$repo/notes.txt"
g add .
g commit -q -m "Add the tally"
printf 'keep\nnew line\nkeep too\nanother line\n' > "$repo/notes.txt"
g add notes.txt
g commit -q -m "Reword the notes"
sed -i '' 's/"words"/"letters"/' "$repo/main.rs"
name="desktop-polish-phase9-live $$"
project=$(naru_dev project create "$name" --no-git --path "$repo" | jq -r '.id')
[ -n "$project" ] || fail "could not create the throwaway project"
echo "ok: seeded project $project over $repo; window ${WW}x${WH} @${DPR}x"

# --- Drivers -------------------------------------------------------------------
S=$(khora launch --window-size "${WW}x${WH}" -f json | jq -r '.session_id // .id // empty')
[ -n "$S" ] || fail "khora launch gave no session"
khora set-viewport "$S" "${WW}x${WH}" "$DPR" >/dev/null

loki tree "$W" --depth 1 -f json >/dev/null   # the throwaway query
sleep 1
element() { loki find "$W" --id "$1" -f json | jq -c --arg id "$1" '[.[] | select(.identifier == $id)] | .[0] // empty'; }
has_element() { [ -n "$(element "$1")" ]; }
click() {
  for _ in $(seq 20); do
    if has_element "$1"; then
      loki click-element "$W" --id "$1" >/dev/null && return 0
    fi
    sleep 0.25
  done
  fail "no element $1"
}
wait_for() {
  local what=$1; shift
  for _ in $(seq 80); do "$@" && return 0; sleep 0.25; done
  fail "$what (not within 20 s)"
}
label() { element "$1" | jq -r '.title // empty'; }
label_is() { [ "$(label "$1")" = "$2" ]; }
# click_until <ax id> <command...>: clicks until the command holds (up to 5
# clicks, each given 6 s), for a click that can be lost while the app is busy
# (a cold start, a repo being read, a text field holding the keyboard).
click_until() {
  local id=$1 _t _w
  shift
  for _t in 1 2 3 4 5; do
    click "$id"
    for _w in $(seq 24); do "$@" && return 0; sleep 0.25; done
  done
  fail "clicking $id never made: $*"
}
gone() { ! has_element "$1"; }
# open_tab <ax id> <label>: clicks a project tab until it reads selected. A
# click can be lost while a text field (the editor, the commit subject) holds
# the keyboard, or while the app is busy repainting, so one click is not enough.
open_tab() {
  local id=$1 want=$2 _t _w
  for _t in 1 2 3 4 5; do
    click "$id"
    for _w in $(seq 16); do label_is "$id" "$want" && return 0; sleep 0.25; done
  done
  fail "$id never read '$want'"
}
label_has() { label "$1" | grep -Eq -- "$2"; }
key() { loki key --window "$W" "$1" >/dev/null; }
typ() { loki type --window "$W" "$1" >/dev/null; }
web() { khora navigate "$S" "$SERVE/#$1" >/dev/null; }
reload_web() { khora navigate "$S" about:blank >/dev/null; khora navigate --no-cache "$S" "$SERVE/#/" >/dev/null; sleep 2; }

# --- Pixels --------------------------------------------------------------------
# A tiny PNG reader (8-bit, non-interlaced), since neither PIL nor ImageMagick
# is a given. `count` prints how many pixels in a region (points, relative to
# the window, scaled by the pixel ratio) are within a tolerance of a colour;
# `tint` how many are tinted towards green (g) or red (r) over the region's
# background (its commonest colour); `at` one pixel.
pix=$(mktemp "$tmp/pix.XXXXXX.py")
cat > "$pix" <<'PY'
import sys, zlib, struct

def load(path):
    d = open(path, 'rb').read()
    assert d[:8] == b'\x89PNG\r\n\x1a\n'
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
    rows, prev = [], bytearray(stride)
    p = 0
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

def px(img, x, y):
    w, h, bpp, rows = img
    x = max(0, min(w - 1, x)); y = max(0, min(h - 1, y))
    r = rows[y]; o = x * bpp
    return r[o], r[o + 1], r[o + 2]

cmd, path = sys.argv[1], sys.argv[2]
img = load(path)
if cmd == 'at':
    x, y = int(sys.argv[3]), int(sys.argv[4])
    print('%d %d %d' % px(img, x, y))
else:
    x0, y0, rw, rh = (int(v) for v in sys.argv[3:7])
    n = 0
    if cmd == 'count':
        want, tol = [int(v) for v in sys.argv[7].split(',')], int(sys.argv[8])
        for y in range(y0, y0 + rh):
            for x in range(x0, x0 + rw):
                p = px(img, x, y)
                if all(abs(p[k] - want[k]) <= tol for k in range(3)): n += 1
    elif cmd == 'tint':
        # Pixels whose shift from the region's background (its commonest
        # colour) leans green (or red): that channel's shift leads the other
        # two by margin. A raw channel lead misses a light theme's rows: the
        # .12 line alpha of --green #0e7440 over a near-white card is
        # (218,229,227), green over blue by 2, but 13 greener than the card.
        ch, margin = sys.argv[7], int(sys.argv[8])
        seen = {}
        for y in range(y0, y0 + rh):
            for x in range(x0, x0 + rw):
                p = px(img, x, y)
                seen[p] = seen.get(p, 0) + 1
        br, bg, bb = max(seen, key=seen.get)
        for y in range(y0, y0 + rh):
            for x in range(x0, x0 + rw):
                r, g, b = px(img, x, y)
                r, g, b = r - br, g - bg, b - bb
                if ch == 'g' and g - r >= margin and g - b >= margin // 2: n += 1
                if ch == 'r' and r - g >= margin and r - b >= margin // 2: n += 1
    print(n)
PY
# region <ax id>: "x y w h" in the screenshot's pixels (the element's frame is
# in screen points).
region() {
  element "$1" | jq -r --argjson wx "$WX" --argjson wy "$WY" --argjson d "$DPR" \
    '.frame | "\(((.x - $wx) * $d) | floor) \(((.y - $wy) * $d) | floor) \((.width * $d) | floor) \((.height * $d) | floor)"'
}
# count_near <png> <ax id> <hex rrggbb> <tolerance>
count_near() {
  local r g b
  r=$((16#${3:0:2})); g=$((16#${3:2:2})); b=$((16#${3:4:2}))
  python3 -I "$pix" count "$1" $(region "$2") "$r,$g,$b" "$4"
}
tint_in() { python3 -I "$pix" tint "$1" $(region "$2") "$3" "$4"; }
# bg_near <png> <ax id> <hex>: the pixel at the element's bottom-right corner
# (inset a little) is within 10 per channel of the colour.
bg_near() {
  local x y w h r g b got
  read -r x y w h < <(region "$2")
  got=$(python3 -I "$pix" at "$1" $((x + w - 12 * DPR)) $((y + h - 8 * DPR)))
  r=$((16#${3:0:2})); g=$((16#${3:2:2})); b=$((16#${3:4:2}))
  local want=$3
  set -- $got $r $g $b
  [ $(( $1 > $4 ? $1 - $4 : $4 - $1 )) -le 10 ] && [ $(( $2 > $5 ? $2 - $5 : $5 - $2 )) -le 10 ] \
    && [ $(( $3 > $6 ? $3 - $6 : $6 - $3 )) -le 10 ] || { echo "got rgb($got), want #$want" >&2; return 1; }
}

dir=""
shots=0
snap() {
  sleep "$SETTLE"
  loki screenshot --window "$W" -o "$dir/$1-native.png" >/dev/null
  khora screenshot "$S" --viewport -o "$dir/$1-web.png" >/dev/null
  [ -s "$dir/$1-native.png" ] && [ -s "$dir/$1-web.png" ] || fail "shot $1 is missing an image"
  shots=$((shots + 1))
  echo "ok: $dir/$1-{native,web}.png"
}
# The theme's --bg, the dark and light built-ins' (themes.css).
bg_hex() { if [ "$1" = dark ]; then echo 060a10; else echo f4f7fa; fi; }

ansi='printf "\033[40m          \033[41m          \033[42m          \033[0m XXXX\n"'

for theme in dark light; do
  naru_dev theme use "$theme" >/dev/null
  dir="$OUT/$theme"
  rm -rf "${dir:?}"
  mkdir -p "$dir"
  reload_web
  # The app re-reads the theme on its next data change: make one, then hold
  # until the window's own background is the scheme's (light: bright).
  naru_dev project update "$project" --description "theme $theme" >/dev/null
  window_is_theme() {
    loki screenshot --window "$W" -o "$tmp/theme.png" >/dev/null || return 1
    set -- $(python3 -I "$pix" at "$tmp/theme.png" $((WW * DPR * 8 / 10)) $((WH * DPR * 85 / 100)))
    if [ "$theme" = dark ]; then [ "$1" -lt 80 ]; else [ "$1" -gt 160 ]; fi
  }
  # The dev config is shared: another session's script may set its own theme
  # in between, so assert this one again (up to 4 times) before giving up.
  for _try in 1 2 3 4; do
    for _w in $(seq 20); do window_is_theme && break 2; sleep 0.25; done
    naru_dev theme use "$theme" >/dev/null
    naru_dev project update "$project" --description "theme $theme retry $_try" >/dev/null
  done
  wait_for "the app to take the $theme theme" window_is_theme
  if [ "$theme" = dark ]; then kw=569cd6; str=ce9178; else kw=0000ff; str=a31515; fi

  # --- Files ---------------------------------------------------------------------
  click "nav-project-$project"
  open_tab project-tab-files "Files (selected)"
  wait_for "the file tree" has_element files-tree
  wait_for "main.rs in the tree" has_element file-row-main.rs
  has_element file-row-README.md || fail "no README.md row"
  click_until file-row-README.md has_element file-markdown
  web "/projects/$project/files"; sleep 1.5; khora click "$S" 'li[data-upload-path="README.md"]' >/dev/null
  snap files
  click_until file-row-main.rs has_element file-status
  label_is file-status-language rust || fail "the language reads '$(label file-status-language)'"
  wait_for "the editor" has_element file-view
  web "/projects/$project/files"; sleep 1.5; khora click "$S" 'li[data-upload-path="main.rs"]' >/dev/null
  snap files--editor
  n=$(count_near "$dir/files--editor-native.png" file-view "$kw" 24)
  [ "$n" -ge 10 ] || fail "$theme: the editor shows $n pixels near the Prism keyword colour #$kw (want >= 10)"
  n=$(count_near "$dir/files--editor-native.png" file-view "$str" 24)
  [ "$n" -ge 10 ] || fail "$theme: the editor shows $n pixels near the Prism string colour #$str (want >= 10)"
  echo "ok: $theme: the editor's tokens are the Prism palette's (#$kw keywords, #$str strings)"

  # --- Git -----------------------------------------------------------------------
  open_tab project-tab-git "Git (selected)"
  wait_for "the changed file's row" has_element git-file-changes-main.rs
  web "/projects/$project/git"; snap git
  click_until git-file-changes-main.rs has_element git-diff
  has_element git-diff-split || fail "no split diff"
  web "/projects/$project/git"; sleep 1.5; khora click "$S" '.git-wt-row .git-wt-main' >/dev/null
  snap git--diff
  a=$(tint_in "$dir/git--diff-native.png" git-diff g 8)
  d=$(tint_in "$dir/git--diff-native.png" git-diff r 8)
  [ "$a" -ge 200 ] || fail "$theme: the diff has $a green-tinted pixels (want >= 200)"
  [ "$d" -ge 200 ] || fail "$theme: the diff has $d red-tinted pixels (want >= 200)"
  echo "ok: $theme: the diff's added ($a px) and removed ($d px) rows are tinted"
  click_until git-diff-mode-inline has_element git-diff-unified
  click_until git-diff-mode-split has_element git-diff-split
  click_until git-mode-history has_element git-history
  web "/projects/$project/git"; sleep 1.5; khora click "$S" '.git-mode-row .git-mode-toggle button:nth-child(2)' >/dev/null
  snap git--history
  click_until git-mode-tree has_element git-commit-amend
  click_until git-refs-toggle has_element git-refs
  web "/projects/$project/git"; sleep 1.5; khora click "$S" '.git-refs-button' >/dev/null
  snap git--refs
  click_until git-refs-toggle gone git-refs

  # --- Terminal ------------------------------------------------------------------
  open_tab project-tab-terminal "Terminal (selected)"
  wait_for "the grid" has_element terminal-grid
  # A cold shell (zsh start-up) drops what is typed before its prompt is up:
  # wait for the prompt, and type again (after a Ctrl-C) if the line never lands.
  wait_for "the shell's prompt" label_has terminal-grid '[^[:space:]]'
  click terminal-grid
  sleep 1
  for _try in 1 2 3; do
    typ "$ansi"; key return
    for _w in $(seq 32); do
      label_has terminal-grid '^ +XXXX$' && break 2
      sleep 0.25
    done
    key ctrl+c
  done
  wait_for "the shell's colour line" label_has terminal-grid '^ +XXXX$'
  web "/projects/$project/terminal"; sleep 3
  khora click "$S" .xterm >/dev/null; khora type-keys "$S" .xterm-helper-textarea "$ansi" >/dev/null; khora key "$S" Enter >/dev/null
  # The theme is the dev config's, shared with every other session's scripts:
  # take the shot, and if the grid's background is not this theme's, assert
  # the theme again and re-take it (the pixel, not a timeout, is the judge).
  ok=0
  for _try in 1 2 3 4; do
    [ "$_try" -eq 1 ] || shots=$((shots - 1))
    snap terminal
    if bg_near "$dir/terminal-native.png" terminal-grid "$(bg_hex "$theme")"; then ok=1; break; fi
    naru_dev theme use "$theme" >/dev/null
    naru_dev project update "$project" --description "theme $theme again $_try" >/dev/null
    wait_for "the app to take the $theme theme" window_is_theme
  done
  [ "$ok" -eq 1 ] || fail "$theme: the terminal's background is not the theme's --bg"
  # ANSI black is xterm's #2e3436 (not a true black, and not --bg), and ANSI
  # red reads red; the screenshot is colour-managed, so red is a tint test.
  n=$(count_near "$dir/terminal-native.png" terminal-grid 2e3436 20)
  [ "$n" -ge 200 ] || fail "$theme: the ANSI black block shows $n pixels at xterm's #2e3436 (want >= 200)"
  n=$(tint_in "$dir/terminal-native.png" terminal-grid r 100)
  [ "$n" -ge 200 ] || fail "$theme: the ANSI red block shows $n red pixels (want >= 200)"
  echo "ok: $theme: the terminal's background is --bg and ANSI black is xterm's"
done

echo "desktop-polish-phase9-live: PASS ($shots pairs in $OUT)"
