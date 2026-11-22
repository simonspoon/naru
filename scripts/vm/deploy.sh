#!/usr/bin/env bash
# Deploy one commit's Naru server and Naru Desktop into a running test VM
# (naru task 3005, docs/vm.md). Builds it on the host first (build.sh, cached
# per commit), stops whatever the guest was running, replaces ~/naru-test/build,
# gives it a FRESH data dir ~/naru-test/data (nothing kept from the last deploy,
# nothing shared with the host or the other VM), starts `naru serve` on the
# guest's 127.0.0.1:7771 and opens Naru Desktop against it, then waits for the
# server to answer and the app's window to show.
set -euo pipefail

usage="usage: scripts/vm/deploy.sh <vm> [commit]  (default HEAD)"
case "${1:-}" in -h|--help) echo "$usage"; exit 0 ;; esac
[ $# -ge 1 ] && [ $# -le 2 ] || { echo "$usage" >&2; exit 2; }
vm="$1"

here="$(cd "$(dirname "$0")" && pwd)"
# shellcheck source=lib.sh
. "$here/lib.sh"
vm_require_tart
vm_running "$vm" || die "$vm is not running (scripts/vm/setup.sh $vm)"
build="$("$here/build.sh" "${2:-HEAD}" | tail -n 1)"
sha="$(cat "$build/COMMIT")"

echo "vm: $vm: stopping the previous deploy"
# The [x] in each pattern keeps pkill/pgrep from matching this ssh command's own shell.
vm_ssh "$vm" 'pkill -f "naru-test/build/nar[u] serve" || true; pkill -f "MacOS/naru-deskto[p]" || true; for i in $(seq 50); do pgrep -f "naru-test/build/nar[u] serve|MacOS/naru-deskto[p]" >/dev/null || exit 0; [ "$i" = 25 ] && pkill -9 -f "naru-test/build/nar[u] serve|MacOS/naru-deskto[p]"; sleep 0.2; done; echo "vm: previous deploy did not exit" >&2; exit 1'

echo "vm: $vm: copying $sha"
tar -C "$build" -czf - . | vm_ssh "$vm" 'rm -rf ~/naru-test/build.new && mkdir -p ~/naru-test/build.new && tar -xzf - -C ~/naru-test/build.new && rm -rf ~/naru-test/build ~/naru-test/data && mv ~/naru-test/build.new ~/naru-test/build && mkdir -p ~/naru-test/data && sudo mkdir -p /usr/local/bin && sudo ln -sf ~/naru-test/build/naru /usr/local/bin/naru'

# env.sh: the guest's whole Naru environment, sourced by serve, the app's
# launch and anything a later step runs in the guest (`. ~/naru-test/env.sh`).
vm_ssh "$vm" 'cat > ~/naru-test/env.sh' <<'EOF'
D="$HOME/naru-test/data"
export NARU_HOME="$D" NARU_DB="$D/naru.db" NARU_CONFIG_FILE="$D/config.json"
export NARU_KB_DIR="$D/kb" NARU_HOOKS_FILE="$D/hooks.json" NARU_ATTACHMENTS_DIR="$D/attachments"
export NARU_AUDIO_URL=http://127.0.0.1:7871 NARU_SERVE_URL=http://127.0.0.1:7771
export PATH="$HOME/naru-test/build:$PATH"
EOF

echo "vm: $vm: starting naru serve on the guest's 127.0.0.1:7771"
vm_ssh "$vm" '. ~/naru-test/env.sh && nohup ~/naru-test/build/naru serve --port 7771 --watch-queue=false --watch-inbox=false --watch-cost=false --watch-retro=false --watch-workflows=false </dev/null >~/naru-test/serve.log 2>&1 &'
vm_ssh "$vm" 'for _ in $(seq 100); do curl -fsS http://127.0.0.1:7771/api/version >/dev/null 2>&1 && exit 0; sleep 0.2; done; echo "vm: serve did not answer; ~/naru-test/serve.log:" >&2; tail -20 ~/naru-test/serve.log >&2; exit 1'

# open-app.sh: opens Naru Desktop on this environment; deploy runs it below
# and live.sh again when a test has quit the app (task 3006).
vm_ssh "$vm" 'cat > ~/naru-test/open-app.sh && chmod +x ~/naru-test/open-app.sh' <<'EOF'
#!/bin/bash
. ~/naru-test/env.sh
exec open -n ~/naru-test/build/"Naru Desktop.app" --stdout ~/naru-test/app.log --stderr ~/naru-test/app.log --env NARU_HOME="$NARU_HOME" --env NARU_DB="$NARU_DB" --env NARU_CONFIG_FILE="$NARU_CONFIG_FILE" --env NARU_KB_DIR="$NARU_KB_DIR" --env NARU_HOOKS_FILE="$NARU_HOOKS_FILE" --env NARU_ATTACHMENTS_DIR="$NARU_ATTACHMENTS_DIR" --env NARU_AUDIO_URL="$NARU_AUDIO_URL" --env NARU_SERVE_URL="$NARU_SERVE_URL" --env PATH="$PATH"
EOF

echo "vm: $vm: opening Naru Desktop"
vm_ssh "$vm" '~/naru-test/open-app.sh'
"$here/loki.sh" "$vm" wait-window --bundle-id com.naru.desktop --timeout 60000 >/dev/null ||
  { vm_ssh "$vm" 'tail -20 ~/naru-test/app.log' >&2 || true; die "$vm: no Naru Desktop window in 60s"; }

echo "vm: $vm: running $sha (serve $(vm_ssh "$vm" 'curl -fsS http://127.0.0.1:7771/api/version'))"
