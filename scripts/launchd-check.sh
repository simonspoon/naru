#!/usr/bin/env bash
# launchd gate (naru task 2042, docs/launchd.md): scripts/launchd.sh under a throwaway
# HOME and NARU_LAUNCHD_DIR with a stub `launchctl` logging its argv — never loads the
# real agent. Plist renders and lints (label, RunAtLoad, KeepAlive, binary, `serve`,
# log paths, no port flag); install = bootstrap + kickstart, idempotent (bootout first);
# a db env set at install is baked in, an unset one absent; a hostile HOME (& < space)
# is XML-escaped; uninstall = bootout + plist gone; restart (naru task 2817) = bootout +
# bootstrap of the plist left byte-identical + kickstart, refused with no plist; self-deploy
# defaults its restart to `launchd.sh restart` when the plist exists (under
# NARU_LAUNCHD_LABEL too), not when absent, and an explicit command wins.
# PATH (naru task 2161) comes from a stub login shell (NARU_LAUNCHD_SHELL, so the real
# ~/.zshrc is never read): its dirs first, deduped, relative entries dropped, the fixed
# dirs appended; a failing shell gives exactly the fixed list; an `&` is escaped.
# Bootstrap race (naru task 2164): the stub keeps state (a bootout that lingers for N
# `print`s, a bootstrap failing with 5 N times, a bootstrap that loads nothing): install
# waits for the old service to go before bootstrapping, retries error 5, fails loudly
# (exit 1, no `ok:`, the manual command named) when it never loads, stays bounded under
# a service that never goes, and NARU_LAUNCHD_LABEL reaches the plist and every call.
# Matches read captured output via here-strings, never `| grep -q`: under pipefail a grep
# exiting early SIGPIPEs the writer and the check fails at random under load (task 2820).
set -euo pipefail
[ "$(uname -s)" = Darwin ] || { echo "skip: launchd-check is macOS only"; exit 0; }
unset $(env | grep -oE "^(NARU|MESA)_[A-Za-z0-9_]*")
cd "$(dirname "$0")/.."
REPO="$PWD"
TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT
fail() { echo "FAIL: $*" >&2; exit 1; }
ok() { echo "ok: $*"; }
export HOME="$TMP/home" PREFIX="$TMP/prefix" NARU_LAUNCHD_DIR="$TMP/agents" NARU_LAUNCHCTL="$TMP/launchctl"
mkdir -p "$HOME"
UID_=$(id -u)
# State: linger-init = prints a bootout keeps answering "still there"; bsfail = bootstraps
# left to fail with 5; noload = bootstrap succeeds but loads nothing.
cat >"$NARU_LAUNCHCTL" <<STUB
#!/bin/sh
echo "\$*" >>"$TMP/launchctl.log"
S="$TMP"
case "\$1" in
  bootout) rm -f "\$S/loaded"; [ -e "\$S/linger-init" ] && cp "\$S/linger-init" "\$S/linger" ;;
  print)
    n=\$(cat "\$S/linger" 2>/dev/null || echo 0)
    if [ "\$n" -gt 0 ]; then echo \$((n - 1)) >"\$S/linger"; exit 0; fi
    [ -e "\$S/loaded" ] || exit 113 ;;
  bootstrap)
    n=\$(cat "\$S/bsfail" 2>/dev/null || echo 0)
    if [ "\$n" -gt 0 ]; then echo \$((n - 1)) >"\$S/bsfail"; echo "Bootstrap failed: 5: Input/output error" >&2; exit 5; fi
    [ -e "\$S/noload" ] || touch "\$S/loaded" ;;
esac
exit 0
STUB
chmod +x "$NARU_LAUNCHCTL"
cat >"$TMP/shell-fail" <<'STUB'
#!/bin/sh
exit 1
STUB
cat >"$TMP/shell-ok" <<'STUB'
#!/bin/sh
echo "rc-file noise __NARU_PATH__=/nope"
printf '\n__NARU_PATH__=%s\n' "$HOME/Library/pnpm/bin:/usr/bin:/usr/bin:relative:$HOME/a & b"
STUB
chmod +x "$TMP/shell-fail" "$TMP/shell-ok"
export NARU_LAUNCHD_SHELL="$TMP/shell-fail"
PLIST="$NARU_LAUNCHD_DIR/com.naru.serve.plist"
rawlog() { cat "$TMP/launchctl.log" 2>/dev/null || true; }
log() { rawlog | grep -v '^print' || true; }

