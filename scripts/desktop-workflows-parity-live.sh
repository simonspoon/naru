#!/usr/bin/env bash
# Live check of the desktop Workflows parity gaps ported in naru task 2965
# (docs/desktop.md Workflows): export through the native save panel, import
# through the native open panel with its result panel, the per-kind typed
# inspector, and the History tab's diff and restore. macOS only, needs loki
# and jq and a display; expects the app already running from this checkout via
# scripts/dev-desktop.sh (own NARU_DEV_DIR / NARU_DEV_PORT, see
# desktop-live-lib.sh). No serve is needed (nothing here runs a workflow).
# Never the real install: every naru command carries the dev NARU_HOME/NARU_DB.
#
# Asserts:
#   - wf-export opens the save panel; the file it writes is a naru-workflow
#     export holding the workflow's two nodes;
#   - wf-import on the overview, fed that file through the open panel, shows
#     wf-import-panel with the "(imported)" rename and creates a disabled copy
#     (`naru workflow list`); wf-import-open opens its builder;
#   - the cli node's typed inspector has a labelled timeout field; a timeout of
#     0 is refused before saving (the store keeps the old config); command and
#     timeout 42 save as a string and a number;
#   - the trigger's "every (minutes)" field appears only after the time mode is
#     picked, and saving writes mode time / every_minutes 15;
#   - the History tab lists the revisions, the newest's diff names the new
#     command, and restoring revision 1 (confirmed) puts the import's command
#     back and adds a `restore of 1` revision (`naru workflow revisions`).
# The workflows are deleted from the CLI on exit.
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-workflows-parity-live: skipped (macOS only)"; exit 0; fi
fail() { echo "FAIL: $*" >&2; exit 1; }
trap 'echo "FAIL: line $LINENO: $BASH_COMMAND" >&2' ERR

. "$(dirname "$0")/desktop-live-lib.sh"
naru_dev() { NARU_HOME="$DEV" NARU_DB="$DEV/naru.db" naru "$@"; }
PID=$(desktop_pid) || fail "naru-desktop is not running from $ROOT (scripts/dev-desktop.sh); or set NARU_DESKTOP_PID"
desktop_place "$PID"
W=$(loki windows --title Naru --pid "$PID" -f json | jq -r '.[0].window_id // empty')
[ -n "$W" ] || fail "no window titled Naru for pid $PID"

TMPD=$(mktemp -d "${TMPDIR:-/tmp}/wf-parity.XXXXXX")
wf="" imp=""
cleanup() {
  [ -n "$wf" ] && naru_dev workflow delete "$wf" >/dev/null 2>&1
  [ -n "$imp" ] && naru_dev workflow delete "$imp" >/dev/null 2>&1
  rm -rf "${TMPD:?}"
  true
}
trap cleanup EXIT

loki tree "$W" --depth 1 -f json >/dev/null   # the throwaway query
sleep 1

