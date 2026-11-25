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

# The keepalives end an ssh within ~30 s of its guest going away (a run's
# VM deleted under an orphaned ssh, task 3017).
vm_ssh_opts=(-o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null
  -o LogLevel=ERROR -o ConnectTimeout=5 -o BatchMode=yes
  -o ServerAliveInterval=5 -o ServerAliveCountMax=6 -i "$vm_key")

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

vm_unlock() { [ "$(readlink "${vm_dir:?}/run.lock" 2>/dev/null)" != "$$" ] || rm -f "${vm_dir:?}/run.lock"; }

# vm_lock: hold the test VMs for this script's whole run (released on exit).
# up.sh redeploys both VMs, so two runs at once (two agents) would swap each
# other's build out from under their tests; the second waits.
# The lock is a symlink $vm_dir/run.lock -> the holder's pid, so it appears
# with its pid in one atomic step; the command is in run.lock.what. A dead
# holder's lock is taken over under the run.lock.reclaim mutex (re-checked
# there, so two waiters cannot both take it over); otherwise wait up to
# NARU_VM_LOCK_WAIT seconds (default 1800), then fail naming the holder.
# down.sh, stop.sh and deploy.sh do not take it.
vm_lock() {
  local lock="$vm_dir/run.lock" wait="${NARU_VM_LOCK_WAIT:-1800}" deadline holder said=""
  mkdir -p "$vm_dir"
  trap vm_unlock EXIT
  deadline=$((SECONDS + wait))
  until ln -s "$$" "$lock" 2>/dev/null; do
    holder="$(readlink "$lock" 2>/dev/null || true)"
    if [ -n "$holder" ] && ! kill -0 "$holder" 2>/dev/null; then
      # A reclaim mutex left by a waiter killed mid-reclaim is stale after a minute.
      [ -z "$(find "$lock.reclaim" -maxdepth 0 -mmin +1 2>/dev/null)" ] || rmdir "$lock.reclaim" 2>/dev/null || true
      if mkdir "$lock.reclaim" 2>/dev/null; then
        [ "$(readlink "$lock" 2>/dev/null)" != "$holder" ] || rm -f "$lock"
        rmdir "$lock.reclaim"
      fi
      sleep 0.2; continue
    fi
    [ "$SECONDS" -lt "$deadline" ] || die "the VMs are busy: $lock held by pid ${holder:-?} ($(cat "$lock.what" 2>/dev/null || echo '?')) for over ${wait}s"
    [ -n "$said" ] || { echo "vm: waiting for the VMs: held by pid ${holder:-?} ($(cat "$lock.what" 2>/dev/null || echo '?'))" >&2; said=1; }
    sleep 2
  done
  echo "${0##*/} $*" >"$lock.what"
}
