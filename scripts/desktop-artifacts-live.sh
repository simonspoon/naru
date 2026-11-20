#!/usr/bin/env bash
# Live check of the native desktop app's project Artifacts tab (naru task
# 2908, docs/desktop.md). macOS only, needs loki, jq, sips and a display.
# Expects the app already running via scripts/dev-desktop.sh (the dev env,
# ~/.naru-dev) and the dev serve on :7771 (the html/svg preview loads its
# render route). Runs in parallel with other worktrees' runs: own
# NARU_DEV_DIR/NARU_DEV_PORT, input serialized by desktop-live-lib.sh. Never
# the real install.
#
# Seeds a throwaway project with a markdown and an html artifact, then asserts:
#   - the project's tab row switches to Artifacts (`project-tab-artifacts`
#     reads "(selected)") and back to the board;
#   - the `artifact-item-*` rows equal `naru artifact list`, in its order;
#   - the markdown artifact previews natively (`artifact-markdown`), the html
#     one in the web view (`artifact-web` labelled with serve's render URL, its
#     area cropped from a window screenshot holding real content), and the
#     web view leaves with the tab;
#   - an html artifact that tries to navigate away keeps showing itself;
#   - creating through the form lands in `naru artifact list` within 2 s, a
#     `naru artifact update --name` shows in the row within 2 s, and
#     `artifact-delete` removes it from `naru artifact list` within 2 s.
# The project (and with it every artifact) is deleted on exit. Every naru
# command carries the dev NARU_HOME/NARU_DB.
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-artifacts-live: skipped (macOS only)"; exit 0; fi
fail() { echo "FAIL: $*" >&2; exit 1; }

. "$(dirname "$0")/desktop-live-lib.sh"
SERVE="${NARU_DEV_SERVE_URL:-http://127.0.0.1:$PORT}"
naru_dev() { NARU_HOME="$DEV" NARU_DB="$DEV/naru.db" naru "$@"; }
PID=$(desktop_pid) || fail "naru-desktop is not running from $ROOT (scripts/dev-desktop.sh); or set NARU_DESKTOP_PID"
desktop_place "$PID"
W=$(loki windows --title Naru --pid "$PID" -f json | jq -r '.[0].window_id // empty')
[ -n "$W" ] || fail "no window titled Naru for pid $PID"
curl -fsS "$SERVE/api/projects" >/dev/null || fail "dev serve is not answering at $SERVE"

tmp=$(mktemp -d)
project=""
cleanup() {
  [ -n "$project" ] && naru_dev project delete "$project" >/dev/null 2>&1
  rm -rf "${tmp:?}"
  true
}
trap cleanup EXIT

name="desktop-artifacts-live $$"
project=$(naru_dev project create "$name" --no-git | jq -r '.id')
[ -n "$project" ] || fail "could not create the throwaway project"
task=$(naru_dev task create "desktop-artifacts-live origin $$" --project "$project" | jq -r '.id')
md=$(naru_dev artifact create "$project" "Alpha notes" --content-type text/markdown \
  --body $'# Alpha heading\n\nSome **notes**.\n' | jq -r '.id')
html=$(naru_dev artifact create "$project" "Beta page" --task "$task" --body \
  '<html><body style="background:#fff"><h1 style="color:#c00">BETA-PAGE-ZEBRA</h1><p style="color:#06c">Drawn text</p></body></html>' | jq -r '.id')
escape=$(naru_dev artifact create "$project" "Gamma escape" --body \
  '<html><head><meta http-equiv="refresh" content="1;url=https://example.com/"></head><body style="background:#fff"><h1>STAY-PUT-ZEBRA</h1><script>setTimeout(function(){location.href="https://example.com/"},500)</script></body></html>' | jq -r '.id')
echo "ok: seeded project $project with artifacts $md (markdown), $html (html), $escape (html)"

loki tree "$W" --depth 1 -f json >/dev/null   # the throwaway query
sleep 1

