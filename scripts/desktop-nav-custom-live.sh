#!/usr/bin/env bash
# Live check of the native desktop app's nav arrangement (naru task 2943,
# docs/desktop.md, "Nav arrangement"). macOS only, needs loki, jq and a
# display. Expects the app already running via scripts/dev-desktop.sh (the dev
# env, ~/.naru-dev); pass NARU_DESKTOP_PID when more than one runs. One UI
# verifier at a time. Never the real install.
#
# Creates throwaway dev projects A and B (top level, A before B) and C (a
# child of A), then asserts:
#   - a real drag of B's row onto the top quarter of A's row puts B above A in
#     the nav AND in `naru project list` (what the web reads), B still top
#     level;
#   - `nav-collapse-<A>` hides C; after the app is quit and relaunched (this
#     worktree's own dev build, `scripts/dev-desktop.sh`, the dev env) A is
#     still collapsed; expanding brings C back;
#   - `nav-toggle` removes every `nav-project-*` row and `nav-dashboard`, and
#     shows them again.
# The projects are deleted on exit, the nav is left expanded and shown, and
# the app is left running. Every naru command carries the dev
# NARU_HOME/NARU_DB.
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-nav-custom-live: skipped (macOS only)"; exit 0; fi
fail() { echo "FAIL: $*" >&2; exit 1; }

ROOT="$(cd "$(dirname "$0")/.." && pwd -P)"
DEV="${NARU_DEV_DIR:-$HOME/.naru-dev}"
naru_dev() { NARU_HOME="$DEV" NARU_DB="$DEV/naru.db" naru "$@"; }
app_cwd() { lsof -a -p "$1" -d cwd -Fn 2>/dev/null | sed -n 's/^n//p'; }
# This script quits and relaunches the app, so without NARU_DESKTOP_PID it
# takes only an app started from this checkout, never another worktree's.
PID="${NARU_DESKTOP_PID:-}"
if [ -z "$PID" ]; then
  for p in $(pgrep -f '[t]arget/debug/naru-desktop'); do
    [ "$(app_cwd "$p")" = "$ROOT" ] && PID=$p && break
  done
fi
[ -n "$PID" ] || fail "naru-desktop is not running from $ROOT (scripts/dev-desktop.sh)"
W=""
find_window() {
  W=$(loki windows --title Naru --pid "$PID" -f json | jq -r '.[0].window_id // empty')
  [ -n "$W" ]
}
find_window || fail "no window titled Naru for pid $PID"

has_element() { [ -n "$(loki find "$W" --id "$1" -f json | jq -r '.[0].identifier // empty')" ]; }
no_element() { ! has_element "$1"; }
# How many project rows the nav shows.
rows() {
  loki find "$W" --label nav-project- -f json \
    | jq -r '[.[] | .identifier | select(type == "string" and startswith("nav-project-"))] | length'
}
no_project_rows() { [ "$(rows)" = 0 ]; }
top() { loki find "$W" --id "$1" -f json | jq -r '.[0].frame.y | floor'; }
frame() { loki find "$W" --id "$1" -f json | jq -r '.[0].frame | "\(.x + .width / 2 | floor) \(.y | floor) \(.height)"'; }
click() {
  for _ in 1 2 3 4 5 6 7 8 9 10; do
    if has_element "$1"; then
      loki click-element "$W" --id "$1" >/dev/null && return 0
    fi
    sleep 0.5
  done
  fail "no element $1"
}
# wait_for <seconds> <what> <command...>: polls every 0.25 s.
wait_for() {
  local secs=$1 what=$2; shift 2
  local n=$((secs * 4))
  for _ in $(seq "$n"); do
    "$@" && return 0
    sleep 0.25
  done
  fail "$what (not within ${secs} s)"
}

a=""; b=""; c=""
cleanup() {
  # Leave the nav shown and expanded, whatever happened.
  if [ -n "$W" ]; then
    if no_element nav-dashboard && has_element nav-toggle; then
      loki click-element "$W" --id nav-toggle >/dev/null 2>&1 || true
      sleep 1
    fi
    # A still collapsed (its child hidden): expand it.
    if [ -n "$a" ] && has_element "nav-collapse-$a" && no_element "nav-project-$c"; then
      loki click-element "$W" --id "nav-collapse-$a" >/dev/null 2>&1 || true
    fi
  fi
  for id in "$c" "$b" "$a"; do
    [ -z "$id" ] || naru_dev project delete "$id" >/dev/null 2>&1 || true
  done
  true
}
trap cleanup EXIT