has_element() { [ -n "$(loki find "$W" --id "$1" -f json | jq -r '.[0].identifier // empty')" ]; }
# center <ax id>: "x y" of the element's centre in screen points.
center() { loki find "$W" --id "$1" -f json | jq -r '.[0].frame | "\(.x + .width / 2 | floor) \(.y + .height / 2 | floor)"'; }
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
# press <ax id>: a real mouse click at the element's centre (cards and edge
# pills select on the press, not on an accessibility "click").
press() {
  wait_for 5 "element $1" has_element "$1"
  read -r cx cy < <(center "$1")
  loki click --window "$W" "$cx" "$cy" >/dev/null
}
type_into() { click "$1"; loki type --window "$W" "$2" >/dev/null; }
replace_in() { click "$1"; loki key --window "$W" cmd+a >/dev/null; loki type --window "$W" "$2" >/dev/null; }
label() { loki find "$W" --id "$1" -f json | jq -r '.[0].title // empty'; }
label_is() { [ "$(label "$1")" = "$2" ]; }
wait_for() {
  local secs=$1 what=$2; shift 2
  local n=$((secs * 4))
  for _ in $(seq "$n"); do
    "$@" && return 0
    sleep 0.25
  done
  fail "$what (not within ${secs} s)"
}
# drag <from ax id> <to ax id>: a real press, move, release between two centres.
drag() {
  local a b
  read -r ax ay < <(center "$1")
  read -r bx by < <(center "$2")
  loki drag --window "$W" "$ax" "$ay" "$bx" "$by" --steps 20 >/dev/null
}
# palette <kind>: clicks a palette button, wheel-scrolling the palette column
# (over its first button, never over the stage, whose wheel zooms) until the
# button's centre is inside the window.
palette() {
  local id="wf-palette-$1" y wx wy wh px py stage_bottom
  for _ in $(seq 20); do
    y=$(center "$id" | cut -d' ' -f2)
    read -r wx wy wh < <(loki windows --title Naru --pid "$PID" -f json | jq -r '.[0].frame | "\(.x|floor) \(.y|floor) \(.height|floor)"')
    stage_bottom=$(loki find "$W" --id wf-canvas -f json | jq -r '.[0].frame | (.y + .height) | floor')
    if [ "$y" -lt "$((stage_bottom - 20))" ] && [ "$y" -lt "$((wy + wh - 40))" ]; then break; fi
    read -r px py < <(center wf-palette-trigger)
    # Inside the palette, just above the stage's bottom (a fixed offset from
    # the window top can land on the toolbar).
    loki wheel --window "$W" "$px" "$((stage_bottom - 60))" "0,200" >/dev/null
    sleep 0.2
  done
  click "$id"
}
wf_show() { naru_dev workflow show "$wf"; }
nodes_of_kind() { wf_show | jq -r --arg k "$1" '[.nodes[] | select(.kind == $k)][0].id // empty'; }
node_count_is() { [ "$(wf_show | jq '.nodes | length')" = "$1" ]; }
workflow_id() { naru_dev workflow list | jq -r --arg n "$1" '[.[] | select(.name == $n)][0].id // empty'; }

# panel_path <full path>: in the native save / open panel the app just opened,
# Go to (cmd+shift+g) the path, then accept it (Return in the Go-to sheet,
# Return in the panel).
panel_path() {
  sleep 2
  loki key cmd+shift+g >/dev/null; sleep 1.5
  loki key cmd+a >/dev/null
  loki type "$1" >/dev/null; sleep 1
  loki key return >/dev/null; sleep 1.5
  loki key return >/dev/null; sleep 1.5
}
show() { naru_dev workflow show "$1"; }
node_of() { show "$1" | jq -r --arg k "$2" '[.nodes[] | select(.kind == $k)][0].id // empty'; }
cfg() { show "$1" | jq -c --argjson id "$2" '.nodes[] | select(.id == $id) | .config'; }
workflow_id() { naru_dev workflow list | jq -r --arg n "$1" '[.[] | select(.name == $n)][0].id // empty'; }

# --- a workflow to export ------------------------------------------------------
name="aaa-wf-parity-$$"
wf=$(naru_dev workflow create "$name" | jq -r '.id')
t=$(naru_dev workflow node create "$wf" trigger Start --x 40 --y 40 | jq -r '.id')
c=$(naru_dev workflow node create "$wf" cli Echo --config '{"command":"echo from-export"}' --x 320 --y 40 | jq -r '.id')
naru_dev workflow edge create "$wf" "$t" "$c" >/dev/null
click nav-workflows
wait_for 10 "the overview row" has_element "workflows-row-$wf-name"
click "workflows-row-$wf-name"
wait_for 10 "the builder" has_element wf-menu

# --- export ----------------------------------------------------------------------
file="$TMPD/exported.naru-workflow.json"
click wf-menu
wait_for 5 "the more menu" has_element wf-export
click wf-export
panel_path "$file"
wait_for 10 "the exported file" test -s "$file"
[ "$(jq -r '.format' "$file")" = naru-workflow ] || fail "the export file's format is not naru-workflow"
[ "$(jq '.nodes | length' "$file")" = 2 ] || fail "the export file does not hold the two nodes"
wait_for 5 "wf-export-status" has_element wf-export-status
echo "ok: export wrote $file through the save panel ($(label wf-export-status))"