has_element() { [ -n "$(loki find "$W" --id "$1" -f json | jq -r '.[0].identifier // empty')" ]; }
# click <ax id>: waits up to 5 s for the element, then clicks it.
click() {
  for _ in 1 2 3 4 5 6 7 8 9 10; do
    if has_element "$1"; then
      loki click-element "$W" --id "$1" >/dev/null && return 0
    fi
    sleep 0.5
  done
  fail "no element $1"
}
# label <ax id>: the element's title (its aria label).
label() { loki find "$W" --id "$1" -f json | jq -r '.[0].title // empty'; }
# wait_for <seconds> <what> <command...>: polls every 0.25 s.
wait_for() {
  local secs=$1 what=$2; shift 2
  local n=$((secs * 4))
  for _ in $(seq "$n"); do
    "$@" && return 0
    sleep 0.25
  done
  fail "$what (not within ${secs} s)"
}
in_list() { naru_dev artifact list "$project" | jq -e --arg n "$1" 'any(.[]; .name == $n)' >/dev/null; }
not_in_list() { ! in_list "$1"; }
label_is() { [ "$(label "$1")" = "$2" ]; }

click "nav-project-$project"
wait_for 5 "screen-title to read the project's name" label_is screen-title "$name"
click project-tab-artifacts
wait_for 5 "project-tab-artifacts to read selected" label_is project-tab-artifacts "Artifacts (selected)"
echo "ok: the tab row opened Artifacts"

# The rows equal `naru artifact list`, in its order (top to bottom).
want=$(naru_dev artifact list "$project" | jq -r '[.[].id] | join(" ")')
wait_for 5 "artifact-item-$escape to show" has_element "artifact-item-$escape"
got=$(loki find "$W" --label 'artifact-item-' -f json \
  | jq -r '[.[] | select(.identifier | test("^artifact-item-[0-9]+$"))] | sort_by(.frame.y) | [.[].identifier | ltrimstr("artifact-item-")] | join(" ")')
[ "$got" = "$want" ] || fail "the app lists artifacts '$got', naru artifact list '$want'"
[ "$(label "artifact-item-$md")" = "Alpha notes" ] || fail "artifact-item-$md reads '$(label "artifact-item-$md")'"
echo "ok: the rows equal naru artifact list ($got)"

click "artifact-item-$md"
wait_for 5 "artifact-markdown to show" has_element artifact-markdown
label_is artifact-detail-name "Alpha notes" || fail "artifact-detail-name reads '$(label artifact-detail-name)'"
has_element artifact-web && fail "a markdown artifact is shown in the web view"
echo "ok: the markdown artifact previews natively"

