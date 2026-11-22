#!/usr/bin/env bash
# Live check of the native desktop app's CC Dashboard and session detail (naru
# task 2897, docs/desktop.md). macOS only, needs loki, jq, sqlite3 and a
# display. Runs in parallel with other worktrees' runs: own
# NARU_DEV_DIR/NARU_DEV_PORT, input serialized by desktop-live-lib.sh.
#
# The acceptance: the overview's totals equal `naru cc summary` JSON for the
# same window. Telemetry grows by the minute (every running Claude Code session
# adds lines), so the check launches its OWN app instance on a frozen copy of
# the dev db with an empty transcript tree (NARU_CC_PROJECTS_DIR): the sync the
# app and the CLI both run first then ingests nothing, and both read the same
# rows. For each window it clicks `cc-window-<w>`, waits for `cc-generated` to
# name it, and compares every `cc-kpi-*` label with the CLI's overview. Then it
# opens the Sessions tab, a session, its Timeline, and goes Back. The usage
# card's weekly bar must equal serve's /api/cc/usage.
# Builds the debug app first (cargo build -p naru-desktop). Removes everything
# it made on exit.
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-cc-live: skipped (macOS only)"; exit 0; fi
fail() { echo "FAIL: $*" >&2; exit 1; }

root="$(cd "$(dirname "$0")/.." && pwd)"
. "$(dirname "$0")/desktop-live-lib.sh"
[ -f "$DEV/naru.db" ] || fail "no dev db at $DEV/naru.db (scripts/dev-env.sh)"

T=$(mktemp -d "${TMPDIR:-/tmp}/desktop-cc-live.XXXXXX")
APP=""
cleanup() {
  [ -n "$APP" ] && kill "$APP" 2>/dev/null
  rm -rf "${T:?}"
  true
}
trap cleanup EXIT

mkdir -p "$T/home" "$T/tree"
sqlite3 "$DEV/naru.db" ".backup '$T/home/naru.db'"
export NARU_HOME="$T/home" NARU_DB="$T/home/naru.db" NARU_CC_PROJECTS_DIR="$T/tree"
export NARU_KB_DIR="$T/home/kb" NARU_CONFIG_FILE="$T/home/config.json" NARU_HOOKS_FILE="$T/home/hooks.json"
export NARU_SERVE_URL="http://127.0.0.1:$PORT"

(cd "$root" && cargo build --quiet -p naru-desktop)
"$root/target/debug/naru-desktop" >"$T/app.log" 2>&1 &
APP=$!
W=""
for _ in $(seq 1 40); do
  W=$(loki windows --title Naru --pid "$APP" -f json 2>/dev/null | jq -r '.[0].window_id // empty')
  [ -n "$W" ] && break
  sleep 0.5
done
[ -n "$W" ] || fail "no window titled Naru for pid $APP (log: $(tail -3 "$T/app.log"))"
desktop_place "$APP"
loki tree "$W" --depth 1 -f json >/dev/null   # the throwaway query
sleep 1

# click <ax id>: waits up to 5 s for the element, then clicks it.
click() {
  for _ in 1 2 3 4 5 6 7 8 9 10; do
    if [ -n "$(loki find "$W" --id "$1" -f json | jq -r '.[0].identifier // empty')" ]; then
      loki click-element "$W" --id "$1" >/dev/null && return 0
    fi
    sleep 0.5
  done
  fail "no element $1"
}
# label <ax id>: the element's title (its aria label).
label() { loki find "$W" --id "$1" -f json | jq -r '.[0].title // empty'; }

# A first launch ever opens the dashboard.
[ "$(label screen-title)" = "Dashboard" ] || fail "first launch opened '$(label screen-title)', not the dashboard"
echo "ok: first launch opens the dashboard"

# The Subscription Limits card is serve's cached /api/cc/usage, as the web's
# (task 2998; a direct read of its own was answered 429): no error, and the
# weekly bar's percentage is serve's (rounded like the web's toFixed(0)).
week=$(curl -fsS "http://127.0.0.1:$PORT/api/cc/usage" | jq -r '.seven_day.utilization // empty | if . > 100 then 100 elif . < 0 then 0 else . end' || true)
if [ -n "$week" ]; then
  want="$(printf '%.0f' "$week")%"
  have=""
  for _ in $(seq 1 20); do
    have=$(label cc-usage-7d)
    [ "$have" = "$want" ] && break
    sleep 0.5
  done
  [ "$have" = "$want" ] || fail "cc-usage-7d reads '$have', serve's /api/cc/usage says '$want' (error: '$(label cc-usage-error)')"
  echo "ok: usage card weekly $want, as serve's read"
else
  echo "skip: serve has no 7-day usage window to compare"
fi

for w in 30d 7d all; do
  click "cc-window-$w"
  got=""
  for _ in $(seq 1 120); do   # a cold collect over `all` can take a while
    got=$(label cc-generated)
    case "$got" in "$w "*|"$w") break ;; esac
    sleep 0.5
  done
  case "$got" in "$w "*|"$w") ;; *) fail "cc-generated reads '$got' 60 s after choosing $w" ;; esac
  cli=$(naru cc summary --window "$w")
  check() { # check <kpi> <jq expression over .overview>
    want=$(jq -r ".overview | $2" <<<"$cli")
    have=$(label "cc-kpi-$1")
    [ "$have" = "$want" ] || fail "$w: cc-kpi-$1 reads '$have', naru cc summary says '$want'"
  }
  check sessions '.sessions'
  check messages '.messages'
  check tokens '.total_tokens'
  want=$(printf '%.2f' "$(jq -r '.overview.est_cost_usd' <<<"$cli")")
  [ "$(label cc-kpi-cost)" = "$want" ] || fail "$w: cc-kpi-cost reads '$(label cc-kpi-cost)', naru cc summary says '$want'"
  echo "ok: $w overview equals naru cc summary (sessions $(label cc-kpi-sessions), tokens $(label cc-kpi-tokens), cost $(label cc-kpi-cost))"
