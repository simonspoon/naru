#!/usr/bin/env bash
# Live check of the native desktop app's Library hooks and bundle export/import
# (naru task 2964, docs/desktop.md). macOS only, needs loki and jq and a
# display. Expects the app already running via scripts/dev-desktop.sh (the dev
# env, ~/.naru-dev) **with HOME set to a throwaway folder** named again in
# NARU_LIVE_HOME: the Library lists user-scope rows, whose hooks register in
# `$HOME/.claude/settings.json`, so the script refuses to run unless the app's
# own environment says HOME=$NARU_LIVE_HOME and that is not the real home.
# Launch it as:
#
#   H=$(mktemp -d); mkdir -p "$H/Downloads"
#   HOME=$H RUSTUP_HOME=~/.rustup CARGO_HOME=~/.cargo scripts/dev-desktop.sh
#   NARU_LIVE_HOME=$H scripts/desktop-library-hooks-live.sh
#
# Needs no dev serve. Runs in parallel with other worktrees' runs: own
# NARU_DEV_DIR/NARU_DEV_PORT, input serialized by desktop-live-lib.sh. Never
# the real install.
#
# Asserts:
#   - a script `$HOME/.claude/settings.json` runs from outside
#     `.claude/hooks/` is listed under "Hooks outside .claude/hooks"; `adopt`
#     moves it into `.claude/hooks/`, rewrites the command and makes the
#     library row (`naru library list`);
#   - the row's badge reads `registered: Stop`; its switch (the script declares
#     `# naru-hook: Stop`) takes the registration off and puts it back, each
#     in settings.json;
#   - the `hooks` panel registers PreToolUse with matcher Bash, and that
#     registration's `disable` removes it;
#   - `export` opens a save panel, and the file saved holds the adopted hook;
#   - `import` opens an open panel; a bundle with a new agent and the hook with
#     another body previews as "1 item new, 1 item conflicting."; picking
#     "take imported" and `import` reads "1 item created, 1 item replaced."
#     and `naru library show` has the imported body;
#   - a screenshot of the window lands at $NARU_LIVE_SHOT (default
#     $TMPDIR/desktop-library-hooks.png).
# Everything made is deleted on exit (items, files).
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-library-hooks-live: skipped (macOS only)"; exit 0; fi
fail() { echo "FAIL: $*" >&2; exit 1; }

. "$(dirname "$0")/desktop-live-lib.sh"
PID=$(desktop_pid) || fail "naru-desktop is not running from $ROOT (scripts/dev-desktop.sh); or set NARU_DESKTOP_PID"
H="${NARU_LIVE_HOME:-}"
{ [ -n "$H" ] && [ -d "$H" ]; } || fail "set NARU_LIVE_HOME to the throwaway HOME the app was started with"
H=$(cd "$H" && pwd -P)
[ "$H" != "$(cd ~ && pwd -P)" ] || fail "NARU_LIVE_HOME is the real home"
app_env() { ps eww -o command= -p "$PID" | tr ' ' '\n' | sed -n "s/^$1=//p" | head -1; }
app_home=$(app_env HOME)
[ -n "$app_home" ] && [ "$(cd "$app_home" 2>/dev/null && pwd -P)" = "$H" ] \
  || fail "the app (pid $PID) runs with HOME=${app_home:-?}, not $H; refusing to touch its \$HOME/.claude"
# The app's own store: started with HOME=$H, dev-desktop.sh's default dev dir
# is $H/.naru-dev, not this shell's ~/.naru-dev, so $DEV would name another db.
app_naru_home=$(app_env NARU_HOME) app_db=$(app_env NARU_DB)
{ [ -n "$app_naru_home" ] && [ -f "$app_db" ]; } || fail "the app (pid $PID) has no NARU_HOME or no db at NARU_DB=${app_db:-?} (start it with scripts/dev-desktop.sh)"
case "$app_db" in "$HOME/Library/Application Support/"*) fail "the app (pid $PID) uses the real db $app_db" ;; esac
naru_dev() { HOME="$H" NARU_HOME="$app_naru_home" NARU_DB="$app_db" naru "$@"; }
desktop_place "$PID"
W=$(loki windows --title Naru --pid "$PID" -f json | jq -r '.[0].window_id // empty')
[ -n "$W" ] || fail "no window titled Naru for pid $PID"
SHOT="${NARU_LIVE_SHOT:-${TMPDIR:-/tmp}/desktop-library-hooks.png}"

