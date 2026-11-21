#!/usr/bin/env bash
# Live check of the native desktop app's Files audio/video player and quit
# guard (naru task 2967, docs/desktop.md, "Files (phase 9)"). macOS only,
# needs loki, jq, python3 and a display. Expects the app already running via
# scripts/dev-desktop.sh (the dev env; NARU_DEV_DIR / NARU_DEV_PORT as for
# every desktop live script, NARU_DESKTOP_PID when several are running).
# Never the real install. ENDS BY QUITTING THE APP (it asserts the quit):
# start a fresh one to run it again.
#
# Creates a throwaway dev project over a temp folder, opens its Files tab and
# asserts:
#   - song.wav (a 0.2 s WAV the script writes) shows `file-media` labelled
#     with its path, not the old "do not play" notice; clip.mp4 (not a
#     video: no ffmpeg needed) shows it too. The player is only looked at,
#     never played: nothing here may make sound. The window is screenshot to
#     $NARU_SHOT_DIR (default /tmp/naru-2967) as media.png;
#   - the quit guard: typing into notes.txt marks it dirty; Cmd-Q leaves the
#     app running with `file-guard` naming notes.txt (guard.png); "keep
#     editing" clears it, a second Cmd-Q raises it again, and "discard and
#     quit" exits the app with notes.txt untouched on disk.
# The project and the temp dir are deleted on exit.
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-files-media-live: skipped (macOS only)"; exit 0; fi
fail() { echo "FAIL: $*" >&2; exit 1; }

. "$(dirname "$0")/desktop-live-lib.sh"
naru_dev() { NARU_HOME="$DEV" NARU_DB="$DEV/naru.db" naru "$@"; }
PID=$(desktop_pid) || fail "naru-desktop is not running from $ROOT (scripts/dev-desktop.sh); or set NARU_DESKTOP_PID"
desktop_place "$PID"
W=$(loki windows --title Naru --pid "$PID" -f json | jq -r '.[0].window_id // empty')
[ -n "$W" ] || fail "no window titled Naru for pid $PID"
SHOTS="${NARU_SHOT_DIR:-/tmp/naru-2967}"
mkdir -p "$SHOTS"

tmp=$(mktemp -d)
project=""
cleanup() {
  [ -n "$project" ] && naru_dev project delete "$project" >/dev/null 2>&1
  rm -rf "${tmp:?}"
  true
}
trap cleanup EXIT

folder="$tmp/media"
mkdir -p "$folder"
printf 'plain notes\n' > "$folder/notes.txt"
printf 'not really a video\n' > "$folder/clip.mp4"
python3 - "$folder/song.wav" <<'PY'
import struct, sys, wave
w = wave.open(sys.argv[1], 'wb')
w.setnchannels(1); w.setsampwidth(2); w.setframerate(8000)
w.writeframes(struct.pack('<h', 0) * 1600)
w.close()
PY

name="desktop-files-media-live $$"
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

key() { loki key --window "$W" "$1" >/dev/null; }
typ() { loki type --window "$W" "$1" >/dev/null; }
alive() { kill -0 "$PID" 2>/dev/null; }
dead() { ! alive; }

click "nav-project-$project"
wait_for 5 "screen-title to read the project's name" label_is screen-title "$name"
click project-tab-files
wait_for 5 "project-tab-files to read selected" label_is project-tab-files "Files (selected)"
wait_for 5 "file-row-song.wav to show" has_element file-row-song.wav
echo "ok: the Files tab is open"

# Audio: the player's box, not the old notice.
click file-row-song.wav
wait_for 5 "file-media to show" has_element file-media
label_is file-media song.wav || fail "file-media reads '$(label file-media)', not song.wav"
label_has file-media "do not play" && fail "the old not-ported notice is back"
has_element file-status && fail "the editor shows over the player"
sleep 1   # the page and its metadata load
loki screenshot --window "$W" -o "$SHOTS/media.png" >/dev/null
echo "ok: song.wav shows file-media (screenshot $SHOTS/media.png)"

click file-row-clip.mp4
wait_for 5 "file-media to read clip.mp4" label_is file-media clip.mp4
echo "ok: clip.mp4 shows file-media"

# The quit guard.
click file-row-notes.txt
wait_for 5 "the editor's status bar" has_element file-status
click file-view
typ "unsaved "
wait_for 5 "the dirty marker" has_element file-dirty
key cmd+q
wait_for 5 "file-guard to show" has_element file-guard
label_has file-guard "notes.txt has unsaved changes." || fail "file-guard reads '$(label file-guard)'"
sleep 1
alive || fail "Cmd-Q quit the app with a dirty draft"
loki screenshot --window "$W" -o "$SHOTS/guard.png" >/dev/null
echo "ok: Cmd-Q with a dirty draft kept the app up and raised the guard (screenshot $SHOTS/guard.png)"

press file-guard-keep
wait_for 5 "file-guard to go" gone file-guard
has_element file-dirty || fail "keep editing lost the draft"
key cmd+q
wait_for 5 "file-guard to come back" has_element file-guard
alive || fail "the second guarded quit quit the app"
echo "ok: keep editing kept the draft; the next Cmd-Q asked again"

press file-guard-discard
wait_for 10 "the app to exit" dead
[ "$(cat "$folder/notes.txt")" = "plain notes" ] || fail "notes.txt changed on disk"
echo "ok: discard and quit exited the app; notes.txt is untouched"
echo "desktop-files-media-live: PASS"
