#!/usr/bin/env bash
# Package the native desktop app (crates/naru-desktop) as an openable Mac app
# (naru task 2976, docs/desktop.md "Mac app").
#
#   scripts/desktop-app.sh                  # build target/release/Naru Desktop.app
#   scripts/desktop-app.sh --install [DIR]  # build it, then install DIR/Naru Desktop.app (default /Applications)
#
# A release build: it is the real app and opens the real install (~/.naru, the
# default db, serve :7777) unless NARU_* variables say otherwise. It installs
# beside Naru.app and never touches it. Info.plist (crates/naru-desktop/bundle/
# Info.plist.in) bakes in a PATH, since an app opened from Finder or the Dock
# gets only /usr/bin:/bin:/usr/sbin:/sbin: the building user's login-shell PATH
# plus fixed fallback dirs, as scripts/launchd.sh does for serve. Rebuild after
# a PATH change. The signature is ad-hoc with its requirement pinned to the
# bundle id (com.naru.desktop), so microphone grants survive a rebuild.
# Install is copy-beside then rename, never a copy over the installed bundle.
set -euo pipefail

shopt -u patsub_replacement 2>/dev/null || true  # a literal & in a substituted value

usage="usage: scripts/desktop-app.sh [--install [DIR]]"
install=0
dest_dir=/Applications
case "${1:-}" in
  '') ;;
  --install)
    install=1
    [ $# -ge 2 ] && dest_dir="$2"
    [ $# -le 2 ] || { echo "$usage" >&2; exit 2; }
    ;;
  -h|--help) echo "$usage"; exit 0 ;;
  *) echo "desktop-app: unknown argument: $1" >&2; echo "$usage" >&2; exit 2 ;;
esac
[ "$(uname -s)" = Darwin ] || { echo "desktop-app: macOS only" >&2; exit 2; }
case "$dest_dir" in /*) ;; *) dest_dir="$PWD/$dest_dir" ;; esac

cd "$(dirname "$0")/.."
name="Naru Desktop.app"
app="target/release/$name"
lsregister=/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister

xml() { printf '%s' "$1" | sed -e 's/&/\&amp;/g' -e 's/</\&lt;/g' -e 's/>/\&gt;/g'; }

cargo build --release -p naru-desktop

# PATH: the login-shell PATH (absolute entries only), then the fallback dirs,
# first occurrence wins.
shell_path="$("${SHELL:-/bin/sh}" -ilc 'printf "\n__NARU_PATH__=%s\n" "$PATH"' </dev/null 2>/dev/null | sed -n 's/^__NARU_PATH__=//p' | tail -n 1)" || shell_path=""
dirs=()
IFS=: read -r -a dirs <<<"$shell_path" || true
path="" sep=""
for dir in ${dirs[@]+"${dirs[@]}"} "$HOME/.local/bin" /opt/homebrew/bin /usr/local/bin /usr/bin /bin /usr/sbin /sbin; do
  case "$dir" in /*) ;; *) continue ;; esac
  case ":$path:" in *":$dir:"*) continue ;; esac
  path="$path$sep$dir"; sep=:
done
version="$(sed -n 's/^version = "\(.*\)"$/\1/p' crates/naru-desktop/Cargo.toml | head -n 1)"

rm -rf "${app:?}"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp target/release/naru-desktop "$app/Contents/MacOS/naru-desktop"
# Debug-map stabs embed absolute build paths; drop them from the shipped binary.
strip -S "$app/Contents/MacOS/naru-desktop"
plist="$(cat crates/naru-desktop/bundle/Info.plist.in)"
plist="${plist//__VERSION__/$(xml "$version")}"
plist="${plist//__PATH__/$(xml "$path")}"
printf '%s\n' "$plist" >"$app/Contents/Info.plist"
plutil -lint -s "$app/Contents/Info.plist"
cp crates/naru-desktop/bundle/AppIcon.icns "$app/Contents/Resources/AppIcon.icns"
codesign --force --sign - -r='designated => identifier "com.naru.desktop"' "$app"
# LaunchServices caches Info.plist (LSEnvironment included) per bundle path.
"$lsregister" -f "$app"
echo "ok: built $app"

[ "$install" = 1 ] || exit 0
mkdir -p "$dest_dir"
dest="$dest_dir/$name"
rm -rf "${dest:?}.new"
ditto "$app" "$dest.new"
rm -rf "${dest:?}"
mv "$dest.new" "$dest"
"$lsregister" -f "$dest"
# Leave only the installed copy registered for com.naru.desktop.
"$lsregister" -u "$app"
echo "ok: installed $dest"
