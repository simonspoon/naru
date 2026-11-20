#!/usr/bin/env bash
# Live check of the native desktop app's global Settings screen (naru task
# 2910, docs/desktop.md). macOS only, needs loki and jq and a display. Expects
# the app already running via scripts/dev-desktop.sh (the dev env,
# ~/.naru-dev). Runs in parallel with other worktrees' runs: own
# NARU_DEV_DIR/NARU_DEV_PORT, input serialized by desktop-live-lib.sh. Never
# the real install: every naru command and every file read carries the dev
# NARU_* variables, and nothing here presses Restart server.
#
# Asserts:
#   - `nav-settings` opens Settings on the Hooks tab (`settings-tab-hooks`
#     reads "(selected)"); each of the seven tabs, when clicked, reads
#     "(selected)" and shows a known element of that tab;
#   - one real write per kind reaches the outside within 3 s, then is put back:
#       watchers queue concurrency  -> ~/.naru-dev/config.json watchers.queue-concurrency
#       live notebook add + delete  -> `naru live memory list`
#       theme pick                  -> config.json appearance.theme
#       listen engine choice        -> config.json listen.engine
#   - a hook draft typed in a box survives a tab switch and back, and
#     "reset to default" empties it without anything being saved (the config
#     file is byte-identical to before).
# config.json is backed up first and restored on exit, whatever happens.
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-prefs-live: skipped (macOS only)"; exit 0; fi
fail() { echo "FAIL: $*" >&2; exit 1; }

. "$(dirname "$0")/desktop-live-lib.sh"
CFG="$DEV/config.json"
naru_dev() { NARU_HOME="$DEV" NARU_DB="$DEV/naru.db" NARU_CONFIG_FILE="$CFG" naru "$@"; }
PID=$(desktop_pid) || fail "naru-desktop is not running from $ROOT (scripts/dev-desktop.sh); or set NARU_DESKTOP_PID"
desktop_place "$PID"
W=$(loki windows --title Naru --pid "$PID" -f json | jq -r '.[0].window_id // empty')
[ -n "$W" ] || fail "no window titled Naru for pid $PID"

tmp=$(mktemp -d)
had_cfg=0
[ -f "$CFG" ] && { had_cfg=1; cp -p "$CFG" "$tmp/config.json"; }
note_id=""
cleanup() {
  [ -n "$note_id" ] && naru_dev live memory delete "$note_id" >/dev/null 2>&1
  if [ "$had_cfg" = 1 ]; then cp -p "$tmp/config.json" "$CFG"; else rm -f "$CFG"; fi
  rm -rf "${tmp:?}"
  true
}
trap cleanup EXIT

loki tree "$W" --depth 1 -f json >/dev/null   # the throwaway query
sleep 1

has_element() { [ -n "$(loki find "$W" --id "$1" -f json | jq -r '.[0].identifier // empty')" ]; }
# reveal <ax id>: wheel-scrolls the Settings pane until the element sits inside
# the window (an offscreen element "clicks" without effect).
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
shot() { loki screenshot --window "$W" -o "/tmp/desktop-prefs-live-fail-$$.png" >/dev/null 2>&1 && echo "screenshot: /tmp/desktop-prefs-live-fail-$$.png" >&2; true; }
label_is() { [ "$(label "$1")" = "$2" ]; }
value_is() { [ "$(value "$1")" = "$2" ]; }
cfg() { jq -c "$1" "$CFG" 2>/dev/null || echo "error"; }
cfg_is() { [ "$(cfg "$1")" = "$2" ]; }
type_into() { click "$1"; loki type --window "$W" "$2" >/dev/null; }

# --- 1. nav and tabs -----------------------------------------------------------
click nav-settings
wait_for 5 "settings-tab-hooks to read selected on open" label_is settings-tab-hooks "Hooks (selected)"
wait_for 5 "the hooks tab to show the queue-watcher box" has_element prefs-hook-queue-watcher
echo "ok: nav-settings opened Settings on the Hooks tab"

tab_check() { # tab text known-element
  click "settings-tab-$1"
  wait_for 5 "settings-tab-$1 to read selected" label_is "settings-tab-$1" "$2 (selected)"
  for other in hooks keyboard appearance voice memory pricing system; do
    [ "$other" = "$1" ] && continue
    label_is "settings-tab-$other" "$(label "settings-tab-$other" | sed 's/ (selected)//')" || fail "tab $other also reads selected on $1"
  done
  wait_for 8 "the $1 tab to show $3" has_element "$3"
  echo "ok: tab $1 selected, shows $3"
}
tab_check hooks Hooks prefs-watchers-queue
tab_check keyboard Keyboard prefs-keys-reset-all
tab_check appearance Appearance prefs-theme-system
tab_check voice Voice prefs-audio-test
tab_check memory Memory prefs-memory-meter
tab_check pricing Pricing prefs-cc-reset
tab_check system System prefs-restart

