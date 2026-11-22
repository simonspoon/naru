#!/usr/bin/env bash
# Grant Accessibility, PostEvent, ScreenCapture and Automation (TCC) in a test VM to what
# runs loki over ssh (naru task 3004, docs/vm.md): /usr/local/bin/loki itself
# and sshd-keygen-wrapper, the process macOS holds responsible for anything
# started from an ssh login.
# Writes the guest's system TCC.db, which needs SIP off in the guest.
set -euo pipefail

usage="usage: scripts/vm/grant-tcc.sh <vm>"
case "${1:-}" in -h|--help) echo "$usage"; exit 0 ;; esac
[ $# -eq 1 ] || { echo "$usage" >&2; exit 2; }
vm="$1"

here="$(cd "$(dirname "$0")" && pwd)"
# shellcheck source=lib.sh
. "$here/lib.sh"

vm_ssh "$vm" 'bash -s' <<'GUEST'
set -euo pipefail
csrutil status | grep -q 'status: disabled' || { echo "vm: SIP is on in the guest; the system TCC.db cannot be written" >&2; exit 1; }
db="/Library/Application Support/com.apple.TCC/TCC.db"  # tccd may hold it locked right after boot: .timeout below
# req_blob <path>: the code's designated requirement, as a hex csreq blob.
req_blob() {
  local req
  req="$(codesign -d -r- "$1" 2>&1 | sed -n 's/^\(# \)\{0,1\}designated => //p')"
  [ -n "$req" ] || { echo "vm: no designated requirement for $1" >&2; exit 1; }
  echo "$req" | csreq -r- -b /tmp/naru-csreq.bin
  xxd -p /tmp/naru-csreq.bin | tr -d '\n'
  rm -f /tmp/naru-csreq.bin
}
grant() { # <client path> : a path-type client, its code requirement as the csreq blob
  local blob service target tblob
  blob="$(req_blob "$1")"
  for service in kTCCServiceAccessibility kTCCServicePostEvent kTCCServiceScreenCapture; do
    sudo sqlite3 -cmd ".timeout 30000" "$db" "INSERT OR REPLACE INTO access
      (service, client, client_type, auth_value, auth_reason, auth_version, csreq, flags)
      VALUES ('$service', '$1', 1, 2, 4, 1, X'$blob', 0);"
  done
  # Automation (AppleEvents) is per target app and lives in the user's
  # TCC.db: osascript over ssh driving Finder (the live tests' screen bounds)
  # and System Events (window size and position, keystrokes); task 3006. A
  # row needs the target's requirement too (indirect_object_code_identity),
  # as the one macOS writes when Allow is clicked, or tccd prompts anyway.
  for target in Finder:com.apple.finder "System Events:com.apple.systemevents"; do
    tblob="$(req_blob "/System/Library/CoreServices/${target%%:*}.app")"
    sudo sqlite3 -cmd ".timeout 30000" "$udb" "INSERT OR REPLACE INTO access
      (service, client, client_type, auth_value, auth_reason, auth_version, csreq, flags,
       indirect_object_identifier_type, indirect_object_identifier, indirect_object_code_identity)
      VALUES ('kTCCServiceAppleEvents', '$1', 1, 2, 3, 1, X'$blob', 0, 0, '${target#*:}', X'$tblob');"
  done
}
# The user's TCC.db is not under ~/Library on macOS 27: it sits in a
# ProtectedSystem container, so take the path the user's tccd has open.
udb="$(sudo lsof -Fn -a -u "$(id -u)" -c tccd 2>/dev/null | sed -n 's/^n//p' | grep '/TCC\.db$' | head -n 1)"
[ -n "$udb" ] || { echo "vm: the user's tccd has no TCC.db open" >&2; exit 1; }
grant /usr/local/bin/loki
grant /usr/libexec/sshd-keygen-wrapper
# tccd caches decisions; restart it so the new rows apply now.
sudo killall tccd 2>/dev/null || true
killall tccd 2>/dev/null || true
echo "vm: Accessibility, PostEvent, ScreenCapture and Automation (Finder, System Events) granted to loki and sshd-keygen-wrapper"
GUEST