# --- import ----------------------------------------------------------------------
click nav-workflows
wait_for 5 "the import button" has_element wf-import
click wf-import
panel_path "$file"
wait_for 10 "the import panel" has_element wf-import-panel
imp_name="$name (imported)"
imported() { [ -n "$(workflow_id "$imp_name")" ]; }
wait_for 5 "naru workflow list to hold the imported copy" imported
imp=$(workflow_id "$imp_name")
[ "$(show "$imp" | jq -r '.workflow.enabled')" = false ] || fail "the imported workflow is enabled"
case "$(label wf-import-headline)" in *"(imported)"*renamed*) ;; *) fail "the headline does not name the rename: $(label wf-import-headline)" ;; esac
echo "ok: import made $imp: $(label wf-import-headline)"
click wf-import-open
wait_for 10 "the imported builder" has_element wf-canvas
ic=$(node_of "$imp" cli); it=$(node_of "$imp" trigger)
click wf-zoom-fit
sleep 1

# --- typed inspector: cli ----------------------------------------------------------
press "wf-node-$ic-title"
wait_for 5 "the cli's inspector" has_element wf-inspector-field-command
[ "$(label wf-inspector-field-timeout_secs-row)" = "timeout (seconds)" ] || fail "the timeout field is not labelled: $(label wf-inspector-field-timeout_secs-row)"
before=$(cfg "$imp" "$ic")
replace_in wf-inspector-field-timeout_secs 0
click wf-inspector-save
sleep 1
has_element wf-inspector-draft-error || has_element wf-inspector-error || fail "a timeout of 0 showed no error"
[ "$(cfg "$imp" "$ic")" = "$before" ] || fail "a timeout of 0 was saved"
echo "ok: a timeout of 0 is refused: $(label wf-inspector-draft-error)$(label wf-inspector-error)"
replace_in wf-inspector-field-command 'echo typed-2965'
replace_in wf-inspector-field-timeout_secs 42
click wf-inspector-save
saved() { [ "$(cfg "$imp" "$ic" | jq -c '[.command, .timeout_secs]')" = '["echo typed-2965",42]' ]; }
wait_for 5 "the cli's command and numeric timeout in naru workflow show" saved
echo "ok: the typed inspector saved $(cfg "$imp" "$ic")"

# --- typed inspector: trigger ------------------------------------------------------
press "wf-node-$it-title"
wait_for 5 "the trigger's inspector" has_element wf-inspector-field-mode-time
! has_element wf-inspector-field-every_minutes || fail "every (minutes) shows for a manual trigger"
click wf-inspector-field-mode-time
wait_for 5 "the every (minutes) field" has_element wf-inspector-field-every_minutes
replace_in wf-inspector-field-every_minutes 15
click wf-inspector-save
timed() { [ "$(cfg "$imp" "$it" | jq -c '[.mode, .every_minutes]')" = '["time",15]' ]; }
wait_for 5 "mode time, every 15 in naru workflow show" timed
echo "ok: the trigger's every (minutes) appeared for time and saved $(cfg "$imp" "$it")"

# --- history -------------------------------------------------------------------------
revs() { naru_dev workflow revisions "$imp" | jq 'length'; }
n=$(revs)
[ "$n" -ge 2 ] || fail "only $n revisions after the edits"
click wf-menu
wait_for 5 "the more menu" has_element wf-history
click wf-history
wait_for 5 "revision $n in the list" has_element "wf-history-rev-$n"
wait_for 5 "the newest diff to name the new command" sh -c "loki find '$W' --id wf-history-body -f json | jq -r '.[0].title' | grep -q typed-2965"
click wf-history-rev-1
wait_for 5 "revision 1 selected" sh -c "loki find '$W' --id wf-history-rev-1 -f json | jq -r '.[0].title' | grep -q selected"
click wf-history-restore
wait_for 5 "the confirm" has_element wf-history-confirm
click wf-history-confirm
restored() { [ "$(cfg "$imp" "$ic" | jq -r '.command')" = "echo from-export" ]; }
wait_for 5 "the import's command back in naru workflow show" restored
[ "$(naru_dev workflow revisions "$imp" | jq -r '.[0].reason')" = "restore of 1" ] || fail "the newest revision is not 'restore of 1'"
wait_for 5 "the restore note" has_element wf-history-note
echo "ok: History restored revision 1 ($(label wf-history-note))"
shot="${NARU_PARITY_SHOT:-${TMPDIR:-/tmp}/desktop-workflows-parity.png}"
loki screenshot --window "$W" --output "$shot" >/dev/null && echo "ok: screenshot $shot"
echo "desktop-workflows-parity-live: PASS"