# --- 2a. watchers queue concurrency --------------------------------------------
before_cfg=$(shasum "$CFG" | cut -d' ' -f1)
click settings-tab-hooks
wait_for 8 "the watchers box" has_element prefs-watchers-queue
orig_q=$(cfg '.watchers["queue-concurrency"]')
new_q=3; [ "$orig_q" = 3 ] && new_q=2
type_into prefs-watchers-queue "$new_q"
wait_for 3 "the save button to carry the value" has_element prefs-watchers-save
click prefs-watchers-save
wait_for 3 "config watchers.queue-concurrency to read $new_q" cfg_is '.watchers["queue-concurrency"]' "$new_q"
echo "ok: watchers save wrote queue-concurrency $new_q to config.json"
# restore through the app: Select all + blank = default
click prefs-watchers-queue
loki key --window "$W" cmd+a >/dev/null
loki key --window "$W" backspace >/dev/null
click prefs-watchers-save
wait_for 3 "queue-concurrency to be cleared again" cfg_is '.watchers["queue-concurrency"]' null
echo "ok: blank save cleared queue-concurrency (restored)"

# --- 2b. live notebook add + delete ---------------------------------------------
click settings-tab-memory
note="desktop-prefs-live probe $$"
wait_for 8 "the add box" has_element prefs-memory-add-input
type_into prefs-memory-add-input "$note"
click prefs-memory-add
has_note() { naru_dev live memory list | jq -e --arg n "$note" 'any(.[]; (.body // .text // "") == $n)' >/dev/null; }
wait_for 3 "naru live memory list to hold the note" has_note
note_id=$(naru_dev live memory list | jq -r --arg n "$note" '[.[]|select((.body // .text // "")==$n)][0].id')
[ -n "$note_id" ] || fail "no id for the note"
wait_for 5 "the app to list the note" has_element "prefs-memory-$note_id"
echo "ok: memory add reached naru live memory list (entry $note_id)"
click "prefs-memory-$note_id-delete"
if has_element "prefs-memory-$note_id-confirm"; then click "prefs-memory-$note_id-confirm"; fi
gone_note() { ! has_note; }
wait_for 3 "naru live memory list to drop the note" gone_note
note_id=""
echo "ok: memory delete retired the entry"

# --- 2c. theme pick -------------------------------------------------------------
click settings-tab-appearance
orig_theme=$(cfg '.appearance.theme')
pick=light; [ "$orig_theme" = '"light"' ] && pick=dark
click "prefs-theme-$pick"
wait_for 3 "config appearance.theme to read $pick" cfg_is '.appearance.theme' "\"$pick\""
wait_for 3 "prefs-theme-$pick to read selected" label_is "prefs-theme-$pick" "$(label "prefs-theme-$pick" | sed 's/ (selected)//') (selected)"
echo "ok: theme pick $pick reached config.json"
if [ "$orig_theme" = null ]; then click prefs-theme-system; else click "prefs-theme-$(echo "$orig_theme" | tr -d '"')"; fi
wait_for 3 "theme restored" cfg_is '.appearance.theme' "$orig_theme"
echo "ok: theme restored to $orig_theme"

# --- 2d. listen engine choice ----------------------------------------------------
click settings-tab-voice
wait_for 8 "the listen engine choices" has_element prefs-listen-engine-choice-server
orig_engine=$(cfg '.listen.engine')
if [ "$orig_engine" = '"server"' ]; then pick=browser; else pick=server; fi
click "prefs-listen-engine-choice-$pick"
click prefs-listen-save
engine_now() { [ "$(cfg '.listen.engine')" = "\"$pick\"" ] || [ "$(cfg '.listen.engine')" = null ]; }
wait_for 3 "config listen.engine to follow the pick" engine_now
echo "ok: listen engine $pick saved, config now $(cfg '.listen.engine')"
# restore the file exactly (the app's own restore would also do)
cp -p "$tmp/config.json" "$CFG"
echo "ok: config.json restored"

# --- 3. a draft survives a tab switch ---------------------------------------------
before_cfg=$(shasum "$CFG" | cut -d' ' -f1)
click settings-tab-hooks
wait_for 8 "the queue-watcher hook box" has_element prefs-hook-queue-watcher
draft="echo draft-$$"
type_into prefs-hook-queue-watcher "$draft"
wait_for 3 "the box to hold the draft" value_is prefs-hook-queue-watcher "$draft"
click settings-tab-keyboard
wait_for 5 "keyboard tab" label_is settings-tab-keyboard "Keyboard (selected)"
click settings-tab-hooks
wait_for 8 "the draft to survive the tab switch" value_is prefs-hook-queue-watcher "$draft"
echo "ok: the hook draft survived a tab switch"
click prefs-hook-queue-watcher-reset
wait_for 3 "the draft to reset to default" value_is prefs-hook-queue-watcher ""
[ "$(shasum "$CFG" | cut -d' ' -f1)" = "$before_cfg" ] || fail "config.json changed while only drafting"
echo "ok: reset emptied the box and config.json is untouched"

echo "desktop-prefs-live: PASS"
