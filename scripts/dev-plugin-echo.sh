#!/usr/bin/env bash
# Install the echo test plugin (examples/plugin_echo_ui + the plugin_echo
# example binary) into <NARU_HOME>/plugins/echo/ for plugin UI QA (naru task
# 3024). Never the real install's home: it refuses ~/.naru and ~/.mesa.
set -euo pipefail

usage="usage: scripts/dev-plugin-echo.sh <NARU_HOME>  (e.g. ~/.naru-dev; then run naru plugin rescan and naru plugin approve echo against that home)"
if [ $# -ne 1 ]; then
  echo "$usage" >&2
  exit 2
fi
case "$1" in
  -h|--help) echo "$usage"; exit 0 ;;
esac

root="$(cd "$(dirname "$0")/.." && pwd)"
mkdir -p "$1"
home="$(cd "$1" && pwd -P)"
for real in "$HOME/.naru" "$HOME/.mesa"; do
  if [ -d "$real" ] && [ "$home" = "$(cd "$real" && pwd -P)" ]; then
    echo "dev-plugin-echo: refusing $home (the real install's home)" >&2
    exit 1
  fi
done

(cd "$root" && cargo build --quiet --example plugin_echo)
exe="$root/target/debug/examples/plugin_echo"
[ -x "$exe" ] || { echo "dev-plugin-echo: $exe missing after build" >&2; exit 1; }

dest="$home/plugins/echo"
mkdir -p "$dest"
rm -rf "${dest:?}/ui"
cp "$root/examples/plugin_echo_ui/naru-plugin.json" "$dest/naru-plugin.json"
cp -R "$root/examples/plugin_echo_ui/ui" "$dest/ui"
# Replace, never overwrite in place: a running copy would be killed otherwise.
rm -f "$dest/plugin_echo"
cp "$exe" "$dest/plugin_echo"
echo "installed echo into $dest"
echo "next: NARU_HOME=$home naru plugin rescan && NARU_HOME=$home naru plugin approve echo"