a=$(naru_dev project create "desktop-nav-custom-live A $$" --no-git | jq -r '.id')
b=$(naru_dev project create "desktop-nav-custom-live B $$" --no-git | jq -r '.id')
c=$(naru_dev project create "desktop-nav-custom-live C $$" --no-git --parent "$a" | jq -r '.id')
[ -n "$a" ] && [ -n "$b" ] && [ -n "$c" ] || fail "could not create the throwaway projects"
echo "ok: created A=$a B=$b (top level) and C=$c (under A)"

loki tree "$W" --depth 1 -f json >/dev/null   # the throwaway query
sleep 1

# Start from the nav shown and A expanded, so a leftover state reads clearly.
if no_element nav-dashboard && has_element nav-toggle; then click nav-toggle; fi
for id in "$a" "$b" "$c"; do
  wait_for 10 "nav-project-$id to show" has_element "nav-project-$id"
done

# --- drag B above A ---------------------------------------------------------
before_order() {
  # B's row above A's, in the nav and in `naru project list`.
  [ "$(top "nav-project-$b")" -lt "$(top "nav-project-$a")" ]
}
# B before A in `naru project list`.
list_order() {
  naru_dev project list | jq -e --argjson a "$a" --argjson b "$b" \
    '[.[].id] as $ids | ($ids | index($b)) < ($ids | index($a))' >/dev/null
}
! list_order || fail "B is already before A in naru project list"
read -r ax ay ah < <(frame "nav-project-$a")
read -r bx by bh < <(frame "nav-project-$b")
tx="$ax"
ty=$(awk -v y="$ay" -v h="$ah" 'BEGIN { printf "%d", y + h * 0.12 }')
sy=$(awk -v y="$by" -v h="$bh" 'BEGIN { printf "%d", y + h * 0.5 }')
loki drag --window "$W" "$bx" "$sy" "$tx" "$ty" --steps 20 >/dev/null
wait_for 3 "B above A in the nav" before_order
wait_for 3 "naru project list to put B before A" list_order
parent=$(naru_dev project show "$b" | jq -r '.parent_id')
[ "$parent" = null ] || fail "B's parent is $parent after the drag, want null"
[ "$(naru_dev project show "$c" | jq -r '.parent_id')" = "$a" ] || fail "C is no longer under A"
echo "ok: the drag put B above A (nav and naru project list), B still top level"

# --- collapse A, restart, still collapsed ----------------------------------
click "nav-collapse-$a"
wait_for 5 "C to hide under the collapsed A" no_element "nav-project-$c"
has_element "nav-project-$a" || fail "A vanished with its subtree"
echo "ok: collapsing A hid C"

old=$PID
kill "$old"
for _ in $(seq 40); do kill -0 "$old" 2>/dev/null || break; sleep 0.25; done
kill -0 "$old" 2>/dev/null && fail "the app (pid $old) did not quit"
log=$(mktemp)
nohup "$ROOT/scripts/dev-desktop.sh" >"$log" 2>&1 &
new=""
for _ in $(seq 240); do
  for p in $(pgrep -f '[t]arget/debug/naru-desktop'); do
    [ "$p" != "$old" ] && [ "$(app_cwd "$p")" = "$ROOT" ] && new=$p
  done
  [ -n "$new" ] && break
  sleep 0.5
done
[ -n "$new" ] || fail "the app did not relaunch from $ROOT (see $log)"
PID=$new
for _ in $(seq 60); do find_window && break; sleep 0.5; done
[ -n "$W" ] || fail "no window titled Naru for the relaunched pid $PID"
loki tree "$W" --depth 1 -f json >/dev/null
echo "ok: relaunched the dev build (pid $PID)"

wait_for 20 "A to show after the relaunch" has_element "nav-project-$a"
no_element "nav-project-$c" || fail "C is back after the relaunch: A did not stay collapsed"
echo "ok: A is still collapsed after the restart"

click "nav-collapse-$a"
wait_for 5 "C to come back on expanding A" has_element "nav-project-$c"
echo "ok: expanding A brought C back"

# --- hide and show the nav --------------------------------------------------
click nav-toggle
wait_for 5 "nav-dashboard to go" no_element nav-dashboard
wait_for 5 "every nav-project-* row to go" no_project_rows
has_element nav-toggle || fail "the toggle went with the nav"
echo "ok: hiding removed the nav rows"
click nav-toggle
wait_for 5 "nav-dashboard to come back" has_element nav-dashboard
for id in "$a" "$b" "$c"; do
  wait_for 5 "nav-project-$id to come back" has_element "nav-project-$id"
done
echo "ok: showing brought them back"

echo "desktop-nav-custom-live: PASS"
