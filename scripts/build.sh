#!/usr/bin/env bash
# The pinned build pipeline (spec Requirement 14) — the only supported way to
# produce a release binary:
#
#   cargo test (exports TS types) -> npm run test -> npm run build
#     -> cargo build --release
#
# Fails if frontend/src/types/ is dirty, checked both before the export
# (uncommitted manual edits) and after it (committed types stale against the
# Rust definitions — regenerate and commit them).
#
# `--verify` runs the same chain against an uncommitted worktree: it asks
# whether the types on disk *match* the export rather than whether git is
# clean, by snapshotting frontend/src/types/ and diffing it after the export.
# That is the same question for an agent that may not commit — it can have the
# regenerated types exactly right and still have nothing but a dirty tree to
# show for it — and git cleanliness is not consulted in this mode.
set -euo pipefail

cd "$(dirname "$0")/.."

verify=0
if [ "$#" -gt 1 ] || { [ "$#" -eq 1 ] && [ "$1" != "--verify" ]; }; then
  echo "usage: $(basename "$0") [--verify]" >&2
  exit 2
fi
if [ "$#" -eq 1 ]; then
  verify=1
fi

check_types_clean() {
  local dirty
  dirty=$(git status --porcelain -- frontend/src/types)
  if [ -n "$dirty" ]; then
    echo "FAIL: frontend/src/types/ is dirty ($1):" >&2
    echo "$dirty" >&2
    exit 1
  fi
}

# Vite 8 / rolldown require node ^20.19 || >=22.12, and jsdom (the vitest
# environment) ^20.19 || ^22.13 || >=24 — so the floor on the 22 line is .13,
# the stricter of the two. Under an older node, npm silently skips the native
# rolldown binding (an optional dep gated on `engines`) and `vite build` fails.
# Prefer a conforming node over a stale one on PATH (e.g. an old nvm default
# shadowing the Homebrew install).
node_ok() {
  command -v "$1" >/dev/null 2>&1 &&
    "$1" -e 'const [a, b] = process.versions.node.split(".").map(Number);
             if (!((a === 20 && b >= 19) || (a === 22 && b >= 13) || a > 22)) process.exit(1)'
}
if ! node_ok node; then
  for dir in /opt/homebrew/bin /usr/local/bin; do
    if node_ok "$dir/node"; then
      export PATH="$dir:$PATH"
      break
    fi
  done
  node_ok node || {
    echo "FAIL: node $(node -v 2>/dev/null || echo "not found") is too old;" \
      "Vite 8 requires ^20.19 || >=22.12" >&2
    exit 1
  }
fi

# rust-embed's macro requires the folder to exist at compile time, but the
# pinned order compiles (cargo test) before the frontend is built.
mkdir -p frontend/dist frontend/dist-plugins/cc-dashboard

if [ "$verify" -eq 1 ]; then
  types_snapshot=$(mktemp -d)
  trap 'rm -rf "$types_snapshot"' EXIT
  cp -R frontend/src/types/. "$types_snapshot/"
else
  check_types_clean "uncommitted edits to generated types"
fi

cargo test -p naru -p naru-plugin-client -p naru-plugin-cc-dashboard

if [ "$verify" -eq 1 ]; then
  # -r also reports a file present on only one side, i.e. an export that adds
  # or drops one.
  if ! drift=$(diff -r "$types_snapshot" frontend/src/types); then
    echo "FAIL: cargo test's export changed frontend/src/types/" \
      "(types on disk are stale against the Rust definitions):" >&2
    echo "$drift" >&2
    exit 1
  fi
else
  check_types_clean "export changed generated types; commit the regenerated files"
fi

# `npm ci` copies the lockfile to node_modules/.package-lock.json, so that file
# is a reliable stamp of what is actually installed. Reinstall when it is
# missing or older than the lockfile — otherwise a checkout whose node_modules
# predates a dependency change (e.g. right after merging a branch that added
# one) silently builds against the old tree and fails with TS2307.
if [ ! -f frontend/node_modules/.package-lock.json ] ||
  [ frontend/package-lock.json -nt frontend/node_modules/.package-lock.json ]; then
  npm --prefix frontend ci
fi

# The frontend's own unit tests (vitest, over the pure logic modules) sit
# alongside `cargo test` as a release gate rather than being CI-only — the
# release binary embeds this bundle, so a build that ships it should have run
# both suites.
npm --prefix frontend run test
npm --prefix frontend run build

# rust-embed reads frontend/dist during macro expansion, baking the files into
# the binary, but registers no dependency on them — so cargo cannot tell when a
# rebuilt frontend should re-embed. Bumping the derive file's mtime (`touch`) is
# not enough: under checksum-based freshness the unchanged content still looks
# fresh and the stale dist stays embedded. Drop this crate's release artifacts so
# the next build is forced to recompile src/api.rs and re-read frontend/dist.
# (Only naru's own units are removed; cached dependencies keep the rebuild cheap.)
# The CC Dashboard plugin crate embeds frontend/dist-plugins/cc-dashboard the
# same way, so it is cleaned with it.
cargo clean --release -p naru -p naru-plugin-cc-dashboard
cargo build --release

echo "ok: target/release/naru target/release/mesa"
