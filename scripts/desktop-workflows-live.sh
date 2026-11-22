#!/usr/bin/env bash
# Live check of the native desktop app's Workflows screens and node canvas
# (naru task 2912, docs/desktop.md). macOS only, needs loki, jq and curl and a
# display. Expects the app already running via scripts/dev-desktop.sh (the dev
# env, ~/.naru-dev), a window at least 900 pt tall (the canvas stage is 480 pt
# under the builder's header), and the dev serve on :7771
# (scripts/dev-env.sh), which starts the runs. Runs in parallel with other
# worktrees' runs: own NARU_DEV_DIR/NARU_DEV_PORT, input serialized by
# desktop-live-lib.sh. Never the real install: it refuses port 7777, and the
# app and every naru command here carry the dev NARU_HOME/NARU_DB.
#
# Asserts:
#   - nav-workflows opens the overview; "Add workflow" (name, create) lands in
#     `naru workflow list` within 3 s and opens the builder (`wf-canvas`);
#   - palette clicks add a trigger, a cli and an output(log) node, each in
#     `naru workflow show` within 3 s;
#   - the inspector sets the cli's command to `echo hello-2912` (in `naru
#     workflow show`);
#   - Auto layout and fit spread the cards; dragging a card by its title changes
#     its y in `naru workflow show` (a real mouse drag);
#   - dragging handle to handle wires trigger -> cli -> output: two exec edges in
#     `naru workflow show`;
#   - the Run button starts a run on dev serve; `wf-run-state` reads succeeded,
#     the cli card's `wf-node-<id>-status` reads ok, and `naru workflow runs` /
#     `run-show` agree (status succeeded, the cli's output has hello-2912);
#   - `naru workflow node update --title` shows on the card within 2 s;
#   - the overview's On switch flips `enabled` in `naru workflow show` and the
#     row follows `naru workflow update --enabled`;
#   - a project's Workflows tab lists a project workflow with its trigger label;
#   - delete (armed, confirmed) in the builder removes the workflow from `naru
#     workflow list`.
# The workflows and the project are deleted from the CLI on exit.
# Not driven here (headless-tested in crates/naru-desktop/tests/workflows.rs):
# edge selection and deletion, the inspector's error lines, parallel / join label
# edits, built-in read-only, the Log and Recent runs tabs.
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-workflows-live: skipped (macOS only)"; exit 0; fi
fail() { echo "FAIL: $*" >&2; exit 1; }