T=$(mktemp -d)
T=$(cd "$T" && pwd -P)
hook="warm-$$.sh"
agent="aaa-library-hooks-live-$$"
hook_id="" agent_id=""
cleanup() {
  [ -n "$agent_id" ] && naru_dev library delete "$agent_id" >/dev/null 2>&1
  [ -n "$hook_id" ] && naru_dev library delete "$hook_id" >/dev/null 2>&1
  rm -f "$H/.claude/hooks/$hook" "$H/bin/$hook" "$H/.claude/settings.json"
  rm -rf "${T:?}"
  true
}
trap cleanup EXIT

mkdir -p "$H/.claude" "$H/bin"
printf '#!/bin/sh\n# naru-hook: Stop\necho warm\n' > "$H/bin/$hook"
chmod +x "$H/bin/$hook"
printf '{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"bash %s/bin/%s"}]}]}}\n' "$H" "$hook" \
  > "$H/.claude/settings.json"

loki tree "$W" --depth 1 -f json >/dev/null   # the throwaway query
sleep 1

has_element() { [ -n "$(loki find "$W" --id "$1" -f json | jq -r '.[0].identifier // empty')" ]; }
# The accessibility tree holds only what is on screen, so a search for a row
# at the end of the list scrolls to the bottom first.
to_bottom() {
  local wx wy
  read -r wx wy < <(loki windows --title Naru --pid "$PID" -f json | jq -r '.[0].frame | "\(.x|floor) \(.y|floor)"')
  for _ in 1 2 3 4 5 6 7 8; do loki wheel --window "$W" $((wx + 700)) $((wy + 400)) "0,400" >/dev/null; done
  sleep 0.3
}
reveal() {
  local id=$1 y wx wy wh dy
  case "$id" in library-tab-*) return 0 ;; library-*) ;; *) return 0 ;; esac
  for _ in $(seq 40); do
    y=$(loki find "$W" --id "$id" -f json | jq -r '.[0].frame | (.y + .height / 2) | floor')
    read -r wx wy wh < <(loki windows --title Naru --pid "$PID" -f json | jq -r '.[0].frame | "\(.x|floor) \(.y|floor) \(.height|floor)"')
    if [ "$y" -lt $((wy + 175)) ]; then dy=-250
    elif [ "$y" -gt $((wy + wh - 100)) ]; then dy=250
    else return 0; fi
    loki wheel --window "$W" $((wx + 700)) $((wy + 400)) "0,$dy" >/dev/null
    sleep 0.15
  done
  return 0
}
# click <ax id>: waits up to 5 s for the element, then a real click at its
# centre through the wrapper, which brings this app to the front first (a
# click-element press low in the window landed nowhere while another run's
# window sat over that spot).
click() {
  local x y
  for _ in 1 2 3 4 5 6 7 8 9 10; do
    if has_element "$1"; then
      reveal "$1"
      read -r x y < <(loki find "$W" --id "$1" -f json | jq -r '.[0].frame | "\(.x + .width / 2 | floor) \(.y + .height / 2 | floor)"')
      loki click "$x" "$y" >/dev/null && return 0
    fi
    sleep 0.5
  done
  fail "no element $1"
}
label() { loki find "$W" --id "$1" -f json | jq -r '.[0].title // empty'; }
wait_for() {
  local secs=$1 what=$2; shift 2
  local n=$((secs * 4))
  for _ in $(seq "$n"); do
    "$@" && return 0
    sleep 0.25
  done
  fail "$what (not within ${secs} s)"
}
label_is() { [ "$(label "$1")" = "$2" ]; }
# The (event matcher) pairs settings.json registers, one per line.
registered() {
  jq -r '.hooks // {} | to_entries[] | .key as $e | .value[] | select((.hooks // []) | length > 0) | "\($e) \(.matcher // "")"' "$H/.claude/settings.json" | sort
}
registered_is() { [ "$(registered)" = "$1" ]; }
# path_panel <path>: waits for the app's open/save panel, goes to <path>
# (Go to Folder) and confirms.
path_panel() {
  local panel=""
  for _ in $(seq 20); do
    panel=$(loki windows --pid "$PID" -f json | jq -r '[.[] | select(.title != "Naru")][0].window_id // empty')
    [ -n "$panel" ] && break
    sleep 0.25
  done
  [ -n "$panel" ] || fail "no panel opened"
  sleep 0.5
  loki key cmd+shift+g >/dev/null
  sleep 1
  loki type "$1" >/dev/null
  sleep 0.7
  loki key return >/dev/null
  sleep 1
  loki key return >/dev/null
}

