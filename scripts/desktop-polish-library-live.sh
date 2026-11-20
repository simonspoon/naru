#!/usr/bin/env bash
# Live check of the Library polish (naru task 2950,
# crates/naru-desktop/VISUAL.md section "Library (+ scripts)"). macOS only,
# needs loki, khora, jq, sips and a display. Expects the app already running
# via scripts/dev-desktop.sh (the dev env, ~/.naru-dev) and the dev serve on
# :7771 (scripts/dev-env.sh). Runs in parallel with other worktrees' runs: own
# NARU_DEV_DIR/NARU_DEV_PORT, input serialized by desktop-live-lib.sh. Never
# the real install: it refuses :7777.
#
# It re-takes the group's web/native pairs, the web viewport set to the native
# window's size at its pixel ratio and the dark theme:
#   <out>/dark/library-{native,web}.png (the Claude Code tab) and
#   <out>/dark/library--scripts-{native,web}.png (the Scripts tab)
# <out> is $NARU_AUDIT_OUT or $TMPDIR/naru-polish-library; screenshots never go
# in the repo. Along the way it asserts what the polish must keep: the three
# tabs with the selected one's "(selected)" label, an agent row's name, meta,
# model pill ("model: sonnet") and edit button on one line (the row is one
# line tall: its name and its edit button share a centre within 8 px), a
# prompt row's placeholder, the Scripts tab's row with its name, meta, run and
# edit, and "+ new script". It seeds one agent, one prompt and one script on
# the dev db (deleted on exit); the theme in force before the run is put back.
# Every naru command carries the dev NARU_HOME/NARU_DB.
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-polish-library-live: skipped (macOS only)"; exit 0; fi
fail() { echo "FAIL: $*" >&2; exit 1; }

. "$(dirname "$0")/desktop-live-lib.sh"
[ "$((10#$PORT))" != 7777 ] || fail "refusing port 7777 (the real install's)"
SERVE="http://127.0.0.1:$PORT"
OUT="${NARU_AUDIT_OUT:-${TMPDIR:-/tmp}/naru-polish-library}"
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
agent="" prompt="" script=""
S=""
cleanup() {
  [ -n "$S" ] && khora kill "$S" >/dev/null 2>&1
  [ -n "$agent" ] && naru_dev library delete "$agent" >/dev/null 2>&1
  [ -n "$prompt" ] && naru_dev library delete "$prompt" >/dev/null 2>&1
  [ -n "$script" ] && naru_dev script delete "$script" >/dev/null 2>&1
  naru_dev theme use "$prev_theme" >/dev/null 2>&1
  true
}
trap cleanup EXIT

# --- Seed ----------------------------------------------------------------------
# "aaa-" sorts each item to the top of its group, on screen without scrolling.
body=$'---\nname: aaa-polish-agent\nmodel: sonnet\n---\nA throwaway agent for the polish check.'
agent=$(naru_dev library create agent "aaa-polish-agent-$$" --body "$body" | jq -r '.id')
prompt=$(naru_dev library create prompt "aaa-polish-prompt-$$" --body 'remember this' | jq -r '.id')
script=$(naru_dev script create "aaa-polish-script-$$" 'echo hello' | jq -r '.id')
[ -n "$agent" ] && [ -n "$prompt" ] && [ -n "$script" ] || fail "could not seed the items"
echo "ok: seeded agent $agent, prompt $prompt, script $script; window ${WW}x${WH} @${DPR}x"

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
wait_for() {
  local what=$1; shift
  for _ in $(seq 240); do "$@" && return 0; sleep 0.25; done
  fail "$what (not within 60 s)"
}
label() { element "$1" | jq -r '.title // empty'; }
label_is() { [ "$(label "$1")" = "$2" ]; }
mid_y() { element "$1" | jq -r '.frame | (.y + .height / 2) | floor'; }
# same_line <a> <b>: the two elements' centres are within 8 px vertically.
same_line() {
  local a b
  a=$(mid_y "$1"); b=$(mid_y "$2")
  [ -n "$a" ] && [ -n "$b" ] || fail "no frame for $1 or $2"
  [ $(( a > b ? a - b : b - a )) -le 8 ] || fail "$1 (y $a) and $2 (y $b) are not on one line"
}
web() { khora navigate "$S" "$SERVE/#$1" >/dev/null; }
reload_web() { khora navigate "$S" about:blank >/dev/null; khora navigate --no-cache "$S" "$SERVE/#/" >/dev/null; sleep 2; }

dir=""
shots=0
snap() {
  sleep "$SETTLE"
  loki screenshot --window "$W" -o "$dir/$1-native.png" >/dev/null
  khora screenshot "$S" --viewport -o "$dir/$1-web.png" >/dev/null
  [ -s "$dir/$1-native.png" ] && [ -s "$dir/$1-web.png" ] || fail "shot $1 is missing an image"
  shots=$((shots + 1))
  echo "ok: $dir/$1-{native,web}.png"
}

naru_dev theme use dark >/dev/null
dir="$OUT/dark"
rm -rf "${dir:?}"
mkdir -p "$dir"
reload_web
sleep 1   # the app re-reads the theme on its next Changes

# --- The Claude Code tab ---------------------------------------------------------
click nav-library
click library-tab-claude-code
wait_for "the Claude Code tab to read selected" label_is library-tab-claude-code "Claude Code (selected)"
for t in scripts workflows; do has_element "library-tab-$t" || fail "no library-tab-$t"; done
a="library-item-$agent"
wait_for "the seeded agent's row" has_element "$a-edit"
for id in "$a-name" "$a-meta" "$a-model" "$a-edit" "$a-history" "$a-delete" library-group-agent; do
  has_element "$id" || fail "the agent row has no $id"
done
label_is "$a-model" "model: sonnet" || fail "the model pill reads '$(label "$a-model")', not 'model: sonnet'"
same_line "$a-name" "$a-edit"
same_line "$a-name" "$a-model"
p="library-item-$prompt"
wait_for "the seeded prompt's row" has_element "$p-placeholder"
same_line "$p-name" "$p-edit"
echo "ok: agent and prompt rows are one line each (name, meta, model pill, actions)"
web /library
snap library

# --- The Scripts tab -------------------------------------------------------------
click library-tab-scripts
wait_for "the Scripts tab to read selected" label_is library-tab-scripts "Scripts (selected)"
b="scripts-item-$script"
wait_for "the seeded script's row" has_element "$b-run"
for id in "$b-name" "$b-meta" "$b-cwd" "$b-run" "$b-edit" "$b-delete" scripts-new; do
  has_element "$id" || fail "the Scripts tab has no $id"
done
echo "ok: the script row and + new script are drawn"
web /library/scripts
snap library--scripts

echo "desktop-polish-library-live: PASS ($shots pairs in $OUT)"
