#!/usr/bin/env bash
# Run desktop live tests (scripts/desktop-*-live.sh) inside the test VMs, in
# parallel, over ssh (naru task 3006, docs/vm.md). The VMs are this run's own
# clones of the base VM (task 3017), deleted when the run ends however it
# ends (pass, fail, timeout, Ctrl-C, kill). Each VM gets a fresh deploy
# of one commit (deploy.sh: the release serve on the guest's :7771 and Naru
# Desktop against a fresh data dir) plus that commit's source tree in
# ~/naru-test/src; the tests then run in the guest exactly as on the host,
# with the deployed app as their app (NARU_DESKTOP_PID) and the guest's data
# dir as their dev dir, so loki drives the guest's screen, never the host's.
# The VMs take tests from one shared queue in the order given (a VM that
# finishes early takes the next one). Every test's output, a screenshot of
# the app's window after it, and a results table come back to the host.
set -euo pipefail

usage="usage: scripts/vm/live.sh [--vms <n>] [--commit <ref>] [--out <dir>] <test>...
  <test>    a live script: desktop-board-live.sh, scripts/desktop-board-live.sh or just board
  --vms     how many VMs to spread the tests over, 1 or 2 (default 2; cloned for this run, deleted after)
  --commit  the commit to deploy and test (default HEAD)
  --out     where results go (default ~/.naru-vm/runs/<time>)"
vms_arg=2 commit_arg=HEAD out=""
tests=()
while [ $# -gt 0 ]; do
  case "$1" in
    -h|--help) echo "$usage"; exit 0 ;;
    --vms) [ $# -ge 2 ] || { echo "$usage" >&2; exit 2; }; vms_arg=$2; shift 2 ;;
    --commit) [ $# -ge 2 ] || { echo "$usage" >&2; exit 2; }; commit_arg=$2; shift 2 ;;
    --out) [ $# -ge 2 ] || { echo "$usage" >&2; exit 2; }; out=$2; shift 2 ;;
    -*) echo "vm: unknown option $1" >&2; echo "$usage" >&2; exit 2 ;;
    *) tests+=("$1"); shift ;;
  esac
done
[ ${#tests[@]} -gt 0 ] || { echo "$usage" >&2; exit 2; }

here="$(cd "$(dirname "$0")" && pwd)"
repo="$(cd "$here/../.." && pwd)"
# shellcheck source=lib.sh
. "$here/lib.sh"
vm_require_tart
commit="$(git -C "$repo" rev-parse --verify "$commit_arg^{commit}")" || die "unknown commit: $commit_arg"
case "$vms_arg" in 1|2) ;; *) echo "vm: --vms takes 1 or 2 (Apple allows two macOS guests), not $vms_arg" >&2; exit 2 ;; esac
vm_lock "${tests[@]}"
# Clear clones a dead or overdue run left, then clone and boot this run's own
# (setup.sh refuses a third running VM, e.g. while up.sh's two run).
vm_sweep
vm_ephemeral "$vms_arg"
for vm in "${vms[@]}"; do "$here/setup.sh" "$vm"; done

# Normalise each test to its script name, and check the commit has it.
names=()
for t in "${tests[@]}"; do
  t=${t##*/}
  case "$t" in desktop-*-live.sh) ;; *) t="desktop-$t-live.sh" ;; esac
  git -C "$repo" cat-file -e "$commit:scripts/$t" 2>/dev/null || die "no scripts/$t at ${commit:0:8}"
  names+=("$t")
done

out="${out:-$vm_dir/runs/$(date +%Y%m%d-%H%M%S)}"
mkdir -p "$out/queue" "$out/claimed"
i=0
for t in "${names[@]}"; do i=$((i + 1)); printf '%s\n' "$t" >"$out/queue/$(printf %04d "$i")"; done
: >"$out/results.tsv"

# 1. Fresh deploy plus the commit's tree in every VM, in parallel.
"$here/build.sh" "$commit" >/dev/null
git -C "$repo" archive --format=tar "$commit" >"$out/src.tar"
pids=()
for vm in "${vms[@]}"; do
  (
    "$here/deploy.sh" "$vm" "$commit"
    vm_ssh "$vm" 'rm -rf ~/naru-test/src && mkdir -p ~/naru-test/src && tar -xf - -C ~/naru-test/src' <"$out/src.tar"
  ) >"$out/deploy-$vm.log" 2>&1 &
  pids+=($!)
done
rc=0
for p in "${pids[@]}"; do wait "$p" || rc=1; done
rm -f "$out/src.tar"
[ "$rc" = 0 ] || die "a deploy failed (see $out/deploy-*.log)"