out=$(scripts/launchd.sh install --print)
echo "$out" | plutil -lint - >/dev/null || fail "printed plist does not lint"
[ ! -e "$PLIST" ] && [ -z "$(log)" ] || fail "--print touched something"
for want in com.naru.serve RunAtLoad KeepAlive "$PREFIX/bin/naru" "<string>serve</string>" "$HOME/.naru/serve.log" "$HOME/.naru/serve.err.log"; do
  grep -qF "$want" <<<"$out" || fail "plist lacks $want"
done
grep -q -- '--port' <<<"$out" && fail "plist names a port flag"
grep -q NARU_DB <<<"$out" && fail "unset NARU_DB leaked into the plist"
ok "plist renders and lints, no port flag, no unset env"

scripts/launchd.sh install --dry-run >/dev/null
[ ! -e "$PLIST" ] && [ -z "$(log)" ] || fail "--dry-run changed something"

NARU_DB="$TMP/x.db" scripts/launchd.sh install >/dev/null 2>&1
plutil -lint "$PLIST" >/dev/null || fail "installed plist does not lint"
grep -qF "$TMP/x.db" "$PLIST" || fail "NARU_DB not baked in"
[ -d "$HOME/.naru" ] || fail "no ~/.naru"
[ "$(log)" = "bootout gui/$UID_/com.naru.serve
bootstrap gui/$UID_ $PLIST
kickstart gui/$UID_/com.naru.serve" ] || fail "install launchctl calls: $(log)"
ok "install bootouts, bootstraps and kickstarts; db env baked in"

scripts/launchd.sh install >/dev/null 2>&1
grep -q NARU_DB "$PLIST" && fail "re-install kept a stale NARU_DB"
[ "$(log | grep -c '^bootstrap')" = 2 ] || fail "re-install did not bootstrap again"
ok "install is idempotent"

# restart: re-load the installed plist unchanged (naru task 2817)
: >"$TMP/launchctl.log"
cp "$PLIST" "$TMP/plist.before"
out=$(scripts/launchd.sh restart 2>/dev/null) || fail "restart failed"
[ "$(log)" = "bootout gui/$UID_/com.naru.serve
bootstrap gui/$UID_ $PLIST
kickstart gui/$UID_/com.naru.serve" ] || fail "restart calls: $(log)"
cmp -s "$PLIST" "$TMP/plist.before" || fail "restart rewrote the plist"
grep -q '^ok: restarted' <<<"$out" || fail "restart printed: $out"
: >"$TMP/launchctl.log"
scripts/launchd.sh restart --dry-run >/dev/null && [ -z "$(log)" ] || fail "restart --dry-run touched launchctl"
ok "restart boots out, bootstraps the plist unchanged and kickstarts"

# self-deploy default restart: its resolution block plus restart()
: >"$TMP/launchctl.log"
cat >"$TMP/sd.sh" <<'EOS'
set -e
sed -n '/^RESTART_CMD=/,/^fi$/p;/^restart() {/,/^}/p' scripts/self-deploy.sh >"$1/restart.fn"
EOS
bash "$TMP/sd.sh" "$TMP"
grep -q '^RESTART_CMD=' "$TMP/restart.fn" && grep -q '^restart() {' "$TMP/restart.fn" || fail "self-deploy restart resolution not found"
harness() { # resolve RESTART_CMD as self-deploy does, then run restart()
  ( repo="$REPO"; restarted=false; LOG="$TMP/sd.log"; log() { :; }; . "$TMP/restart.fn"; restart )
}
( cd "$REPO"; harness ) || fail "default restart failed"
[ "$(log)" = "bootout gui/$UID_/com.naru.serve
bootstrap gui/$UID_ $PLIST
kickstart gui/$UID_/com.naru.serve" ] || fail "default restart ran: $(log)"
ok "self-deploy defaults to launchd.sh restart when the agent is installed"
: >"$TMP/launchctl.log"
( NARU_DEPLOY_RESTART_CMD="echo mine >>'$TMP/mine'"; harness ) || fail "explicit restart failed"
[ -z "$(log)" ] && [ -e "$TMP/mine" ] || fail "explicit command did not win"
ok "an explicit restart command wins"

: >"$TMP/launchctl.log"
scripts/launchd.sh uninstall >/dev/null
[ ! -e "$PLIST" ] || fail "uninstall left the plist"
[ "$(log)" = "bootout gui/$UID_/com.naru.serve" ] || fail "uninstall calls: $(log)"
ok "uninstall boots out and removes the plist"
: >"$TMP/launchctl.log"
( harness ) && fail "restart with no plist and no command should fail"
[ -z "$(log)" ] || fail "restart touched launchctl with no plist"
ok "no plist and no command: still cannot restart"
scripts/launchd.sh restart >/dev/null 2>&1 && fail "launchd.sh restart with no plist exited 0"
[ -z "$(log)" ] || fail "launchd.sh restart touched launchctl with no plist"
ok "launchd.sh restart refuses with no plist"

plist_path() { sed -n '/<key>PATH<\/key>/{n;s/.*<string>\(.*\)<\/string>.*/\1/p;}'; }
FIXED="$HOME/.local/bin:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin"
[ "$(scripts/launchd.sh install --print | plist_path)" = "$FIXED" ] || fail "failing shell: PATH is not the fixed list"
ok "a failing login shell falls back to the fixed PATH"
out=$(NARU_LAUNCHD_SHELL="$TMP/shell-ok" scripts/launchd.sh install --print)
echo "$out" | plutil -lint - >/dev/null || fail "login-shell PATH breaks the plist"
[ "$(echo "$out" | plist_path)" = "$HOME/Library/pnpm/bin:/usr/bin:$HOME/a &amp; b:$HOME/.local/bin:/opt/homebrew/bin:/usr/local/bin:/bin:/usr/sbin:/sbin" ] \
  || fail "login-shell PATH: $(echo "$out" | plist_path)"
ok "login-shell PATH first, deduped, relative dropped, fixed dirs appended, & escaped"

BAD="$TMP/a & b <c>"
mkdir -p "$BAD"
HOME="$BAD" scripts/launchd.sh install --print | plutil -lint - >/dev/null || fail "hostile HOME breaks the plist"
out=$(HOME="$BAD" scripts/launchd.sh install --print)
grep -qF 'a &amp; b &lt;c&gt;' <<<"$out" || fail "hostile HOME not escaped"
ok "hostile HOME is XML-escaped"

reset() { rm -f "$TMP/launchctl.log" "$TMP/linger" "$TMP/linger-init" "$TMP/bsfail" "$TMP/noload" "$TMP/loaded"; }
reset; echo 3 >"$TMP/linger-init"
scripts/launchd.sh install >/dev/null 2>&1 || fail "lingering bootout: install failed"
[ "$(rawlog | sed -n '1,6p' | tr '\n' '|')" = "bootout gui/$UID_/com.naru.serve|print gui/$UID_/com.naru.serve|print gui/$UID_/com.naru.serve|print gui/$UID_/com.naru.serve|print gui/$UID_/com.naru.serve|bootstrap gui/$UID_ $PLIST|" ] \
  || fail "bootstrap did not wait for the bootout: $(rawlog)"
ok "install waits until the old service is gone before bootstrapping"

reset; echo 2 >"$TMP/bsfail"
out=$(scripts/launchd.sh install 2>/dev/null) || fail "bootstrap error 5 twice: install failed"
[ "$(log | grep -c '^bootstrap')" = 3 ] || fail "expected 3 bootstraps: $(log)"
grep -q '^ok: installed' <<<"$out" || fail "no ok line after a retried bootstrap"
ok "bootstrap error 5 is retried"

reset; echo 99 >"$TMP/bsfail"
if out=$(NARU_LAUNCHD_WAIT=1 scripts/launchd.sh install 2>"$TMP/err"); then fail "a bootstrap that always fails exited 0"; fi
grep -q '^ok:' <<<"$out" && fail "printed ok: with the service down"
grep -qF "launchctl bootstrap gui/$UID_ $PLIST" "$TMP/err" || fail "failure names no manual command: $(cat "$TMP/err")"
grep -q '^kickstart' <<<"$(log)" && fail "kickstarted after a failed bootstrap"
ok "a bootstrap that never succeeds fails loudly with the manual command"

reset; touch "$TMP/noload"
if out=$(scripts/launchd.sh install 2>"$TMP/err"); then fail "a service that never loads exited 0"; fi
grep -q '^ok:' <<<"$out" && fail "printed ok: for a service that is not loaded"
grep -q 'NOT running' "$TMP/err" || fail "not-loaded failure is silent"
ok "a service not loaded after bootstrap fails loudly"

reset; echo 100000 >"$TMP/linger-init"
start=$SECONDS
NARU_LAUNCHD_WAIT=1 scripts/launchd.sh install >/dev/null 2>&1 || fail "never-gone bootout: install failed"
[ $((SECONDS - start)) -le 5 ] || fail "never-gone bootout took $((SECONDS - start))s"
ok "a bootout that never finishes is waited on for a bounded time"

reset
out=$(NARU_LAUNCHD_LABEL=com.naru.dev-x scripts/launchd.sh install --print)
grep -qF '<string>com.naru.dev-x</string>' <<<"$out" || fail "dev label not in the plist"
grep -qF '<string>com.naru.serve</string>' <<<"$out" && fail "default label left in a dev plist"
NARU_LAUNCHD_LABEL=com.naru.dev-x scripts/launchd.sh install >/dev/null 2>&1 || fail "dev-label install failed"
[ -e "$NARU_LAUNCHD_DIR/com.naru.dev-x.plist" ] || fail "dev-label plist not written"
grep -q 'com.naru.serve' <<<"$(rawlog)" && fail "dev-label install touched com.naru.serve: $(rawlog)"
[ "$(log)" = "bootout gui/$UID_/com.naru.dev-x
bootstrap gui/$UID_ $NARU_LAUNCHD_DIR/com.naru.dev-x.plist
kickstart gui/$UID_/com.naru.dev-x" ] || fail "dev-label calls: $(log)"
: >"$TMP/launchctl.log"
( export NARU_LAUNCHD_LABEL=com.naru.dev-x; cd "$REPO"; harness ) || fail "dev-label self-deploy restart failed"
grep -q 'com.naru.serve' <<<"$(rawlog)" && fail "dev-label self-deploy restart touched com.naru.serve: $(rawlog)"
[ "$(log | sed -n 2p)" = "bootstrap gui/$UID_ $NARU_LAUNCHD_DIR/com.naru.dev-x.plist" ] || fail "dev-label self-deploy restart: $(log)"
NARU_LAUNCHD_LABEL=com.naru.dev-x scripts/launchd.sh uninstall >/dev/null
[ ! -e "$NARU_LAUNCHD_DIR/com.naru.dev-x.plist" ] || fail "dev-label uninstall left the plist"
ok "NARU_LAUNCHD_LABEL reaches the plist, its file name and every launchctl call"

# install.sh --launchd's post-install check (naru task 2655): await_serving polls
# /api/version until it reports the installed binary's commit + build time, bounded.
sed -n '/^await_serving() {/,/^}/p' scripts/install.sh >"$TMP/await.fn"
[ -s "$TMP/await.fn" ] || fail "install.sh has no await_serving()"
cat >"$TMP/stub.py" <<'PY'
import http.server, sys
class H(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        b = open(sys.argv[2], "rb").read()
        self.send_response(200); self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(b))); self.end_headers(); self.wfile.write(b)
    def log_message(self, *a): pass
http.server.HTTPServer(("127.0.0.1", int(sys.argv[1])), H).serve_forever()
PY
SP=18879
! lsof -nP -iTCP:$SP -sTCP:LISTEN >/dev/null 2>&1 || fail "port $SP busy"
echo '{"version":"9.9.9","commit":"def5678","built_at":"2026-11-08T05:00:00Z"}' >"$TMP/body"
python3 -I "$TMP/stub.py" $SP "$TMP/body" & SPID=$!
trap 'kill $SPID 2>/dev/null || true; rm -rf "$TMP"' EXIT
printf '#!/bin/sh\necho "naru 9.9.9 (abc1234 2026-11-09T05:00:00Z)"\n' >"$TMP/newnaru"; chmod +x "$TMP/newnaru"
await() { ( . "$TMP/await.fn"; NARU_INSTALL_WAIT=${1:-2} await_serving "$TMP/newnaru" $SP ) 2>"$TMP/err"; }
sleep 1
start=$SECONDS
if out=$(await 2); then fail "an old build on the port passed: $out"; fi
grep -q "installed 9.9.9 abc1234 .*serving 9.9.9 def5678" "$TMP/err" || fail "mismatch does not name both builds: $(cat "$TMP/err")"
[ $((SECONDS - start)) -le 6 ] || fail "mismatch wait unbounded: $((SECONDS - start))s"
ok "an old build still serving fails, bounded, naming both commits"
( sleep 2; echo '{"version":"9.9.9","commit":"abc1234","built_at":"2026-11-09T05:00:00Z"}' >"$TMP/body" ) &
out=$(await 10) || fail "a restart that lands mid-wait failed: $(cat "$TMP/err")"
[ "$out" = "serving 9.9.9 abc1234" ] || fail "match printed: $out"
ok "the new build answering mid-wait prints serving <version> <commit>"
echo '{"version":"9.9.9","commit":"abc1234","built_at":"2026-11-09T06:00:00Z"}' >"$TMP/body"
if await 1 >/dev/null; then fail "same commit, other build time passed"; fi
ok "a rebuild of the same commit is told apart by its build time"
kill $SPID 2>/dev/null; wait $SPID 2>/dev/null || true
if (. "$TMP/await.fn"; NARU_INSTALL_WAIT=1 await_serving "$TMP/nope" 1) 2>/dev/null; then fail "unreadable binary passed"; fi
ok "an unreadable build stamp fails"

if scripts/launchd.sh bogus 2>/dev/null; then fail "bad verb accepted"; fi
echo "all launchd checks passed"
