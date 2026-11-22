#!/usr/bin/env bash
# Run loki inside a test VM over ssh (naru task 3004, docs/vm.md): same
# arguments as the host's loki, output and exit code passed back. The guest's
# screen, mouse and keyboard are its own; the host's are never touched.
set -euo pipefail

usage="usage: scripts/vm/loki.sh <vm> <loki arguments...>"
case "${1:-}" in -h|--help) echo "$usage"; exit 0 ;; esac
[ $# -ge 2 ] || { echo "$usage" >&2; exit 2; }
vm="$1"; shift

here="$(cd "$(dirname "$0")" && pwd)"
# shellcheck source=lib.sh
. "$here/lib.sh"

cmd=/usr/local/bin/loki
q="'\\''"  # each argument single-quoted for the guest's shell
for a in "$@"; do cmd+=" '${a//\'/$q}'"; done
vm_ssh "$vm" "$cmd"
