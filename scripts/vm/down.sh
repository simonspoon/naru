#!/usr/bin/env bash
# Tear the two test VMs down (naru task 3005, docs/vm.md): shut naru-test-1
# and naru-test-2 down, which ends their Naru server and app with them.
# --delete also removes the clones (the next up.sh makes fresh ones from the
# base VM in seconds); the base VM and the host's build cache are kept.
set -euo pipefail

usage="usage: scripts/vm/down.sh [--delete]"
delete=0
case "${1:-}" in
  '') ;;
  --delete) delete=1 ;;
  -h|--help) echo "$usage"; exit 0 ;;
  *) echo "$usage" >&2; exit 2 ;;
esac

here="$(cd "$(dirname "$0")" && pwd)"
# shellcheck source=lib.sh
. "$here/lib.sh"
vm_require_tart
for vm in naru-test-1 naru-test-2; do
  vm_exists "$vm" || continue
  "$here/stop.sh" "$vm"
  if [ "$delete" = 1 ]; then tart delete "$vm"; echo "vm: $vm deleted"; fi
done
