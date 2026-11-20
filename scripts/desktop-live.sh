#!/usr/bin/env bash
# Live check of the native desktop app's shell (naru task 2893,
# docs/desktop.md). macOS only, needs loki and a display. Expects the app
# already running via scripts/dev-desktop.sh (the dev env, ~/.naru-dev). Runs
# in parallel with other worktrees' runs: own NARU_DEV_DIR/NARU_DEV_PORT,
# input serialized by desktop-live-lib.sh.
#
# After one throwaway `loki tree` (GPUI builds its accessibility tree only
# after the first query) it asserts the number of `nav-project-*` ids equals
# the length of `naru project list` on the dev db, clicks one project row and
# asserts `screen-title` shows that project's name. Exits 1 on a mismatch.
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-live: skipped (macOS only)"; exit 0; fi
fail() { echo "FAIL: $*" >&2; exit 1; }

. "$(dirname "$0")/desktop-live-lib.sh"
# The app's window: another app (the web UI's PWA) may also be titled "Naru",
# so take the one owned by the running debug binary.
PID=$(desktop_pid) || fail "naru-desktop is not running from $ROOT (scripts/dev-desktop.sh); or set NARU_DESKTOP_PID"
desktop_place "$PID"
W=$(loki windows --title Naru --pid "$PID" -f json | jq -r '.[0].window_id // empty')
[ -n "$W" ] || fail "no window titled Naru for pid $PID"

loki tree "$W" --depth 1 -f json >/dev/null   # the throwaway query
sleep 1

list() { NARU_HOME="$DEV" NARU_DB="$DEV/naru.db" naru project list; }
want=$(list | jq length)
rows() { loki find "$W" --label nav-project- -f json | jq -c '[.[] | select(.identifier | startswith("nav-project-"))]'; }
got=$(rows | jq length)
[ "$got" = "$want" ] || fail "$got nav-project-* ids, naru project list has $want"
echo "ok: $got nav-project-* rows"
[ "$want" -gt 0 ] || { echo "desktop-live: PASS (no project to click)"; exit 0; }

# The heading must be reachable and change with a click: open the dashboard
# first, so the project assertion below cannot pass on what was already there.
heading() { loki find "$W" --id screen-title -f json | jq -r '.[0].title // empty'; }
loki click-element "$W" --id nav-dashboard >/dev/null
for _ in 1 2 3 4 5 6 7 8 9 10; do [ "$(heading)" = Dashboard ] && break; sleep 0.5; done
[ "$(heading)" = Dashboard ] || fail "screen-title is '$(heading)' after clicking nav-dashboard, want 'Dashboard'"
echo "ok: screen-title shows 'Dashboard'"

id=$(list | jq -r '.[-1].id')
name=$(list | jq -r '.[-1].name')
loki click-element "$W" --id "nav-project-$id" >/dev/null
title=""
for _ in 1 2 3 4 5 6 7 8 9 10; do
  title=$(heading)
  [ "$title" = "$name" ] && break
  sleep 0.5
done
[ "$title" = "$name" ] || fail "screen-title is '$title' after clicking nav-project-$id, want '$name'"
echo "ok: screen-title shows '$name'"
echo "desktop-live: PASS"
