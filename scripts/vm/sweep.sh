#!/usr/bin/env bash
# Stop and delete stale run clones (naru task 3017, docs/vm.md): every
# naru-run-* VM whose live.sh runner is gone, or that is older than
# NARU_VM_RUN_MAX_AGE seconds (default 7200). live.sh runs this sweep itself
# before cloning; this is for running it by hand. It takes the run lock, so it
# never sweeps an overdue run that is still going.
set -euo pipefail

usage="usage: scripts/vm/sweep.sh"
case "${1:-}" in -h|--help) echo "$usage"; exit 0 ;; esac
[ $# -eq 0 ] || { echo "$usage" >&2; exit 2; }
here="$(cd "$(dirname "$0")" && pwd)"
# shellcheck source=lib.sh
. "$here/lib.sh"
vm_require_tart
vm_lock
vm_sweep