# 2. One worker per VM, each taking the next queued test (mv is atomic: one
# worker gets a given file).
# A test gets NARU_VM_TEST_TIMEOUT seconds (default 600); past that its ssh
# is killed, and so is the test in the guest, so one hung test cannot hold
# its VM (and the run) forever.
limit="${NARU_VM_TEST_TIMEOUT:-600}"
# kill_guest_tests <vm>: ends any live test still running in the guest.
kill_guest_tests() { vm_ssh "$1" "pkill -f 'bash scripts/desktop-.*-live\.s[h]'" || true; }
run_one() {
  local vm=$1 t=$2 n=$3 start rc=0 took w note=""  # n: the queue index, so a test given twice keeps both logs
  # A test may have quit the app (one that relaunches it through
  # scripts/dev-desktop.sh cannot, there is no cargo in the guest): open it
  # again so the next tests still have one.
  if ! vm_ssh "$vm" "pgrep -f 'MacOS/naru-deskto[p]' >/dev/null"; then
    echo "[$vm] Naru Desktop is not running; opening it again"
    note="vm: Naru Desktop was not running before this test; reopened it"
    vm_ssh "$vm" '~/naru-test/open-app.sh' &&
      "$here/loki.sh" "$vm" wait-window --bundle-id com.naru.desktop --timeout 60000 >/dev/null ||
      note="vm: Naru Desktop was not running before this test and did not come back"
  fi
  [ -z "$note" ] || echo "$note" >"$out/$n-$t.log"
  start=$(perl -MTime::HiRes=time -e 'print time')
  perl -e '$l = shift; $p = fork // die; exec @ARGV unless $p; $SIG{ALRM} = sub { kill "TERM", $p; exit 142 }; alarm $l; waitpid $p, 0; exit($? & 127 ? 128 + ($? & 127) : $? >> 8)' "$limit" ssh "${vm_ssh_opts[@]}" "$vm_user@$(vm_ip "$vm" 10)" "cd ~/naru-test/src && . ~/naru-test/env.sh && export PATH=\"/usr/local/bin:\$PATH\" NARU_DEV_DIR=\"\$NARU_HOME\" NARU_DEV_PORT=7771 NARU_DESKTOP_PID=\"\$(pgrep -f 'MacOS/naru-deskto[p]' | head -n 1)\" && bash scripts/$t" \
    </dev/null >>"$out/$n-$t.log" 2>&1 || rc=$?
  if [ "$rc" = 142 ]; then  # the perl wrapper's timeout exit
    kill_guest_tests "$vm"
    echo "vm: timed out after ${limit}s (NARU_VM_TEST_TIMEOUT)" >>"$out/$n-$t.log"
  fi
  took=$(perl -MTime::HiRes=time -e "printf '%.1f', time - $start")
  w=$("$here/loki.sh" "$vm" windows --bundle-id com.naru.desktop -f json 2>/dev/null | jq -r '.[0].window_id // empty' || true)
  if [ -n "$w" ] && "$here/loki.sh" "$vm" screenshot --window "$w" -o /tmp/naru-live-shot.png >/dev/null 2>&1; then
    vm_ssh "$vm" 'cat /tmp/naru-live-shot.png && rm -f /tmp/naru-live-shot.png' >"$out/$n-$t.png" || rm -f "$out/$n-$t.png"
  fi
  if [ "$rc" = 0 ]; then res=PASS; else res=FAIL; fi
  printf '%s\t%s\t%s\t%s\n' "$t" "$vm" "$res" "$took" >>"$out/results.tsv"
  echo "[$vm] $res $t (${took}s)"
}
worker() {
  local vm=$1 f
  while :; do
    f=""
    for f in "$out"/queue/*; do
      [ -e "$f" ] || { f=""; break; }
      mv "$f" "$out/claimed/${f##*/}.$vm" 2>/dev/null && break
      f=""
    done
    [ -n "$f" ] || return 0
    run_one "$vm" "$(cat "$out/claimed/${f##*/}.$vm")" "${f##*/}"
  done
}
start=$(perl -MTime::HiRes=time -e 'print time')
pids=()
# Ctrl-C or a kill: stop the workers and the tests they left in the guests.
trap 'trap - INT TERM; kill "${pids[@]}" 2>/dev/null; for vm in "${vms[@]}"; do kill_guest_tests "$vm"; done; exit 130' INT TERM
for vm in "${vms[@]}"; do worker "$vm" & pids+=($!); done
for p in "${pids[@]}"; do wait "$p" || true; done
wall=$(perl -MTime::HiRes=time -e "printf '%.1f', time - $start")
rmdir "$out/queue" 2>/dev/null || true
rm -rf "${out:?}/claimed"

pass=$(awk -F'\t' '$3 == "PASS"' "$out/results.tsv" | wc -l | tr -d ' ')
total=$(wc -l <"$out/results.tsv" | tr -d ' ')
echo "$wall" >"$out/wall-seconds"
echo "vm: $pass/$total PASS in ${wall}s on ${vms[*]} at ${commit:0:8}; logs and screenshots in $out"
[ "$pass" = "$total" ] && [ "$total" = "${#names[@]}" ]