done

# The scorecard's since / until (exclusive) inputs (task 2969): typed on the real
# window, the table reloads bounded, its rows being exactly those of
# `naru cc scorecard --since --until` on the same db.
# reveal <ax id>: wheel-scrolls the page until the element sits inside the
# window (the scorecard is below the Skills / Agents tables).
reveal() {
  local wx wy ww wh y h
  read -r wx wy ww wh <<<"$(loki windows --title Naru --pid "$APP" -f json | jq -r '.[0].frame | "\(.x | floor) \(.y | floor) \(.width | floor) \(.height | floor)"')"
  for _ in $(seq 30); do
    read -r y h <<<"$(loki find "$W" --id "$1" -f json | jq -r '.[0].frame | "\(.y | floor) \(.height | floor)"')"
    if [ "$y" -ge $((wy + 150)) ] && [ $((y + h)) -le $((wy + wh - 80)) ]; then return 0; fi
    loki wheel --window "$W" $((wx + ww / 2)) $((wy + wh / 2)) "0,400" >/dev/null
    sleep 0.25
  done
  fail "could not scroll $1 into view"
}
click cc-tab-skills-agents
all_rows=$(naru cc scorecard)
since=$(jq -r '[.rows[].first_run[:10]] | sort | .[length/2|floor]' <<<"$all_rows")
until=$(jq -r '[.rows[].last_run[:10]] | sort | .[(length*3/4)|floor]' <<<"$all_rows")
[ -n "$since" ] && [ "$since" != null ] || fail "the dev db's scorecard has no rows to bound"
rid() { jq -r '.rows[] | "cc-score-\(.agent)-\(.model)"' <<<"$1" | sort -u; }
want_rows=$(rid "$(naru cc scorecard --since "$since" --until "$until")")
all_ids=$(rid "$all_rows")
[ "$want_rows" != "$all_ids" ] || fail "--since $since --until $until bounds nothing in the dev db; the check would be vacuous"
# shown: the scorecard row ids on screen (one tree read, not one per row).
shown() {
  loki find "$W" --label cc-score- -f json |
    jq -r '.[].identifier // empty | select(startswith("cc-score-") and . != "cc-score-since" and . != "cc-score-until")' |
    sort -u || true
}
ok=""
for _ in $(seq 1 20); do
  [ "$(shown)" = "$all_ids" ] && ok=1 && break
  sleep 0.5
done
[ -n "$ok" ] || fail "unbounded scorecard shows '$(shown | tr '\n' ' ')', naru cc scorecard has '$(echo $all_ids)'"
reveal cc-score-since
click cc-score-since
loki type --window "$W" "$since" >/dev/null
click cc-score-until
loki type --window "$W" "$until" >/dev/null
ok=""
for _ in $(seq 1 60); do
  [ "$(shown)" = "$want_rows" ] && ok=1 && break
  sleep 0.5
done
if [ -z "$ok" ]; then
  loki screenshot --window "$W" -o "${CC_SHOT:-$T/fail.png}" >/dev/null 2>&1 || true
  fail "scorecard rows after since=$since until=$until differ from naru cc scorecard (want $(echo "$want_rows" | wc -l | tr -d ' ') rows, screen has $(shown | wc -l | tr -d ' '))"
fi
echo "ok: since $since / until $until bound the scorecard to $(echo "$want_rows" | wc -l | tr -d ' ') of $(echo "$all_ids" | wc -l | tr -d ' ') rows, as naru cc scorecard does"
# CC_SHOT_FILTERS=<png>: also keep a screenshot of the bounded scorecard.
[ -z "${CC_SHOT_FILTERS:-}" ] || loki screenshot --window "$W" -o "$CC_SHOT_FILTERS" >/dev/null
# A bad date is core's validation error on the scorecard alone.
click cc-score-until
loki key --window "$W" cmd+a >/dev/null
loki type --window "$W" "2026-13-45" >/dev/null
for _ in $(seq 1 20); do
  [ -n "$(loki find "$W" --id cc-scorecard-error -f json | jq -r '.[0].identifier // empty')" ] && break
  sleep 0.5
done
msg=$(label cc-scorecard-error)
case "$msg" in *"--until must be YYYY-MM-DD"*) echo "ok: a bad date reads '$msg'" ;; *) fail "bad until shows '$msg'" ;; esac

# Back to the top: the rows below are clicked where they sit.
read -r wx wy ww wh <<<"$(loki windows --title Naru --pid "$APP" -f json | jq -r '.[0].frame | "\(.x | floor) \(.y | floor) \(.width | floor) \(.height | floor)"')"
loki wheel --window "$W" $((wx + ww / 2)) $((wy + wh / 2)) "0,-6000" >/dev/null
sleep 0.5
click cc-tab-sessions
sid=$(naru cc sessions --window all --limit 1 | jq -r '.[0].session_id')
click "cc-session-$sid"
click cc-session-title
echo "ok: session $sid opens: $(label cc-session-title)"
want=$(naru cc session "$sid" | jq -r '.total_tokens')
[ "$(label cc-session-kpi-tokens)" = "$want" ] || fail "cc-session-kpi-tokens reads '$(label cc-session-kpi-tokens)', naru cc session says '$want'"
echo "ok: session tokens equal naru cc session ($want)"
click cc-session-view-timeline
click cc-timeline-row-0
echo "ok: the timeline shows rows ($(label cc-timeline-row-0))"
click cc-session-back
click cc-tab-overview
echo "desktop-cc-live: PASS"
