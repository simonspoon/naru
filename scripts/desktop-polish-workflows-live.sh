#!/usr/bin/env bash
# Live check of the Artifacts + workflows polish (naru task 2951,
# crates/naru-desktop/VISUAL.md section "Artifacts + workflows (+ canvas)").
# macOS only, needs loki, khora, jq, sips and a display. Expects the app
# already running via scripts/dev-desktop.sh (the dev env, ~/.naru-dev) and
# the dev serve on :7771 (scripts/dev-env.sh). Runs in parallel with other
# worktrees' runs: own NARU_DEV_DIR/NARU_DEV_PORT, input serialized by
# desktop-live-lib.sh. Never the real install: it refuses :7777.
#
# It re-takes the group's web/native pairs, the web viewport set to the native
# window's size at its pixel ratio and the same theme:
#   <out>/dark/artifacts-{native,web}.png (the Artifacts tab, one selected),
#   artifacts--workflows-{native,web}.png (the project's Workflows tab) and
#   artifacts--canvas-{native,web}.png (the builder's canvas)
#   <out>/light/artifacts--canvas-{native,web}.png
# <out> is $NARU_AUDIT_OUT or $TMPDIR/naru-polish-workflows; screenshots never
# go in the repo. Along the way it asserts what the polish must keep: the
# artifact list, detail and its Edit/Delete; each workflow row's name, trigger
# line, run/toggle/duplicate/delete and the create row; the canvas's palette
# items, toolbar and both nodes, the trigger by its title. One throwaway
# project (a task, a markdown artifact, a two-node workflow) is created and
# deleted on exit; the theme in force before the run is put back. Every naru
# command carries the dev NARU_HOME/NARU_DB.
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-polish-workflows-live: skipped (macOS only)"; exit 0; fi
fail() { echo "FAIL: $*" >&2; exit 1; }

. "$(dirname "$0")/desktop-live-lib.sh"
[ "$((10#$PORT))" != 7777 ] || fail "refusing port 7777 (the real install's)"
SERVE="http://127.0.0.1:$PORT"
OUT="${NARU_AUDIT_OUT:-${TMPDIR:-/tmp}/naru-polish-workflows}"
SETTLE="${NARU_AUDIT_SETTLE:-1.5}"
naru_dev() { NARU_HOME="$DEV" NARU_DB="$DEV/naru.db" naru "$@"; }

PID=$(desktop_pid) || fail "naru-desktop is not running from $ROOT (scripts/dev-desktop.sh); or set NARU_DESKTOP_PID"
desktop_place "$PID"
W=$(loki windows --title Naru --pid "$PID" -f json | jq -r '.[0].window_id // empty')
[ -n "$W" ] || fail "no window titled Naru for pid $PID"
curl -fsS "$SERVE/api/projects" >/dev/null || fail "dev serve is not answering at $SERVE"

# The web viewport is the native window's size (points) at its pixel ratio.
read -r WW WH < <(loki windows --pid "$PID" -f json | jq -r --argjson w "$W" '.[] | select(.window_id == $w) | .frame | "\(.width | floor) \(.height | floor)"') || fail "no frame for window $W"
mkdir -p "$OUT"
loki screenshot --window "$W" -o "$OUT/.probe.png" >/dev/null
px=$(sips -g pixelWidth "$OUT/.probe.png" | awk '/pixelWidth/ {print $2}')
DPR=$(( (px + WW / 2) / WW ))
[ "$DPR" -ge 1 ] || DPR=1
rm -f "$OUT/.probe.png"

prev_theme=$(jq -r '.appearance.theme // "system"' "$DEV/config.json" 2>/dev/null || echo system)
[ -n "$prev_theme" ] || prev_theme=system
project=""
S=""
cleanup() {
  [ -n "$S" ] && khora kill "$S" >/dev/null 2>&1
  [ -n "$project" ] && naru_dev project delete "$project" >/dev/null 2>&1
  naru_dev theme use "$prev_theme" >/dev/null 2>&1
  true
}
trap cleanup EXIT

# --- Seed ----------------------------------------------------------------------
project=$(naru_dev project create "Workflows polish $$" --no-git | jq -r '.id')
[ -n "$project" ] || fail "could not create the throwaway project"
task=$(naru_dev task create "Draft the onboarding checklist" --project "$project" --status todo | jq -r '.id')
art=$(naru_dev artifact create "$project" "Release notes" --content-type text/markdown --task "$task" \
  --body $'# Release notes\n\n- **Board** cards show tags\n- Inbox items can be assigned\n' | jq -r '.id')
wf=$(naru_dev workflow create "polish-$$" --project "$project" | jq -r '.id')
n1=$(naru_dev workflow node create "$wf" trigger "Start" | jq -r '.id')
n2=$(naru_dev workflow node create "$wf" cli "Say hello" --config '{"command":"echo hello"}' | jq -r '.id')
naru_dev workflow edge create "$wf" "$n1" "$n2" >/dev/null
echo "ok: seeded project $project (artifact $art, workflow $wf); window ${WW}x${WH} @${DPR}x"

