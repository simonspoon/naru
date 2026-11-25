#!/usr/bin/env bash
# Live check of the native desktop app's project Dashboard tab
# (projects/<id>/dashboard, naru task 2913, docs/desktop.md). macOS only,
# needs loki, jq, curl, python3 and a display. Runs in parallel with other
# worktrees' runs: own NARU_DEV_DIR/NARU_DEV_PORT, input serialized by
# desktop-live-lib.sh.
#
# The acceptance: the tab's totals equal what serve's project-scoped dashboard
# (the plugin rpc `cc.project_dashboard`, `cc::collect_for_project`) answers for the same
# window. The check runs everything on a throwaway home: a synthetic
# transcript tree (NARU_CC_PROJECTS_DIR) with two sessions under project
# Alpha's folder and one under Beta's, its OWN debug app and its OWN debug
# `naru serve` on a free port (never the real install, nor the dev env's). For
# 7d and all it clicks `cc-window-<w>`, waits for `cc-generated` to name it and
# compares every `cc-kpi-*` label with serve's overview; it asserts the scoped
# count (2) is under `naru cc summary`'s (3), that Alpha's session rows are
# listed and Beta's is not, and that the page has no tabs and no live card.
# Builds the debug app and CLI first. Removes everything it made on exit.
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-project-dashboard-live: skipped (macOS only)"; exit 0; fi
fail() { echo "FAIL: $*" >&2; exit 1; }
. "$(dirname "$0")/desktop-live-lib.sh"

root="$(cd "$(dirname "$0")/.." && pwd)"
T=$(mktemp -d "${TMPDIR:-/tmp}/desktop-project-dashboard-live.XXXXXX")
T=$(cd "$T" && pwd -P)
APP=""
SRV=""
cleanup() {
  [ -n "$APP" ] && kill "$APP" 2>/dev/null
  [ -n "$SRV" ] && kill "$SRV" 2>/dev/null
  rm -rf "${T:?}"
  true
}
trap cleanup EXIT

PORT="${NARU_PROJECT_DASHBOARD_PORT:-7796}"
if lsof -nP -iTCP:"$PORT" -sTCP:LISTEN >/dev/null 2>&1; then
  fail "port $PORT is taken (set NARU_PROJECT_DASHBOARD_PORT)"
fi
[ "$PORT" != 7777 ] || fail "refusing port 7777 (the real install's)"

mkdir -p "$T/home" "$T/tree" "$T/alpha" "$T/beta"
export NARU_HOME="$T/home" NARU_DB="$T/home/naru.db" NARU_CC_PROJECTS_DIR="$T/tree"
export NARU_KB_DIR="$T/home/kb" NARU_CONFIG_FILE="$T/home/config.json" NARU_HOOKS_FILE="$T/home/hooks.json"
export NARU_CC_LEDGER="$T/home/headless.jsonl" NARU_CC_TOKEN=test NARU_CC_USAGE_URL="http://127.0.0.1:9/"
export NARU_SERVE_URL="http://127.0.0.1:$PORT"

(cd "$root" && cargo build --quiet --bin naru && cargo build --quiet -p naru-desktop)
naru() { "$root/target/debug/naru" "$@"; }

alpha=$(naru project create "pdash alpha $$" --no-git --path "$T/alpha" | jq -r '.id')
beta=$(naru project create "pdash beta $$" --no-git --path "$T/beta" | jq -r '.id')
apath=$(naru project show "$alpha" | jq -r '.local_path')
bpath=$(naru project show "$beta" | jq -r '.local_path')

# Three sessions from an hour ago: a1, a2 under Alpha's folder, b1 under Beta's.
python3 - "$T/tree" "$apath" "$bpath" <<'EOF'
import json, os, sys, datetime
tree, apath, bpath = sys.argv[1:4]
base = datetime.datetime.now(datetime.timezone.utc) - datetime.timedelta(hours=1)
def ts(m): return (base + datetime.timedelta(minutes=m)).strftime("%Y-%m-%dT%H:%M:%S.000Z")
def session(sid, cwd, start, turns):
    d = os.path.join(tree, cwd.replace("/", "-"))
    os.makedirs(d, exist_ok=True)
    lines = [{"type": "user", "uuid": f"{sid}-u", "sessionId": sid, "timestamp": ts(start), "cwd": cwd,
              "origin": {"type": "human"}, "message": {"role": "user", "content": [{"type": "text", "text": "please"}]}}]
    for n, (i, o) in enumerate(turns, 1):
        lines.append({"type": "assistant", "uuid": f"{sid}-{n}", "sessionId": sid, "timestamp": ts(start + n), "cwd": cwd,
                      "message": {"model": "claude-opus-4-8", "content": [{"type": "text", "text": "hello"}],
                                  "usage": {"input_tokens": i, "output_tokens": o, "cache_read_input_tokens": 100 * n,
                                            "cache_creation_input_tokens": 10}}})
    with open(os.path.join(d, sid + ".jsonl"), "w") as f:
        f.write("\n".join(json.dumps(l) for l in lines) + "\n")