. "$(dirname "$0")/desktop-live-lib.sh"
SERVE="${NARU_DEV_SERVE_URL:-http://127.0.0.1:$PORT}"
case "$SERVE" in *:7777|*:7777/*) fail "refusing the real install's serve ($SERVE)" ;; esac
naru_dev() { NARU_HOME="$DEV" NARU_DB="$DEV/naru.db" naru "$@"; }
PID=$(desktop_pid) || fail "naru-desktop is not running from $ROOT (scripts/dev-desktop.sh); or set NARU_DESKTOP_PID"
desktop_place "$PID"
W=$(loki windows --title Naru --pid "$PID" -f json | jq -r '.[0].window_id // empty')
[ -n "$W" ] || fail "no window titled Naru for pid $PID"
curl -fsS "$SERVE/api/live" >/dev/null 2>&1 || fail "no dev serve at $SERVE (scripts/dev-env.sh)"

wf="" project="" pwf=""
cleanup() {
  [ -n "$wf" ] && naru_dev workflow delete "$wf" >/dev/null 2>&1
  [ -n "$pwf" ] && naru_dev workflow delete "$pwf" >/dev/null 2>&1
  [ -n "$project" ] && naru_dev project delete "$project" >/dev/null 2>&1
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

# --- Add workflow -------------------------------------------------------------
click nav-workflows
wait_for 5 "the overview" has_element workflows-add
name="aaa-desktop-workflows-live-$$"
click workflows-add
wait_for 5 "the add form" has_element workflows-add-input
type_into workflows-add-input "$name"
click workflows-add-save
exists() { [ -n "$(workflow_id "$name")" ]; }
wait_for 3 "naru workflow list to hold the workflow" exists
wf=$(workflow_id "$name")
wait_for 5 "the builder" has_element wf-canvas
echo "ok: Add workflow made $wf ($name) and opened its builder"

stage_bottom=$(loki find "$W" --id wf-canvas -f json | jq -r '.[0].frame | (.y + .height) | floor')
win_bottom=$(loki windows --title Naru --pid "$PID" -f json | jq -r '.[0].frame | (.y + .height) | floor')
[ "$stage_bottom" -le "$win_bottom" ] || fail "the window is too short for the canvas (stage ends at $stage_bottom, window at $win_bottom): make it at least 900 pt tall"

# --- the palette --------------------------------------------------------------
palette trigger
wait_for 3 "the trigger node" node_count_is 1
palette cli
wait_for 3 "the cli node" node_count_is 2
palette output
wait_for 3 "the output node" node_count_is 3
trigger=$(nodes_of_kind trigger); cli=$(nodes_of_kind cli); output=$(nodes_of_kind output)
[ -n "$trigger" ] && [ -n "$cli" ] && [ -n "$output" ] || fail "the three nodes are not a trigger, a cli and an output"
echo "ok: palette clicks added trigger $trigger, cli $cli, output $output"

# --- the inspector ------------------------------------------------------------
press "wf-node-$cli-title"
wait_for 5 "the cli's inspector" has_element wf-inspector-field-command
replace_in wf-inspector-field-command 'echo hello-2912'
click wf-inspector-save
command_is() { [ "$(wf_show | jq -r --argjson id "$cli" '.nodes[] | select(.id == $id) | .config.command')" = "echo hello-2912" ]; }
wait_for 3 "naru workflow show to read the command" command_is
echo "ok: the inspector saved the cli's command"

# --- layout and a card drag ---------------------------------------------------
node_y() { wf_show | jq -r --argjson id "$1" '.nodes[] | select(.id == $id) | .y'; }
click wf-auto-layout
sleep 1
click wf-zoom-fit
sleep 1
y0=$(node_y "$trigger")
read -r tx ty < <(center "wf-node-$trigger-title")
loki drag --window "$W" "$tx" "$ty" "$tx" "$((ty + 60))" --steps 20 >/dev/null
moved() { [ "$(node_y "$trigger")" != "$y0" ]; }
wait_for 3 "naru workflow show to read the dragged card's new y" moved
echo "ok: dragging the trigger card moved its y from $y0 to $(node_y "$trigger")"
sleep 1

# --- wires --------------------------------------------------------------------
drag "wf-node-$trigger-handle-flow-out" "wf-node-$cli-handle-flow-in"
edges_are() { [ "$(wf_show | jq -r '[.edges[] | select(.kind == "exec") | "\(.from_node)>\(.to_node)"] | sort | join(",")')" = "$1" ]; }
one_edge() { edges_are "$trigger>$cli"; }
wait_for 3 "the trigger -> cli edge" one_edge
sleep 1
drag "wf-node-$cli-handle-flow-out" "wf-node-$output-handle-flow-in"
both_edges() { edges_are "$(printf '%s\n' "$cli>$output" "$trigger>$cli" | LC_ALL=C sort | paste -sd, -)"; }
wait_for 3 "the cli -> output edge" both_edges
echo "ok: handle drags made the two exec edges"

# --- run ----------------------------------------------------------------------
click wf-run
wait_for 30 "wf-run-state to read succeeded" label_is wf-run-state succeeded
wait_for 5 "the cli card's status to read ok" label_is "wf-node-$cli-status" ok
run=$(naru_dev workflow runs "$wf" | jq -r '.[0].id')
[ "$(naru_dev workflow runs "$wf" | jq -r '.[0].status')" = succeeded ] || fail "naru workflow runs does not list a succeeded run"
naru_dev workflow run-show "$run" | jq -r --argjson id "$cli" '.steps[] | select(.node_id == $id) | .output' | grep -q hello-2912 \
  || fail "the cli step's output in run-show has no hello-2912"
echo "ok: the run $run went through dev serve; the app reads succeeded and the cli card ok"

# --- a CLI-made change --------------------------------------------------------
naru_dev workflow node update "$cli" --title "renamed-by-cli-$$" >/dev/null
wait_for 2 "the card's title to follow naru workflow node update" label_is "wf-node-$cli-title" "renamed-by-cli-$$"
echo "ok: naru workflow node update --title showed on the card"

# --- the overview's On switch -------------------------------------------------
click nav-workflows
wait_for 5 "the overview row" has_element "workflows-row-$wf-enabled"
enabled() { wf_show | jq -r '.workflow.enabled'; }
before=$(enabled)
click "workflows-row-$wf-enabled"
flipped() { [ "$(enabled)" != "$before" ]; }
wait_for 3 "naru workflow show to read the flipped switch" flipped
naru_dev workflow update "$wf" --enabled "$before" >/dev/null
reads() { label_is "workflows-row-$wf-enabled" "On: $([ "$before" = true ] && echo on || echo off)"; }
wait_for 3 "the row to follow naru workflow update --enabled" reads
echo "ok: the On switch reached the db and the row follows the CLI"

# --- a project's list ---------------------------------------------------------
project=$(naru_dev project create "desktop-workflows-live $$" --no-git | jq -r '.id')
pwf=$(naru_dev workflow create "aaa-project-workflow-$$" --project "$project" | jq -r '.id')
click "nav-project-$project"
click project-tab-workflows
wait_for 5 "the project's workflow row" has_element "workflows-item-$pwf"
trigger_label_ok() { case "$(label "workflows-item-$pwf-trigger")" in "no trigger"*) return 0 ;; *) return 1 ;; esac; }
wait_for 3 "its trigger label" trigger_label_ok
echo "ok: the project's Workflows tab lists $pwf with its trigger label"

# --- delete -------------------------------------------------------------------
click nav-workflows
wait_for 5 "the overview row" has_element "workflows-row-$wf-name"
click "workflows-row-$wf-name"
wait_for 5 "the builder" has_element wf-menu
click wf-menu
wait_for 3 "the more menu" has_element wf-delete
click wf-delete
wait_for 3 "the confirmation" has_element wf-delete-confirm
click wf-delete-confirm
gone() { [ -z "$(workflow_id "$name")" ]; }
wait_for 3 "naru workflow list to drop the workflow" gone
wf=""
echo "ok: delete (armed, confirmed) removed the workflow"
echo "desktop-workflows-live: PASS"
