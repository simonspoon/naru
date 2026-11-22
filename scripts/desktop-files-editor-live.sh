#!/usr/bin/env bash
# Live check of the native desktop app's Files code editor (naru task 2920,
# docs/desktop.md, "Files (phase 9)"). macOS only, needs loki, jq and a
# display. Expects the app already running via scripts/dev-desktop.sh (the dev
# env, ~/.naru-dev); pass NARU_DESKTOP_PID when more than one naru-desktop
# runs. Runs in parallel with other worktrees' runs: own
# NARU_DEV_DIR/NARU_DEV_PORT, input serialized by desktop-live-lib.sh. Never
# the real install.
#
# Creates a throwaway dev project whose folder holds a fixture .rs file, then:
#   - opens it from the tree: the editor's status bar shows (`file-status`),
#     the caret at 1:1 and the language `rust`;
#   - types a unique marker line at the top: the dirty marker (`file-dirty`)
#     shows and the file on disk does not have the marker yet;
#   - Cmd-S: the file on disk has the marker within 2 s and the dirty marker
#     clears;
#   - Ctrl-G, 3, Return: the status bar's caret reads `3:1`.
# The project and the temp dir are deleted on exit. Every naru command carries
# the dev NARU_HOME/NARU_DB.
#
# Input is in-app simulated by default (naru task 3003, docs/desktop.md "In-app
# simulated input"): clicks, keys and typing go to the app's own socket, so
# the run never activates the app or moves the cursor and can run while the
# person uses the Mac. NARU_DESKTOP_INPUT=os drives it with real loki input.
set -euo pipefail
export NARU_DESKTOP_INPUT="${NARU_DESKTOP_INPUT:-app}"

if [ "$(uname)" != Darwin ]; then echo "desktop-files-editor-live: skipped (macOS only)"; exit 0; fi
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

folder="$tmp/edit"
mkdir -p "$folder"
file="$folder/fixture.rs"
printf 'fn main() {\n    let a = 1;\n    let b = 2;\n    println!("{}", a + b);\n}\n' > "$file"
marker="// EDITOR-LIVE-$$"

name="desktop-files-editor-live $$"
project=$(naru_dev project create "$name" --no-git --path "$folder" | jq -r '.id')
[ -n "$project" ] || fail "could not create the throwaway project"
echo "ok: created project $project over $folder"

loki tree "$W" --depth 1 -f json >/dev/null   # the throwaway query
sleep 1

has_element() { [ -n "$(loki find "$W" --id "$1" -f json | jq -r '.[0].identifier // empty')" ]; }
no_element() { ! has_element "$1"; }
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
key() { loki key --window "$W" "$1" >/dev/null; }
typ() { loki type --window "$W" "$1" >/dev/null; }
on_disk() { grep -qF "$marker" "$file"; }
# goto <input>: Ctrl-G, the input, Return; waits for the prompt to come and go.
goto() {
  key ctrl+g
  wait_for 5 "the go-to-line prompt to open" has_element file-goto
  typ "$1"
  key return
  wait_for 5 "the go-to-line prompt to close" no_element file-goto
}

click "nav-project-$project"
wait_for 5 "screen-title to read the project's name" label_is screen-title "$name"
click project-tab-files
wait_for 5 "file-row-fixture.rs to show" has_element file-row-fixture.rs
click file-row-fixture.rs
wait_for 5 "the editor's status bar" has_element file-status
[ "$(label file-status-caret)" = "1:1" ] || fail "the caret opens at '$(label file-status-caret)', not 1:1"
[ "$(label file-status-language)" = "rust" ] || fail "the language reads '$(label file-status-language)'"
has_element file-dirty && fail "a fresh file reads dirty"
echo "ok: fixture.rs opened in the editor (1:1, rust, clean)"

# Focus the editor, put the caret at the top, type a marker line.
click file-view
goto 1
wait_for 5 "the caret at 1:1" label_is file-status-caret "1:1"
typ "$marker"
key return
wait_for 5 "the dirty marker" has_element file-dirty
on_disk && fail "the marker reached the disk before Cmd-S"
echo "ok: typing showed the dirty marker"

key cmd+s
wait_for 2 "the marker on disk" on_disk
wait_for 5 "the dirty marker to clear" no_element file-dirty
[ "$(head -1 "$file")" = "$marker" ] || fail "the file starts with '$(head -1 "$file")'"
echo "ok: Cmd-S wrote the marker and the dirty marker cleared"

goto 3
wait_for 5 "the caret at 3:1" label_is file-status-caret "3:1"
echo "ok: Ctrl-G 3 put the status bar at 3:1"
echo "desktop-files-editor-live: PASS"