session("pdash-a1", apath, 0, [(1000, 500), (2000, 700)])
session("pdash-a2", apath, 10, [(30, 40)])
session("pdash-b1", bpath, 20, [(5000, 9000)])
EOF

# The binary itself, not the `naru` function: `kill $SRV` must reach serve.
"$root/target/debug/naru" serve --port "$PORT" >"$T/serve.log" 2>&1 &
SRV=$!
for _ in $(seq 1 60); do
  curl -fsS "$NARU_SERVE_URL/api/projects" >/dev/null 2>&1 && break
  sleep 0.5
done
curl -fsS "$NARU_SERVE_URL/api/projects" >/dev/null || fail "throwaway serve did not answer (log: $(tail -3 "$T/serve.log"))"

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

has_element() { [ -n "$(loki find "$W" --id "$1" -f json | jq -r '.[0].identifier // empty')" ]; }
click() {
  for _ in 1 2 3 4 5 6 7 8 9 10; do
    if has_element "$1"; then
      loki click-element "$W" --id "$1" >/dev/null && return 0
    fi
    sleep 0.5
  done
  fail "no element $1"
}
label() { loki find "$W" --id "$1" -f json | jq -r '.[0].title // empty'; }

click "nav-project-$alpha"
click project-tab-dashboard
[ "$(label project-tab-dashboard)" = "Dashboard (selected)" ] || fail "project-tab-dashboard reads '$(label project-tab-dashboard)'"
for id in cc-tab-overview cc-tab-sessions cc-live-15 cc-live-60; do
  has_element "$id" && fail "$id is on the project dashboard (account-wide)"
done
echo "ok: the Dashboard tab opens, with no tabs and no live card"

for w in 7d all; do
  click "cc-window-$w"
  got=""
  for _ in $(seq 1 60); do
    got=$(label cc-generated)
    case "$got" in "$w "*) break ;; esac
    sleep 0.5
  done
  case "$got" in "$w "*) ;; *) fail "cc-generated reads '$got' 30 s after choosing $w" ;; esac
  # The project dashboard is served by the bundled cc-dashboard plugin (naru
  # task 3025): the same payload through its rpc route. The home is a throwaway
  # one, so the plugin host is on; it is given a moment to reach `running`.
  api=""
  for _ in $(seq 1 60); do
    api=$(curl -fsS -H 'Content-Type: application/json' \
      -d "{\"method\":\"cc.project_dashboard\",\"params\":{\"project\":$alpha,\"window\":\"$w\"},\"surface\":\"page\"}" \
      "$NARU_SERVE_URL/api/plugins/cc-dashboard/rpc" | jq -c .result) && [ -n "$api" ] && [ "$api" != null ] && break
    sleep 0.5
  done
  [ -n "$api" ] && [ "$api" != null ] || fail "the cc-dashboard plugin's cc.project_dashboard gave nothing"
  check() { # check <kpi> <jq expression over .overview>
    want=$(jq -r ".overview | $2" <<<"$api")
    have=$(label "cc-kpi-$1")
    [ "$have" = "$want" ] || fail "$w: cc-kpi-$1 reads '$have', serve says '$want'"
  }
  check sessions '.sessions'
  check messages '.messages'
  check tokens '.total_tokens'
  want=$(printf '%.2f' "$(jq -r '.overview.est_cost_usd' <<<"$api")")
  [ "$(label cc-kpi-cost)" = "$want" ] || fail "$w: cc-kpi-cost reads '$(label cc-kpi-cost)', serve says '$want'"
  echo "ok: $w overview equals serve's project dashboard (sessions $(label cc-kpi-sessions), tokens $(label cc-kpi-tokens), cost $(label cc-kpi-cost))"
done

[ "$(label cc-kpi-sessions)" = 2 ] || fail "the scoped dashboard counts $(label cc-kpi-sessions) sessions, want 2"
all=$(naru cc summary --window all | jq -r '.overview.sessions')
[ "$all" = 3 ] || fail "naru cc summary counts $all sessions, want 3"
echo "ok: scoped to the project (2 of the 3 sessions naru cc summary counts)"

has_element cc-session-pdash-a1 || fail "no row for Alpha's session pdash-a1"
has_element cc-session-pdash-a2 || fail "no row for Alpha's session pdash-a2"
has_element cc-session-pdash-b1 && fail "Beta's session is listed on Alpha's dashboard"
echo "ok: the sessions listed inline are Alpha's"

echo "desktop-project-dashboard-live: PASS"
