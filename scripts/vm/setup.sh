#!/usr/bin/env bash
# Build (or bring back up) one macOS test VM that loki can drive over ssh
# (naru task 3004, docs/vm.md): clone the Cirrus Labs macOS 27 base image,
# boot it headless, put our ssh key in, copy the host's loki into the guest,
# grant it Accessibility, and check loki sees the guest's windows.
# Idempotent: each step is skipped when already done.
set -euo pipefail

usage="usage: scripts/vm/setup.sh [vm]  (default naru-test-1; NARU_VM_IMAGE, NARU_VM_BASE, NARU_VM_DIR and LOKI_BIN override the ghcr image, the local base VM naru-golden-gate-base, ~/.naru-vm and \$(command -v loki))"
case "${1:-}" in -h|--help) echo "$usage"; exit 0 ;; esac
[ $# -le 1 ] || { echo "$usage" >&2; exit 2; }
vm="${1:-naru-test-1}"

here="$(cd "$(dirname "$0")" && pwd)"
# shellcheck source=lib.sh
. "$here/lib.sh"
vm_require_tart
loki_bin="${LOKI_BIN:-$(command -v loki || true)}"
[ -x "$loki_bin" ] || die "no loki binary on the host (set LOKI_BIN)"
mkdir -p "$vm_dir"

# 1. Clone from the local base VM, fetching the image first if needed.
if ! vm_exists "$vm"; then
  vm_exists "$vm_base" || "$here/fetch-image.py" --image "$vm_image" --name "$vm_base"
  echo "vm: cloning $vm_base -> $vm"
  tart clone "$vm_base" "$vm"
fi

# 2. Boot headless. Apple allows two macOS guests at once. The display is the
# host's screen size in points (1728x1117, NARU_VM_DISPLAY overrides), so the
# desktop live tests get their 1440x900 window (task 3006; at the image's
# 1024x768 board cards land below the fold). tart applies it at boot only.
display="${NARU_VM_DISPLAY:-1728x1117}"
if [ "$(tart get "$vm" --format json | jq -r .Display)" != "$display" ]; then
  if vm_running "$vm"; then
    echo "vm: $vm runs at $(tart get "$vm" --format json | jq -r .Display), not $display; scripts/vm/stop.sh $vm and rerun setup to change it" >&2
  else
    tart set "$vm" --display "$display"
  fi
fi
if ! vm_running "$vm"; then
  [ "$(vm_running_count)" -lt 2 ] || die "two VMs are already running (Apple's limit); stop one first"
  echo "vm: booting $vm (headless, log $vm_dir/$vm.log)"
  nohup tart run --no-graphics "$vm" >"$vm_dir/$vm.log" 2>&1 &
fi
ip="$(vm_ip "$vm" 180)"
echo "vm: $vm is at $ip"

# 3. Our key in, so nothing after this needs the password.
[ -f "$vm_key" ] || ssh-keygen -q -t ed25519 -N '' -C naru-vm -f "$vm_key"
if ! vm_ssh "$vm" true 2>/dev/null; then
  askpass="$vm_dir/askpass.sh"
  printf '#!/bin/sh\necho admin\n' >"$askpass"; chmod 700 "$askpass"
  deadline=$((SECONDS + 180))
  while :; do
    if SSH_ASKPASS="$askpass" SSH_ASKPASS_REQUIRE=force \
      ssh -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -o LogLevel=ERROR \
        -o ConnectTimeout=5 -o PubkeyAuthentication=no "$vm_user@$ip" \
        'mkdir -p ~/.ssh && chmod 700 ~/.ssh && k="$(cat)" && touch ~/.ssh/authorized_keys && { grep -qxF "$k" ~/.ssh/authorized_keys || echo "$k" >> ~/.ssh/authorized_keys; } && chmod 600 ~/.ssh/authorized_keys' \
        <"$vm_key.pub" 2>/dev/null; then break; fi
    [ "$SECONDS" -lt "$deadline" ] || die "$vm: password ssh did not answer in 180s"
    sleep 3
  done
fi
vm_wait_ssh "$vm"
echo "vm: ssh admin@$ip works (key $vm_key)"

# 4. loki, the host's own binary (the guest is the same arm64 macOS).
if ! vm_ssh "$vm" "cmp -s /usr/local/bin/loki - " <"$loki_bin"; then
  vm_scp "$vm" "$loki_bin" /tmp/loki
  vm_ssh "$vm" 'sudo mkdir -p /usr/local/bin && sudo install -m 755 /tmp/loki /usr/local/bin/loki && rm /tmp/loki'
  echo "vm: installed loki $(vm_ssh "$vm" '/usr/local/bin/loki --version')"
fi

# 5. Accessibility for loki run over ssh.
"$here/grant-tcc.sh" "$vm"

# 6. Proof: loki in the guest sees the guest's windows.
"$here/loki.sh" "$vm" check-permission
echo "vm: $vm ready"
