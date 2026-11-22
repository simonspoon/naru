#!/usr/bin/env bash
# Shut a test VM down (naru task 3004, docs/vm.md). Its disk is kept, so
# scripts/vm/setup.sh brings it back as it was; `tart delete <vm>` removes it.
set -euo pipefail

usage="usage: scripts/vm/stop.sh <vm>"
case "${1:-}" in -h|--help) echo "$usage"; exit 0 ;; esac
[ $# -eq 1 ] || { echo "$usage" >&2; exit 2; }

here="$(cd "$(dirname "$0")" && pwd)"
# shellcheck source=lib.sh
. "$here/lib.sh"
vm_require_tart
vm_running "$1" || { echo "vm: $1 is not running"; exit 0; }
tart stop "$1"
echo "vm: $1 stopped"
