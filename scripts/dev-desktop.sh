#!/usr/bin/env bash
# Run the native desktop app (crates/naru-desktop, a debug build) on the dev
# environment: every piece of state under ~/.naru-dev and serve on :7771, the
# same NARU_* variables scripts/dev-env.sh gives the dev `naru serve` (naru
# task 2892). Never the real install: a debug build of the app refuses to
# start on the real data or against :7777 by itself (docs/dev-env.md).
set -euo pipefail

usage="usage: scripts/dev-desktop.sh  (takes no arguments; NARU_DEV_DIR and NARU_DEV_PORT override ~/.naru-dev and 7771; builds and runs naru-desktop in the foreground)"
if [ $# -gt 0 ]; then
  case "$1" in
    -h|--help) echo "$usage"; exit 0 ;;
    *) echo "dev-desktop: unknown argument: $1" >&2; echo "$usage" >&2; exit 2 ;;
  esac
fi

root="$(cd "$(dirname "$0")/.." && pwd)"
dev="${NARU_DEV_DIR:-$HOME/.naru-dev}"
port="${NARU_DEV_PORT:-7771}"

case "$port" in
  ''|*[!0-9]*) echo "dev-desktop: NARU_DEV_PORT must be a number: $port" >&2; exit 1 ;;
esac
if [ "$((10#$port))" = 7777 ]; then
  echo "dev-desktop: refusing port 7777 (the real install's)" >&2
  exit 1
fi

mkdir -p "$dev"
export NARU_HOME="$dev"
export NARU_DB="$dev/naru.db"
export NARU_CONFIG_FILE="$dev/config.json"
export NARU_KB_DIR="$dev/kb"
export NARU_HOOKS_FILE="$dev/hooks.json"
export NARU_ATTACHMENTS_DIR="$dev/attachments"
export NARU_AUDIO_URL="${NARU_AUDIO_URL:-http://127.0.0.1:7871}"
export NARU_SERVE_URL="http://127.0.0.1:$port"
# In-app simulated input for the live tests (task 3003, docs/desktop.md).
export NARU_DESKTOP_INPUT_SOCKET="${NARU_DESKTOP_INPUT_SOCKET:-$dev/desktop-input.sock}"

cd "$root"
exec cargo run --quiet -p naru-desktop
