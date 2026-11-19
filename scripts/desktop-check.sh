#!/usr/bin/env bash
# Native desktop app gate (naru task 2892, docs/desktop.md). macOS only.
#
# 1. `cargo test -p naru-desktop`: headless, against a temp NARU_DB the app
#    shows the project count `naru project list` prints and follows another
#    process's commit; plus the guard, serve-client, layout and window tests.
# 2. The dev guard on the real binary: a debug build exits non-zero, before
#    opening anything, when NARU_HOME or NARU_DB is a real data location,
#    when neither is set, and when serve is the real install's :7777.
# 3. scripts/dev-desktop.sh exports every NARU_* variable scripts/dev-env.sh
#    does, and handles --help / a stray argument without starting the app.
set -euo pipefail

cd "$(dirname "$0")/.."
if [ "$(uname)" != Darwin ]; then echo "desktop-check: skipped (macOS only)"; exit 0; fi

fail() { echo "FAIL: $*" >&2; exit 1; }

cargo build --quiet --bin naru
cargo build --quiet -p naru-desktop
APP=$PWD/target/debug/naru-desktop

echo "== headless tests"
cargo test --quiet -p naru-desktop

echo "== dev guard"
TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT
DEV=http://127.0.0.1:7771
# Every launch below runs under a throwaway HOME laid out like a real install
# (the data dir capitalised, as on some real ones), so a guard that let one
# through would open throwaway files, never the person's.
H=$TMP/home
mkdir -p "$H/.naru" "$H/.mesa" "$H/Library/Application Support/Naru" "$H/Library/Application Support/mesa" "$TMP/dev"
# refused <label> <expected text> VAR=value...: the app must exit 1 within
# 20 s (a guard that let it through would sit there with a window open).
refused() {
  local label=$1 want=$2 rc=0; shift 2
  env -u NARU_HOME -u MESA_HOME -u NARU_DB -u MESA_DB -u NARU_SERVE_URL -u MESA_SERVE_URL HOME="$H" "$@" \
    perl -e 'alarm 20; exec @ARGV' "$APP" >"$TMP/out" 2>"$TMP/err" || rc=$?
  [ "$rc" = 1 ] || fail "$label: exit $rc, want 1 ($(cat "$TMP/err"))"
  grep -q "refusing to start" "$TMP/err" || fail "$label: no refusal on stderr"
  grep -q "$want" "$TMP/err" || fail "$label: stderr lacks '$want': $(cat "$TMP/err")"
  [ ! -s "$TMP/out" ] || fail "$label: wrote to stdout"
  echo "ok: $label"
}
refused "NARU_HOME=~/.naru" "naru home" NARU_HOME="$H/.naru" NARU_DB="$TMP/dev/naru.db" NARU_SERVE_URL=$DEV
refused "MESA_HOME=~/.mesa" "naru home" MESA_HOME="$H/.mesa" NARU_DB="$TMP/dev/naru.db" NARU_SERVE_URL=$DEV
refused "NARU_DB in ~/.naru" "database" NARU_HOME="$TMP/dev" NARU_DB="$H/.naru/naru.db" NARU_SERVE_URL=$DEV
refused "NARU_DB in Application Support/naru" "database" NARU_HOME="$TMP/dev" \
  NARU_DB="$H/Library/Application Support/naru/naru.db" NARU_SERVE_URL=$DEV
refused "NARU_DB in Application Support/Naru" "database" NARU_HOME="$TMP/dev" \
  NARU_DB="$H/Library/Application Support/Naru/naru.db" NARU_SERVE_URL=$DEV
refused "MESA_DB in Application Support/mesa" "database" NARU_HOME="$TMP/dev" \
  MESA_DB="$H/Library/Application Support/mesa/mesa.db" NARU_SERVE_URL=$DEV
refused "nothing set" "real data location" NARU_SERVE_URL=$DEV
refused "only NARU_DB set" "naru home" NARU_DB="$TMP/dev/naru.db" NARU_SERVE_URL=$DEV
refused "serve :7777" "real install's serve" NARU_HOME="$TMP/dev" NARU_DB="$TMP/dev/naru.db" NARU_SERVE_URL=http://127.0.0.1:7777
refused "no serve URL" "real install's serve" NARU_HOME="$TMP/dev" NARU_DB="$TMP/dev/naru.db"
found=$(find "$TMP" -name '*.db*' -print -quit)
[ -z "$found" ] || fail "a refused launch created $found"

echo "== dev-desktop.sh"
exports() { sed -n 's/^export \(NARU_[A-Z_]*\)=.*/\1/p' "$1" | sort; }
missing=$(comm -23 <(exports scripts/dev-env.sh) <(exports scripts/dev-desktop.sh))
[ -z "$missing" ] || fail "dev-desktop.sh does not export: $missing"
exports scripts/dev-desktop.sh | grep -qx NARU_SERVE_URL || fail "dev-desktop.sh does not export NARU_SERVE_URL"
scripts/dev-desktop.sh --help | grep -q '^usage:' || fail "--help prints no usage"
rc=0; scripts/dev-desktop.sh stray >/dev/null 2>&1 || rc=$?
[ "$rc" = 2 ] || fail "a stray argument exits $rc, want 2"
rc=0; NARU_DEV_PORT=7777 NARU_DEV_DIR="$TMP/dev" scripts/dev-desktop.sh >/dev/null 2>&1 || rc=$?
[ "$rc" = 1 ] || fail "NARU_DEV_PORT=7777 exits $rc, want 1"
rc=0; NARU_DEV_PORT=07777 NARU_DEV_DIR="$TMP/dev" scripts/dev-desktop.sh >/dev/null 2>&1 || rc=$?
[ "$rc" = 1 ] || fail "NARU_DEV_PORT=07777 exits $rc, want 1"
echo "ok: exports, usage, port 7777"

echo "desktop-check: PASS"