# --- adopt ---------------------------------------------------------------------
click nav-library
wait_for 5 "the Claude Code tab to read selected" label_is library-tab-claude-code "Claude Code (selected)"
orphan_index() {
  loki find "$W" --label 'library-orphan-*-name' -f json 2>/dev/null \
    | jq -r --arg n "$hook" '[.[] | select(.title == $n) | .identifier | capture("^library-orphan-(?<n>[0-9]+)-name$").n][0] // empty'
}
has_orphan() { to_bottom; [ -n "$(orphan_index)" ]; }
wait_for 10 "the orphan hook in the list" has_orphan
n=$(orphan_index)
echo "ok: $hook is listed under Hooks outside .claude/hooks (row $n)"
click "library-orphan-$n-adopt"
hook_id_of() { naru_dev library list | jq -r --arg n "$hook" '[.[] | select(.name == $n and .id != null)][0].id // empty'; }
hook_exists() { [ -n "$(hook_id_of)" ]; }
wait_for 5 "naru library list to hold the adopted hook" hook_exists
hook_id=$(hook_id_of)
[ -f "$H/.claude/hooks/$hook" ] || fail "the script is not in .claude/hooks"
[ ! -e "$H/bin/$hook" ] || fail "the script is still in bin/"
grep -q "\.claude/hooks/$hook" "$H/.claude/settings.json" || fail "the command was not rewritten"
echo "ok: adopt moved the script, rewrote the command and made row $hook_id"

# --- the switch ----------------------------------------------------------------
row="library-item-$hook_id"
wait_for 5 "the badge to read registered: Stop" label_is "$row-hook-badge" "registered: Stop"
click "$row-hook-switch"
wait_for 5 "the switch to take the registration off" registered_is ""
wait_for 5 "the badge to read not registered" label_is "$row-hook-badge" "not registered"
click "$row-hook-switch"
wait_for 5 "the switch to put the registration back" registered_is "Stop *"
echo "ok: the switch took the Stop registration off and put it back"

# --- the panel -----------------------------------------------------------------
click "$row-hooks"
wait_for 5 "the hooks panel" has_element library-hooks-panel
click library-hook-event-PreToolUse
click library-hook-matcher
loki type Bash >/dev/null
click library-hook-enable
wait_for 5 "PreToolUse (Bash) in settings.json" registered_is "$(printf 'PreToolUse Bash\nStop *')"
wait_for 5 "the badge to read both" label_is "$row-hook-badge" "registered: PreToolUse (Bash), Stop"
echo "ok: the panel registered PreToolUse with matcher Bash"
click library-hook-reg-0-disable
wait_for 5 "the PreToolUse registration removed" registered_is "Stop *"
echo "ok: disable removed it"
loki screenshot --window "$W" -o "${SHOT%.png}-panel.png" >/dev/null 2>&1 || true
click "$row-hooks"

# --- export --------------------------------------------------------------------
click library-bundle-export
path_panel "$T"
exported() { ls "$T"/mesa-library-*.json >/dev/null 2>&1; }
wait_for 10 "the exported bundle in $T" exported
out=$(ls "$T"/mesa-library-*.json | head -1)
jq -e --arg n "$hook" '.version == 1 and any(.items[]; .name == $n and .kind == "hook")' "$out" >/dev/null \
  || fail "the exported bundle does not hold $hook"
wait_for 5 "the export note" has_element library-bundle-note
echo "ok: export saved $(basename "$out") through the save panel, holding $hook"

# --- import --------------------------------------------------------------------
jq --arg n "$hook" --arg a "$agent" '{version, exported_at, items: ([.items[] | select(.name == $n) | .body = "#!/bin/sh\necho imported\n"] + [{name: $a, kind: "agent", scope: "user", body: "imported agent\n"}])}' "$out" > "$T/in.json"
click library-bundle-import
path_panel "$T/in.json"
wait_for 10 "the import preview" label_is library-import-preview "1 item new, 1 item conflicting."
conflict=$(loki find "$W" --label 'library-import-*-status' -f json | jq -r '[.[] | select(.title == "Conflict") | .identifier | capture("^library-import-(?<n>[0-9]+)-status$").n][0] // empty')
[ -n "$conflict" ] || fail "no conflicting row in the preview"
click "library-import-$conflict-replace"
loki screenshot --window "$W" -o "$SHOT" >/dev/null 2>&1 || true
click library-import-apply
wait_for 10 "the import results" label_is library-import-summary "1 item created, 1 item replaced."
agent_id=$(naru_dev library list | jq -r --arg n "$agent" '[.[] | select(.name == $n and .id != null)][0].id // empty')
[ -n "$agent_id" ] || fail "the imported agent is not in naru library list"
[ "$(naru_dev library show "$hook_id" | jq -r .body)" = "$(printf '#!/bin/sh\necho imported')" ] \
  || fail "the hook's body was not replaced"
echo "ok: import previewed, took the imported hook body and created $agent"
click library-import-close
echo "desktop-library-hooks-live: PASS (screenshots: $SHOT, ${SHOT%.png}-panel.png)"
