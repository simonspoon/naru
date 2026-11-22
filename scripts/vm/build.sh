#!/usr/bin/env bash
# Build the Naru server and Naru Desktop from one commit for the test VMs
# (naru task 3005, docs/vm.md): a detached git worktree of the commit outside
# the repo, its target/ warmed from the main checkout's, the frontend built,
# `naru` (release, frontend embedded) and `Naru Desktop.app` packaged. The
# result lands in $NARU_VM_DIR/builds/<sha> and is reused on the next call for
# the same commit. Prints the build dir on the last line of stdout.
set -euo pipefail

usage="usage: scripts/vm/build.sh [commit]  (default HEAD; NARU_VM_DIR overrides ~/.naru-vm)"
case "${1:-}" in -h|--help) echo "$usage"; exit 0 ;; esac
[ $# -le 1 ] || { echo "$usage" >&2; exit 2; }

here="$(cd "$(dirname "$0")" && pwd)"
# shellcheck source=lib.sh
. "$here/lib.sh"
repo="$(cd "$here/../.." && pwd)"
sha="$(git -C "$repo" rev-parse --verify "${1:-HEAD}^{commit}")" || die "unknown commit: ${1:-HEAD}"
out="$vm_dir/builds/$sha"
if [ -x "$out/naru" ] && [ -d "$out/Naru Desktop.app" ]; then
  echo "vm: build of $sha already in $out" >&2
  echo "$out"; exit 0
fi

src="$vm_dir/src/$sha"
app_src="$src/target/release/Naru Desktop.app"
lock="$vm_dir/builds/$sha.lock"
mkdir -p "$vm_dir/src" "$vm_dir/builds"
# One builder per commit: a second waits for the first, then takes its result.
for _ in $(seq 1800); do
  mkdir "$lock" 2>/dev/null && break
  kill -0 "$(cat "$lock/pid" 2>/dev/null || echo 0)" 2>/dev/null || { rm -rf "${lock:?}"; continue; }
  sleep 1
done
[ -d "$lock" ] && echo $$ >"$lock/pid" || die "could not take $lock"
cleanup() {
  # desktop-app.sh registers the bundle with the host's LaunchServices.
  /System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister \
    -u "$app_src" >/dev/null 2>&1 || true
  git -C "$repo" worktree remove --force "$src" >/dev/null 2>&1 || true
  rm -rf "${lock:?}"
}
trap cleanup EXIT
if [ -x "$out/naru" ] && [ -d "$out/Naru Desktop.app" ]; then
  echo "vm: build of $sha already in $out" >&2
  echo "$out"; exit 0
fi
# A tree left by a killed run may be half built: start from a fresh one.
git -C "$repo" worktree remove --force "$src" >/dev/null 2>&1 || rm -rf "${src:?}"
git -C "$repo" worktree prune
git -C "$repo" worktree add --detach "$src" "$sha" >&2

# Warm target/ from main's (seconds instead of a cold compile); warm skips a
# tree that already has one. Its frontend/dist copy is main's, so rebuild it.
(cd "$repo" && scripts/worktree-warm.sh "$src") >&2
if [ ! -d "$src/frontend/node_modules" ]; then
  if cmp -s "$repo/frontend/package-lock.json" "$src/frontend/package-lock.json" && [ -d "$repo/frontend/node_modules" ]; then
    cp -c -R "$repo/frontend/node_modules" "$src/frontend/node_modules"
  else
    npm --prefix "$src/frontend" ci >&2
  fi
fi
rm -rf "${src:?}/frontend/dist"
npm --prefix "$src/frontend" run build >&2
(cd "$src" && cargo build --release --bin naru) >&2
(cd "$src" && scripts/desktop-app.sh) >&2

tmp="$out.tmp"
rm -rf "${tmp:?}"
mkdir -p "$tmp"
cp "$src/target/release/naru" "$tmp/naru"
ditto "$app_src" "$tmp/Naru Desktop.app"
echo "$sha" >"$tmp/COMMIT"
rm -rf "${out:?}"
mv "$tmp" "$out"
echo "vm: built $sha into $out" >&2
echo "$out"
