#!/usr/bin/env bash
# Live check of the native desktop app's Files previews (naru task 2926,
# docs/desktop.md, "Files (phase 9)"). macOS only, needs loki, jq, python3 and
# a display. Expects the app already running via scripts/dev-desktop.sh (the
# dev env, ~/.naru-dev); pass NARU_DESKTOP_PID when several are running. Runs
# in parallel with other worktrees' runs: own NARU_DEV_DIR/NARU_DEV_PORT,
# input serialized by desktop-live-lib.sh. Never the real install.
#
# Creates a throwaway dev project over a temp folder, opens its Files tab and
# asserts:
#   - README.md shows `file-markdown` holding its heading text, its
#     frontmatter in `file-frontmatter`; `file-preview-toggle` (Source) puts it
#     in the editor (`file-status`) and back;
#   - a PNG shows `file-image` at its pixel size;
#   - a CSV shows `file-csv` with the fixture's row count;
#   - an .html shows `file-web` (the web view).
# The project and the temp dir are deleted on exit. Every naru command carries
# the dev NARU_HOME/NARU_DB.
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-files-preview-live: skipped (macOS only)"; exit 0; fi
fail() { echo "FAIL: $*" >&2; exit 1; }

. "$(dirname "$0")/desktop-live-lib.sh"
naru_dev() { NARU_HOME="$DEV" NARU_DB="$DEV/naru.db" naru "$@"; }
PID=$(desktop_pid) || fail "naru-desktop is not running from $ROOT (scripts/dev-desktop.sh); or set NARU_DESKTOP_PID"
desktop_place "$PID"
W=$(loki windows --title Naru --pid "$PID" -f json | jq -r '.[0].window_id // empty')
[ -n "$W" ] || fail "no window titled Naru for pid $PID"

tmp=$(mktemp -d)
project=""
cleanup() {
  [ -n "$project" ] && naru_dev project delete "$project" >/dev/null 2>&1
  rm -rf "${tmp:?}"
  true
}
trap cleanup EXIT

folder="$tmp/previews"
mkdir -p "$folder"
printf -- '---\ntitle: Fixture\n---\n# PREVIEW-LIVE-HEADING\n\nSome *prose*.\n' > "$folder/README.md"
printf 'name,count\nalpha,1\nbeta,2\n"gamma, with comma",3\ndelta,4\n' > "$folder/data.csv"
csv_rows=4
printf '<!doctype html><title>t</title><h1>HTML-LIVE-MARKER</h1>\n' > "$folder/page.html"
python3 - "$folder/logo.png" <<'EOF'
import struct, sys, zlib
w, h = 40, 30
raw = b''.join(b'\x00' + bytes([200, 40, 40, 255]) * w for _ in range(h))
def chunk(t, d):
    return struct.pack('>I', len(d)) + t + d + struct.pack('>I', zlib.crc32(t + d) & 0xffffffff)
open(sys.argv[1], 'wb').write(b'\x89PNG\r\n\x1a\n'
    + chunk(b'IHDR', struct.pack('>IIBBBBB', w, h, 8, 6, 0, 0, 0))
    + chunk(b'IDAT', zlib.compress(raw)) + chunk(b'IEND', b''))
EOF

name="desktop-files-preview-live $$"
project=$(naru_dev project create "$name" --no-git --path "$folder" | jq -r '.id')
[ -n "$project" ] || fail "could not create the throwaway project"
echo "ok: created project $project over $folder"

loki tree "$W" --depth 1 -f json >/dev/null   # the throwaway query
sleep 1

has_element() { [ -n "$(loki find "$W" --id "$1" -f json | jq -r '.[0].identifier // empty')" ]; }
click() {
  for _ in 1 2 3 4 5 6 7 8 9 10; do
    if has_element "$1"; then
      loki click-element "$W" --id "$1" >/dev/null && return 0
    fi
    sleep 0.5
  done
  fail "no element $1"
}
label() { loki find "$W" --id "$1" -f json | jq -r '.[0].title // empty'; }
wait_for() {
  local secs=$1 what=$2; shift 2
  local n=$((secs * 4))
  for _ in $(seq "$n"); do
    "$@" && return 0
    sleep 0.25
  done
  fail "$what (not within ${secs} s)"
}
label_is() { [ "$(label "$1")" = "$2" ]; }
label_has() { label "$1" | grep -qF -- "$2"; }
gone() { ! has_element "$1"; }
# press <ax id>: one press, never retried (a retried toggle would flip twice);
# the caller waits for what the press does.
press() {
  wait_for 5 "$1 to show" has_element "$1"
  loki click-element "$W" --id "$1" >/dev/null || echo "note: loki reported an error pressing $1" >&2
}

click "nav-project-$project"
wait_for 5 "screen-title to read the project's name" label_is screen-title "$name"
click project-tab-files
wait_for 5 "project-tab-files to read selected" label_is project-tab-files "Files (selected)"
wait_for 5 "file-row-README.md to show" has_element file-row-README.md
echo "ok: the Files tab is open"

# Markdown: rendered, its heading in the preview, frontmatter split off.
click file-row-README.md
wait_for 5 "file-markdown to show" has_element file-markdown
wait_for 5 "file-markdown to hold the heading" label_has file-markdown "PREVIEW-LIVE-HEADING"
label_has file-markdown "title: Fixture" && fail "the frontmatter is in the rendered body"
wait_for 5 "file-frontmatter to show" label_has file-frontmatter "title: Fixture"
has_element file-status && fail "the editor shows over the preview"
echo "ok: README.md shows file-markdown with its heading and its frontmatter apart"

# Source / Preview.
wait_for 5 "the toggle to read Source" label_is file-preview-toggle Source
press file-preview-toggle
wait_for 5 "the editor after Source (the toggle reads '$(label file-preview-toggle)')" has_element file-status
wait_for 5 "file-markdown to go" gone file-markdown
wait_for 5 "the toggle to read Preview" label_is file-preview-toggle Preview
press file-preview-toggle
wait_for 5 "file-markdown after Preview" has_element file-markdown
echo "ok: Source opens the editor and Preview comes back"

# An image at its size.
click file-row-logo.png
wait_for 5 "file-image to show" has_element file-image
wait_for 5 "file-image to read its size" label_has file-image "40 × 30"
echo "ok: logo.png shows file-image ($(label file-image))"

# A CSV as a table with the fixture's row count.
click file-row-data.csv
wait_for 5 "file-csv to show" has_element file-csv
wait_for 5 "file-csv to count $csv_rows rows" label_has file-csv ", $csv_rows rows"
echo "ok: data.csv shows file-csv ($(label file-csv))"

# HTML in the web view.
click file-row-page.html
wait_for 5 "file-web to show" has_element file-web
label_is file-web page.html || fail "file-web reads '$(label file-web)'"
has_element file-status && fail "the editor shows over the html preview"
echo "ok: page.html shows file-web"
echo "desktop-files-preview-live: PASS"
