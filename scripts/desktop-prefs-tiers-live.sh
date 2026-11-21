#!/usr/bin/env bash
# Live check of the native desktop app's Pricing tab context-size tier editor
# (naru task 2963, docs/desktop.md). macOS only, needs loki and jq and a
# display. Expects the app already running via scripts/dev-desktop.sh with the
# same NARU_DEV_DIR / NARU_DEV_PORT as this script (default ~/.naru-dev, 7771).
# Runs in parallel with other worktrees' runs: input serialized by
# desktop-live-lib.sh. Never the real install: every file read carries the dev
# NARU_* variables.
#
# Asserts, on the built-in claude-haiku-5-5 (priced by prompt length):
#   - the Pricing tab shows its built-in tier (threshold box reads 100000) and
#     a tier box row per tier, no second one;
#   - `add tier` adds a row; a half-filled tier is named (the row's error
#     element appears) and so is a threshold another tier already has;
#   - saving a tier below the built-in's writes both, ascending, to
#     config.json pricing.claude-haiku-5-5.tiers within 3 s;
#   - `remove tier` on the first leaves the other, and saving writes just it;
#   - `reset to default` on the row and a save removes the override again.
# config.json is backed up first and restored on exit, whatever happens.
# TIERS_SHOT=<path> saves a screenshot of the two-tier editor there.
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-prefs-tiers-live: skipped (macOS only)"; exit 0; fi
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
  # Put the app back to a clean Pricing tab too, so the next run needs no restart.
  [ -n "${W:-}" ] && (scrub) >/dev/null 2>&1 || true
  rm -rf "${tmp:?}"
  true
}
trap cleanup EXIT

loki tree "$W" --depth 1 -f json >/dev/null   # the throwaway query
sleep 1

P=claude-haiku-5-5
ROW="prefs-price-$P"
has_element() { [ -n "$(loki find "$W" --id "$1" -f json | jq -r '.[0].identifier // empty')" ]; }
no_element() { ! has_element "$1"; }
# reveal <ax id>: wheel-scrolls the Settings pane until the element sits inside
# the window (an offscreen element "clicks" without effect).
reveal() {
  local fr wr y wx wy wh dy
  case "$1" in prefs-*) ;; *) return 0 ;; esac
  for _ in $(seq 40); do
    fr=$(loki find "$W" --id "$1" -f json | jq -r '.[0].frame | "\(.y|floor)"')
    wr=$(loki windows --title Naru --pid "$PID" -f json | jq -r '.[0].frame | "\(.x|floor) \(.y|floor) \(.height|floor)"')
    set -- "$1" "$fr" $wr
    y=$2 wx=$3 wy=$4 wh=$5
    if [ "$y" -lt $((wy + 290)) ]; then dy=-250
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
shot() { loki screenshot --window "$W" -o "/tmp/desktop-prefs-tiers-live-fail-$$.png" >/dev/null 2>&1 && echo "screenshot: /tmp/desktop-prefs-tiers-live-fail-$$.png" >&2; true; }
label_is() { [ "$(label "$1")" = "$2" ]; }
value_is() { [ "$(value "$1")" = "$2" ]; }
cfg() { jq -c "$1" "$CFG" 2>/dev/null || echo "error"; }
cfg_is() { [ "$(cfg "$1")" = "$2" ]; }
type_into() { click "$1"; loki type --window "$W" "$2" >/dev/null; }
retype() { click "$1"; loki key --window "$W" cmd+a >/dev/null; loki key --window "$W" backspace >/dev/null; loki type --window "$W" "$2" >/dev/null; }
TIERS=".pricing[\"$P\"].tiers | if . == null then null else map(.above_tokens) end"

# scrub: discards any unsaved Pricing draft the app holds (a failed run leaves
# one, and the tab keeps a dirty draft across a reload). Reopening the tab
# takes the fresh table from config.json; the row's "reset to default" then
# puts its boxes and tiers back to a clean row, and a second reopen re-seeds
# it from the file.
scrub() {
  click settings-tab-hooks
  click settings-tab-pricing
  wait_for 8 "the pricing tab" has_element prefs-cc-reset
  wait_for 8 "the $P row" has_element "$ROW-tier-add"
  sleep 1
  if has_element "$ROW-clear"; then click "$ROW-clear"; fi
  click settings-tab-hooks
  click settings-tab-pricing
  wait_for 8 "the $P row" has_element "$ROW-tier-add"
}

# --- 0. start clean --------------------------------------------------------------
click nav-settings
scrub
echo "ok: the Pricing tab starts with no leftover draft"

# --- 1. the built-in's tier is shown ------------------------------------------
click nav-settings
click settings-tab-pricing
wait_for 8 "the pricing tab" has_element prefs-cc-reset
wait_for 8 "the built-in tier's threshold box" has_element "$ROW-tier0-above"
wait_for 3 "the threshold to read 100000" value_is "$ROW-tier0-above" 100000
has_element "$ROW-tier1-above" && fail "a second tier is shown before any is added"
echo "ok: $P shows its built-in tier (above 100000)"

# --- 2. add a tier; a half-filled one and a repeated threshold are named ------
click "$ROW-tier-add"
wait_for 5 "the second tier row" has_element "$ROW-tier1-above"
type_into "$ROW-tier1-above" 50000
wait_for 3 "the half-filled tier to be named" has_element "$ROW-error"
echo "ok: a half-filled tier is named"
type_into "$ROW-tier1-input" 1
type_into "$ROW-tier1-output" 2
type_into "$ROW-tier1-cache_read" 0.1
type_into "$ROW-tier1-cache_write" 3
type_into "$ROW-tier1-cache_write_1h" 4
wait_for 3 "the complete tier to clear the error" no_element "$ROW-error"
retype "$ROW-tier1-above" 100000
wait_for 3 "the repeated threshold to be named" has_element "$ROW-error"
echo "ok: a threshold another tier has is named"
retype "$ROW-tier1-above" 50000
wait_for 3 "the error to clear" no_element "$ROW-error"
if [ -n "${TIERS_SHOT:-}" ]; then
  reveal "$ROW-tier1-above"
  loki screenshot --window "$W" -o "$TIERS_SHOT" >/dev/null || fail "screenshot to $TIERS_SHOT"
fi

# --- 3. save: both tiers, ascending -------------------------------------------
click prefs-pricing-save
wait_for 3 "config to hold both tiers, ascending" cfg_is "$TIERS" "[50000,100000]"
[ "$(cfg ".pricing[\"$P\"].tiers[0].cache_read")" = 0.1 ] || fail "the new tier's cache_read was not saved"
echo "ok: save wrote tiers [50000,100000] to config.json"

# --- 4. remove the first tier --------------------------------------------------
wait_for 5 "the reloaded row to hold two tiers" has_element "$ROW-tier1-above"
wait_for 5 "the save to settle" label_is prefs-pricing-state saved
click "$ROW-tier0-remove"
wait_for 3 "the second tier row to go" no_element "$ROW-tier1-above"
click prefs-pricing-save
wait_for 3 "config to hold the built-in's tier alone" cfg_is "$TIERS" "[100000]"
echo "ok: remove tier + save left [100000]"

# --- 5. reset to default -------------------------------------------------------
wait_for 5 "the save to settle" label_is prefs-pricing-state saved
click "$ROW-clear"
click prefs-pricing-save
wait_for 3 "the override to be removed" cfg_is ".pricing[\"$P\"]" null
echo "ok: reset to default + save removed the override"

echo "desktop-prefs-tiers-live: PASS"
