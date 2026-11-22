#!/usr/bin/env bash
# Prove loki drives a test VM over ssh without touching the host (naru task
# 3004, docs/vm.md): open TextEdit in the guest, list its window, type, click
# at the start of the line (so the click must move the caret), type again,
# read the text back through the AX tree, and screenshot the window. The
# host's cursor position and frontmost app are sampled before and after and
# must not change. Prints PASS or FAIL lines; exit 1 on any FAIL.
set -euo pipefail

usage="usage: scripts/vm/loki-smoke.sh [vm]  (default naru-test-1; the screenshot lands in \$NARU_VM_DIR/<vm>-smoke.png)"
case "${1:-}" in -h|--help) echo "$usage"; exit 0 ;; esac
[ $# -le 1 ] || { echo "$usage" >&2; exit 2; }
vm="${1:-naru-test-1}"

here="$(cd "$(dirname "$0")" && pwd)"
# shellcheck source=lib.sh
. "$here/lib.sh"
loki() { "$here/loki.sh" "$vm" "$@"; }
fails=0
check() { # <name> <condition result 0/1> <detail>
  if [ "$2" = 0 ]; then echo "PASS $1: $3"; else echo "FAIL $1: $3"; fails=$((fails + 1)); fi
}
host_state() {
  osascript -l JavaScript -e 'ObjC.import("AppKit"); var p = $.NSEvent.mouseLocation;
    Math.round(p.x) + "," + Math.round(p.y) + " " + $.NSWorkspace.sharedWorkspace.frontmostApplication.bundleIdentifier.js'
}

before="$(host_state)"
token="vm$RANDOM$RANDOM"
file=/tmp/naru-vm-smoke.txt

quit_textedit() { vm_ssh "$vm" "osascript -e 'tell application \"TextEdit\" to quit saving no' >/dev/null 2>&1; rm -f $file /tmp/naru-vm-smoke.png" || true; }
trap quit_textedit EXIT
vm_ssh "$vm" "osascript -e 'tell application \"TextEdit\" to quit saving no' >/dev/null 2>&1 || true; : > $file; open -a TextEdit $file"
loki -t 30000 wait-window --title naru-vm-smoke >/dev/null || true
win="$(loki -f json windows --title naru-vm-smoke --require-match | jq -r '.[0].window_id')" || true
check windows "$([ -n "$win" ] && [ "$win" != null ]; echo $?)" "TextEdit window $win listed"
[ "$fails" = 0 ] || { echo "loki-smoke: FAIL ($fails)"; exit 1; }

area="$(loki -f json find "$win" --role AXTextArea --require-match | jq -c '.[0].frame')"
ax="$(jq -r '.x + 6 | floor' <<<"$area")"; ay="$(jq -r '.y + 8 | floor' <<<"$area")"

loki type --bundle-id com.apple.TextEdit "$token" >/dev/null
loki click "$ax" "$ay" >/dev/null
loki type --bundle-id com.apple.TextEdit "1-" >/dev/null
value="$(loki -f json find "$win" --role AXTextArea | jq -r '.[0].value')"
want="1-$token"
check type "$(grep -qi -- "$token" <<<"$value"; echo $?)" "typed text arrived ($value)"
check click "$([ "$(tr 'A-Z' 'a-z' <<<"$value")" = "$want" ]; echo $?)" "click at ($ax,$ay) put the caret at the line start (want $want, got $value)"

shot="$vm_dir/$vm-smoke.png"
loki screenshot --window "$win" -o /tmp/naru-vm-smoke.png >/dev/null
scp -q "${vm_ssh_opts[@]}" "$vm_user@$(vm_ip "$vm" 10):/tmp/naru-vm-smoke.png" "$shot"
check screenshot "$([ -s "$shot" ]; echo $?)" "$shot ($(wc -c <"$shot" | tr -d ' ') bytes)"

quit_textedit
after="$(host_state)"
check host "$([ "$before" = "$after" ]; echo $?)" "host cursor and frontmost app unchanged ($before -> $after)"

[ "$fails" = 0 ] && echo "loki-smoke: PASS" || { echo "loki-smoke: FAIL ($fails)"; exit 1; }