# The web area, cropped out of a window screenshot (WKWebView content is not
# in the accessibility tree).
click "artifact-item-$html"
wait_for 5 "artifact-web to show" has_element artifact-web
want_url="$SERVE/api/projects/$project/artifacts/$html/render"
label_is artifact-web "$want_url" || fail "artifact-web reads '$(label artifact-web)', want $want_url"
frame=$(loki windows --title Naru --pid "$PID" -f json | jq -r '.[0].frame | "\(.x) \(.y) \(.width)"')
web=$(loki find "$W" --id artifact-web -f json | jq -r '.[0].frame | "\(.x) \(.y) \(.width) \(.height)"')
AREA=$(python3 -c 'import sys
wx, wy, ww = [float(v) for v in sys.argv[1].split()]
x, y, w, h = [float(v) for v in sys.argv[2].split()]
print(x - wx, y - wy, min(w, 400), min(h, 200), ww)' "$frame" "$web")
# area <name>: crops the web area out of a window screenshot into $tmp/<name>.bmp.
area() {
  loki screenshot --window "$W" -o "$tmp/$1.png" >/dev/null
  python3 - "$tmp/$1.png" "$tmp/$1.bmp" "$AREA" <<'PY'
import subprocess, sys
png, bmp, area = sys.argv[1:4]
x0, y0, w, h, ww = [float(v) for v in area.split()]
width_px = int(subprocess.check_output(["sips", "-g", "pixelWidth", png]).split()[-1])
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
same() { [ "$(shasum < "$tmp/$1.bmp")" = "$(shasum < "$tmp/$2.bmp")" ]; }
# alike <a> <b>: under 1% of the pixels differ (the compositor re-renders a
# still page with a few changed pixels, so equal hashes are too strict here).
alike() {
  python3 - "$tmp/$1.bmp" "$tmp/$2.bmp" <<'PY'
import struct, sys
a, b = (open(f, "rb").read() for f in sys.argv[1:3])
off = struct.unpack_from("<I", a, 10)[0]
w, h = struct.unpack_from("<ii", a, 18)
bpp = struct.unpack_from("<H", a, 28)[0] // 8
h, row = abs(h), (w * bpp + 3) // 4 * 4
diff = sum(a[off + y * row + x * bpp: off + y * row + x * bpp + 3] != b[off + y * row + x * bpp: off + y * row + x * bpp + 3]
           for y in range(h) for x in range(w))
sys.exit(0 if len(a) == len(b) and diff * 100 < w * h else 1)
PY
}

sleep 1.5
area page
n=$(colours page)
[ "$n" -ge 12 ] || fail "the web area holds $n colours: the html artifact is not drawn"
echo "ok: the html artifact is drawn in the web view ($n colours)"

# Leaving the tab takes the web view away; coming back shows it again.
click project-tab-board
wait_for 5 "project-tab-board to read selected" label_is project-tab-board "Board (selected)"
sleep 1
area off
same page off && fail "the web view still floats over the board"
click project-tab-artifacts
click "artifact-item-$html"
wait_for 5 "artifact-web to show again" has_element artifact-web
sleep 1.5
area back
[ "$(colours back)" -ge 12 ] || fail "the html artifact is not drawn after returning to the tab"
echo "ok: the web view leaves with the tab and returns with it"

# An artifact cannot send the web view elsewhere.
click "artifact-item-$escape"
wait_for 5 "artifact-web to load the escape artifact" label_is artifact-web "$SERVE/api/projects/$project/artifacts/$escape/render"
sleep 2
area esc1
[ "$(colours esc1)" -ge 12 ] || fail "the escape artifact is not drawn"
sleep 4
area esc2
alike esc1 esc2 || fail "the escape artifact navigated the web view away"
echo "ok: an artifact that tries to navigate away stays put"

# Create through the form.
new="Delta made $$"
click artifacts-new
wait_for 5 "artifact-form to show" has_element artifact-form
has_element artifact-web && fail "the web view stays over the form"
click artifact-name
loki type --window "$W" "$new" >/dev/null
click artifact-type-markdown
click artifact-body
loki type --window "$W" "Made in the app" >/dev/null
click artifact-save
wait_for 2 "naru artifact list to show '$new'" in_list "$new"
id=$(naru_dev artifact list "$project" | jq -r --arg n "$new" '.[] | select(.name == $n) | .id')
[ "$(naru_dev artifact show "$id" | jq -r '.content_type')" = text/markdown ] || fail "the created artifact is not text/markdown"
echo "ok: the form created artifact $id"

# Another process's edit shows; a delete in the app reaches the CLI.
naru_dev artifact update "$id" --name "Delta renamed $$" >/dev/null
wait_for 2 "artifact-item-$id to read the new name" label_is "artifact-item-$id" "Delta renamed $$"
echo "ok: naru artifact update showed in the app"
click "artifact-item-$id"
click artifact-delete
wait_for 2 "naru artifact list to drop artifact $id" not_in_list "Delta renamed $$"
echo "ok: artifact-delete removed artifact $id"
echo "desktop-artifacts-live: PASS"