# --- Drivers -------------------------------------------------------------------
S=$(khora launch --window-size "${WW}x${WH}" -f json | jq -r '.session_id // .id // empty')
[ -n "$S" ] || fail "khora launch gave no session"
khora set-viewport "$S" "${WW}x${WH}" "$DPR" >/dev/null

loki tree "$W" --depth 1 -f json >/dev/null   # the throwaway query
sleep 1
element() { loki find "$W" --id "$1" -f json | jq -c '.[0] // empty'; }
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
# wait_for <what> <command...>: polls for up to 60 s.
wait_for() {
  local what=$1; shift
  for _ in $(seq 240); do "$@" && return 0; sleep 0.25; done
  fail "$what (not within 60 s)"
}
label() { element "$1" | jq -r '.title // empty'; }
web() { khora navigate "$S" "$SERVE/#$1" >/dev/null; }
reload_web() { khora navigate "$S" about:blank >/dev/null; khora navigate --no-cache "$S" "$SERVE/#/" >/dev/null; sleep 2; }

dir=""
shots=0
# snap <shot>: the native window and the web viewport, after $SETTLE.
snap() {
  sleep "$SETTLE"
  loki screenshot --window "$W" -o "$dir/$1-native.png" >/dev/null
  khora screenshot "$S" --viewport -o "$dir/$1-web.png" >/dev/null
  [ -s "$dir/$1-native.png" ] && [ -s "$dir/$1-web.png" ] || fail "shot $1 is missing an image"
  shots=$((shots + 1))
  echo "ok: $dir/$1-{native,web}.png"
}

artifacts() {
  click "nav-project-$project"
  click project-tab-artifacts
  wait_for "the artifact list" has_element "artifact-item-$art"
  click "artifact-item-$art"
  wait_for "the artifact detail" has_element artifact-detail-name
  for id in artifacts-new artifact-edit artifact-delete artifact-markdown; do
    has_element "$id" || fail "the Artifacts tab has no $id"
  done
  [ "$(label artifact-detail-name)" = "Release notes" ] || fail "the detail is named '$(label artifact-detail-name)'"
  echo "ok: the artifact list, detail, Edit and Delete are drawn"
}
workflows() {
  click "nav-project-$project"
  click project-tab-workflows
  wait_for "the workflow row" has_element "workflows-item-$wf-name"
  for s in name trigger run toggle duplicate delete; do
    has_element "workflows-item-$wf-$s" || fail "the workflow row has no workflows-item-$wf-$s"
  done
  for id in workflows-create-input workflows-create-save; do
    has_element "$id" || fail "the Workflows tab has no $id"
  done
  [ "$(label "workflows-item-$wf-name")" = "polish-$$" ] || fail "the row title is '$(label "workflows-item-$wf-name")'"
  [ "$(label "workflows-item-$wf-run")" = "run" ] || fail "the run pill is labelled '$(label "workflows-item-$wf-run")'"
  echo "ok: the row's title, trigger line, run/toggle/duplicate/delete and the create row are drawn"
}
canvas() {
  workflows
  click "workflows-item-$wf-name"
  wait_for "the workflow builder" has_element wf-canvas
  wait_for "the trigger node" has_element "wf-node-$n1"
  for id in wf-palette-trigger wf-palette-cli wf-palette-group-triggers wf-zoom-fit wf-auto-layout "wf-node-$n2"; do
    has_element "$id" || fail "the canvas has no $id"
  done
  [ "$(label "wf-node-$n1-title")" = "Start" ] || fail "the trigger title reads '$(label "wf-node-$n1-title")'"
  echo "ok: the palette, toolbar and both nodes are drawn"
}

# --- Dark: the pairs, and what the polish must keep ----------------------------
naru_dev theme use dark >/dev/null
dir="$OUT/dark"
rm -rf "${dir:?}"
mkdir -p "$dir"
reload_web
sleep 1   # the app re-reads the theme on its next Changes

artifacts
web "/projects/$project/artifacts"
khora find "$S" ".artifacts-list li" -f json >/dev/null 2>&1 && khora click "$S" ".artifacts-list li" >/dev/null 2>&1 || true
snap artifacts

workflows
web "/projects/$project/workflows"
snap artifacts--workflows

canvas
web "/projects/$project/workflows/$wf"
snap artifacts--canvas

# --- Light spot-check ----------------------------------------------------------
naru_dev theme use light >/dev/null
dir="$OUT/light"
rm -rf "${dir:?}"
mkdir -p "$dir"
reload_web
sleep 1
canvas
web "/projects/$project/workflows/$wf"
snap artifacts--canvas

echo "desktop-polish-workflows-live: PASS ($shots pairs in $OUT)"
