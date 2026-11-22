#!/usr/bin/env bash
# Shared helpers for the Tart test VMs (naru task 3004, docs/vm.md). Sourced,
# never run. Every VM is a macOS guest with the image's default login
# admin/admin; after scripts/vm/setup.sh it takes our ssh key instead.

# The Cirrus Labs macOS 27 image, fetched once by fetch-image.py into a local
# VM that every test VM is cloned from (an APFS clone: instant, copy-on-write).
vm_image="${NARU_VM_IMAGE:-ghcr.io/cirruslabs/macos-golden-gate-base:latest}"
vm_base="${NARU_VM_BASE:-naru-golden-gate-base}"
vm_dir="${NARU_VM_DIR:-$HOME/.naru-vm}"
vm_key="$vm_dir/id_ed25519"
vm_user=admin

vm_ssh_opts=(-o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null
  -o LogLevel=ERROR -o ConnectTimeout=5 -o BatchMode=yes -i "$vm_key")

die() { echo "vm: $*" >&2; exit 1; }

vm_require_tart() {
  command -v tart >/dev/null || die "tart is not installed (brew install openai/tools/tart)"
}

vm_exists() { tart list --format json | jq -e --arg n "$1" 'any(.[]; .Name == $n)' >/dev/null; }

vm_running() { tart list --format json | jq -e --arg n "$1" 'any(.[]; .Name == $n and .Running)' >/dev/null; }

vm_running_count() { tart list --format json | jq '[.[] | select(.Source == "local" and .Running)] | length'; }

# vm_ip <vm> [seconds]: the guest's address once DHCP gave it one.
vm_ip() {
  local vm="$1" wait="${2:-120}" ip
  ip="$(tart ip --wait "$wait" "$vm" 2>/dev/null)" || die "$vm: no IP after ${wait}s"
  echo "$ip"
}

# vm_ssh <vm> <command...>: run a command in the guest as admin, key auth.
vm_ssh() {
  local vm="$1"; shift
  ssh "${vm_ssh_opts[@]}" "$vm_user@$(vm_ip "$vm" 10)" "$@"
}

# vm_scp <vm> <local> <remote>
vm_scp() {
  scp -q "${vm_ssh_opts[@]}" "$2" "$vm_user@$(vm_ip "$1" 10):$3"
}

# vm_wait_ssh <vm> [seconds]: until key-auth ssh answers.
vm_wait_ssh() {
  local vm="$1" wait="${2:-180}" deadline
  deadline=$((SECONDS + wait))
  while [ "$SECONDS" -lt "$deadline" ]; do
    vm_ssh "$vm" true 2>/dev/null && return 0
    sleep 3
  done
  die "$vm: ssh did not answer in ${wait}s"
}
