#!/usr/bin/env bash
# Bring up the two test VMs, naru-test-1 and naru-test-2, and deploy one
# commit's Naru server and Naru Desktop into both (naru task 3005,
# docs/vm.md). Apple allows two macOS guests at once, so this refuses while
# any other VM is running. The build happens once on the host; the two
# deploys then run in parallel.
set -euo pipefail

usage="usage: scripts/vm/up.sh [commit]  (default HEAD)"
case "${1:-}" in -h|--help) echo "$usage"; exit 0 ;; esac
[ $# -le 1 ] || { echo "$usage" >&2; exit 2; }
here="$(cd "$(dirname "$0")" && pwd)"
# shellcheck source=lib.sh
. "$here/lib.sh"
vm_require_tart
# Resolve once, so both VMs get the same sha even if the ref moves meanwhile.
commit="$(git -C "$here/../.." rev-parse --verify "${1:-HEAD}^{commit}")" || die "unknown commit: ${1:-HEAD}"
vms=(naru-test-1 naru-test-2)
vm_lock "$commit"

others="$(tart list --format json | jq -r '.[] | select(.Source == "local" and .Running and .Name != "naru-test-1" and .Name != "naru-test-2") | .Name')"
[ -z "$others" ] || die "other VMs are running ($others); Apple allows two at once, stop them first"

for vm in "${vms[@]}"; do "$here/setup.sh" "$vm"; done
"$here/build.sh" "$commit" >/dev/null

pids=()
for vm in "${vms[@]}"; do
  "$here/deploy.sh" "$vm" "$commit" 2>&1 | sed "s/^/[$vm] /" &
  pids+=($!)
done
rc=0
for p in "${pids[@]}"; do wait "$p" || rc=1; done
[ "$rc" = 0 ] || die "a deploy failed (see above)"
echo "vm: both up on ${commit:0:8}"
