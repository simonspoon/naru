#!/usr/bin/env bash
# Live check of the native desktop app's top bar (naru task 2981,
# docs/desktop.md "Header"). macOS only, needs loki and a display. Expects
# the app already running via scripts/dev-desktop.sh (the dev env).
#
# Asserts the header's parts are on screen (version, project switcher, the
# layout bar with its three built-ins, `⋯`, Inbox, Go to, the live primary),
# that the version label is the dev serve's version, that the Inbox badge
# shows the dev db's unread count (or is absent at 0), that the 7d usage chip
# is serve's /api/cc/usage read (skipped when serve has none), that choosing Review
# and then Talk moves the `on` layout, and that the project switcher opens
# its menu with the "Search all" row. Writes a screenshot of the window to
# $NARU_DESKTOP_SHOT when set. Exits 1 on a mismatch.
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-header-live: skipped (macOS only)"; exit 0; fi
fail() { echo "FAIL: $*" >&2; exit 1; }

. "$(dirname "$0")/desktop-live-lib.sh"
PID=$(desktop_pid) || fail "naru-desktop is not running from $ROOT (scripts/dev-desktop.sh); or set NARU_DESKTOP_PID"
desktop_place "$PID"
W=$(loki windows --title Naru --pid "$PID" -f json | jq -r '.[0].window_id // empty')
[ -n "$W" ] || fail "no window titled Naru for pid $PID"

loki tree "$W" --depth 1 -f json >/dev/null   # the throwaway query
sleep 1

title() { loki find "$W" --id "$1" -f json | jq -r '.[0].title // empty'; }
has() { [ "$(loki find "$W" --id "$1" -f json | jq length)" -gt 0 ]; }
wait_for() { # wait_for <what> <command...>
  local what=$1; shift
  for _ in $(seq 1 20); do "$@" && return 0; sleep 0.5; done
  fail "$what"
}

for id in shell-brand shell-version project-switcher layout-talk layout-review layout-build \
  layout-add layout-menu panels-menu header-inbox shell-hint header-live-primary; do
  has "$id" || fail "no $id in the header"
done
echo "ok: every header part is present"

want="v$(curl -fsS "http://127.0.0.1:$PORT/api/version" | jq -r .version)"
got=$(title shell-version)
[ "$got" = "$want" ] || fail "shell-version is '$got', want '$want'"
echo "ok: version $got"

unread=$(NARU_HOME="$DEV" NARU_DB="$DEV/naru.db" naru inbox list |
  jq '[.[] | select(.read_at == null and .archived_at == null)] | length')
if [ "$unread" -gt 0 ]; then
  wait_for "header-inbox-badge is not $unread" sh -c "[ \"\$(loki find $W --id header-inbox-badge -f json | jq -r '.[0].title // empty')\" = $unread ]"
else
  has header-inbox-badge && fail "an inbox badge with 0 unread"
fi
echo "ok: inbox badge = $unread"

# The usage chips are serve's /api/cc/usage read (rounded like the web's
# toFixed(0)); the app's first read lands within a few seconds of starting.
week=$(curl -fsS "http://127.0.0.1:$PORT/api/cc/usage" | jq -r '.seven_day.utilization // empty | if . > 100 then 100 elif . < 0 then 0 else . end' || true)
if [ -n "$week" ]; then
  want="7d $(printf '%.0f' "$week")%"
  wait_for "header-usage-7d is not '$want'" sh -c "[ \"\$(loki find $W --id header-usage-7d -f json | jq -r '.[0].title // empty')\" = '$want' ]"
  echo "ok: usage chip $want"
else
  echo "skip: serve has no 7-day usage window to compare"
fi

is_on() { [ "$(title "layout-$1")" = "$2 (on)" ]; }
loki click-element "$W" --id layout-review >/dev/null
wait_for "Review did not become the active layout" is_on review Review
is_on talk Talk && fail "Talk still on after choosing Review"
loki click-element "$W" --id layout-talk >/dev/null
wait_for "Talk did not become the active layout" is_on talk Talk
echo "ok: Review then Talk selected"

loki click-element "$W" --id project-switcher >/dev/null
wait_for "the switcher menu did not open" has project-switcher-search
echo "ok: switcher menu open"
if [ -n "${NARU_DESKTOP_SHOT:-}" ]; then
  loki screenshot --window "$W" -o "$NARU_DESKTOP_SHOT" >/dev/null
  echo "shot: $NARU_DESKTOP_SHOT"
fi
loki key escape --pid "$PID" >/dev/null
wait_for "Escape did not close the switcher" sh -c "! loki find $W --id project-switcher-search -f json | jq -e 'length > 0' >/dev/null"
echo "desktop-header-live: PASS"
