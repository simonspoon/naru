#!/usr/bin/env bash
# Live check of the native desktop app's Keyboard-tab chord recorder (naru task
# 2963, docs/desktop.md). macOS only, needs loki and jq and a display. Expects
# the app already running via scripts/dev-desktop.sh (own NARU_DEV_DIR /
# NARU_DEV_PORT; input serialized by desktop-live-lib.sh). Never the real
# install: every file read carries the dev NARU_* variables.
#
# Asserts, with real key events on the real window:
#   - `change` on an action turns its chords line into "press a chord - Escape
#     cancels" and the button into "cancel";
#   - Escape ends it and leaves the box as it was;
#   - a real Cmd+Alt+J becomes that action's one chord, `Mod+Alt+j`, in the
#     box (the web's canonical spelling), and the recording is over;
#   - Cmd+K while recording is recorded as `Mod+k` and does not open the
#     project switcher;
#   - Save writes the recorded chord to config.json keymap, and reset + Save
#     removes it again.
# config.json is backed up first and restored on exit, whatever happens.
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-prefs-chords-live: skipped (macOS only)"; exit 0; fi
fail() { echo "FAIL: $*" >&2; exit 1; }

. "$(dirname "$0")/desktop-live-lib.sh"
CFG="$DEV/config.json"
PID=$(desktop_pid) || fail "naru-desktop is not running from $ROOT (scripts/dev-desktop.sh); or set NARU_DESKTOP_PID"
desktop_place "$PID"
W=$(loki windows --title Naru --pid "$PID" -f json | jq -r '.[0].window_id // empty')
[ -n "$W" ] || fail "no window titled Naru for pid $PID"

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

has_element() { [ -n "$(loki find "$W" --id "$1" -f json | jq -r '.[0].identifier // empty')" ]; }
reveal() {
  local fr wr y wy wh dy
  case "$1" in prefs-*) ;; *) return 0 ;; esac
  for _ in $(seq 40); do
    fr=$(loki find "$W" --id "$1" -f json | jq -r '.[0].frame | "\(.y|floor)"')
    wr=$(loki windows --title Naru --pid "$PID" -f json | jq -r '.[0].frame | "\(.x|floor) \(.y|floor) \(.height|floor)"')
    set -- "$1" "$fr" $wr
    y=$2 wx=$3 wy=$4 wh=$5
    if [ "$y" -lt $((wy + 175)) ]; then dy=-250
    elif [ "$y" -gt $((wy + wh - 70)) ]; then dy=250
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
value() { loki find "$W" --id "$1" -f json | jq -r '.[0].value // empty'; }
shot() { loki screenshot --window "$W" -o "${2:-/tmp/desktop-prefs-chords-live-fail-$$.png}" >/dev/null 2>&1 && echo "screenshot: ${2:-/tmp/desktop-prefs-chords-live-fail-$$.png}" >&2; true; }
wait_for() {
  local secs=$1 what=$2; shift 2
  local n=$((secs * 4))
  for _ in $(seq "$n"); do
    "$@" && return 0
    sleep 0.25
  done
  shot "$what"
  fail "$what (not within ${secs} s)"
}
label_is() { [ "$(label "$1")" = "$2" ]; }
value_is() { [ "$(value "$1")" = "$2" ]; }
cfg() { jq -c "$1" "$CFG" 2>/dev/null || echo "error"; }
cfg_is() { [ "$(cfg "$1")" = "$2" ]; }
no_element() { ! has_element "$1"; }
PENDING="press a chord — Escape cancels"

# Start from no overrides at all, through the app.
click nav-settings
click settings-tab-keyboard
wait_for 8 "the keyboard tab" has_element prefs-key-create-task-record
click prefs-keys-reset-all
wait_for 3 "create-task to read its default" value_is prefs-key-create-task "a"
echo "ok: keyboard tab open, every action at its default"

# --- 1. change, then Escape ------------------------------------------------------
click prefs-key-create-task-record
wait_for 3 "the pending line" label_is prefs-key-create-task-chords "$PENDING"
wait_for 3 "the button to read cancel" label_is prefs-key-create-task-record "cancel"
echo "ok: change turned the row into 'press a chord'"
loki key --window "$W" escape >/dev/null
wait_for 3 "escape to end the recording" label_is prefs-key-create-task-record "change"
value_is prefs-key-create-task "a" || fail "escape changed the box: $(value prefs-key-create-task)"
echo "ok: Escape cancelled, the box is unchanged"

# --- 2. a real chord --------------------------------------------------------------
click prefs-key-create-task-record
wait_for 3 "the pending line" label_is prefs-key-create-task-chords "$PENDING"
loki key --window "$W" cmd+alt+j >/dev/null
wait_for 3 "the box to hold the recorded chord" value_is prefs-key-create-task "Mod+Alt+j"
wait_for 3 "the recording to end" label_is prefs-key-create-task-record "change"
echo "ok: Cmd+Alt+J recorded as Mod+Alt+j"
shot "recorded" /Users/simonspoon/.claude/jobs/8ef704ca/tmp/chords.png

# --- 3. Cmd+K is recorded, not obeyed ---------------------------------------------
click prefs-key-focus-up-record
wait_for 3 "the pending line" label_is prefs-key-focus-up-chords "$PENDING"
loki key --window "$W" cmd+k >/dev/null
wait_for 3 "the box to hold Mod+k" value_is prefs-key-focus-up "Mod+k"
sleep 0.5
no_element switcher-panel || fail "Cmd+K while recording opened the switcher"
echo "ok: Cmd+K recorded as Mod+k and did not open the switcher"
click prefs-key-focus-up-reset
wait_for 3 "focus-up back to its default" value_is prefs-key-focus-up "k ArrowUp"

# --- 4. Save reaches config.json ---------------------------------------------------
click prefs-keys-save
wait_for 3 "config keymap.create-task to read the chord" cfg_is '.keymap["create-task"]' '["Mod+Alt+j"]'
echo "ok: Save wrote keymap.create-task = [Mod+Alt+j]"
click prefs-key-create-task-reset
click prefs-keys-save
wait_for 3 "keymap.create-task to be removed" cfg_is '.keymap["create-task"]' null
echo "ok: reset + Save removed the override"

echo "desktop-prefs-chords-live: PASS"
