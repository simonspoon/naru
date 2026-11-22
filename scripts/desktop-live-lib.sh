# Sourced by every scripts/desktop-*-live.sh and scripts/desktop-visual-audit.sh
# (naru task 2956) so several worktrees' builds can be live-tested at once:
#
#   ROOT  this checkout (physical path)
#   DEV   $NARU_DEV_DIR, default ~/.naru-dev
#   PORT  $NARU_DEV_PORT, default 7771 (7777, the real install's, is refused)
#   desktop_pid  prints $NARU_DESKTOP_PID, else the target/debug/naru-desktop
#         whose cwd is ROOT (scripts/dev-desktop.sh cds there before `cargo
#         run`), never another worktree's app; a script sets PID from it
#   desktop_place <pid>  sizes that app's window to NARU_DESKTOP_SIZE
#         (default 1440x900, shrunk to fit the screen) and moves it where no
#         other Naru window covers it entirely
#
# Reads (windows, tree, find, screenshot, wait-*) are per window and run in
# parallel. Input (click, click-element, drag, wheel, type, key, menu) is not:
# loki activates the app and posts real mouse events or System Events
# keystrokes to the frontmost app, so the loki() wrapper below takes a global
# lock (one run's input at a time across the machine; see the lease below)
# and gives click/drag/wheel/type/key/menu `--pid $PID` (the script's app)
# when they name no target, so the right app is activated before each one
# (`command loki` skips both: a keystroke meant for another app, inside
# ui_lock_hold).
#
# Each run's own state: NARU_DEV_DIR=<dir> NARU_DEV_PORT=<port> for
# scripts/dev-env.sh, scripts/dev-desktop.sh and the live script alike.

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
DEV="${NARU_DEV_DIR:-$HOME/.naru-dev}"
PORT="${NARU_DEV_PORT:-7771}"
if [ "$PORT" = 7777 ]; then
  echo "FAIL: refusing NARU_DEV_PORT=7777 (the real install's)" >&2
  exit 1
fi

# app_cwd <pid>: the process's working directory.
app_cwd() { lsof -a -p "$1" -d cwd -Fn 2>/dev/null | sed -n 's/^n//p'; }

# desktop_pid: $NARU_DESKTOP_PID, else the dev naru-desktop started from this
# checkout; fails (status 1, nothing printed) when there is none.
desktop_pid() {
  local p
  if [ -n "${NARU_DESKTOP_PID:-}" ]; then echo "$NARU_DESKTOP_PID"; return 0; fi
  for p in $(pgrep -f '[t]arget/debug/naru-desktop' || true); do
    if [ "$(app_cwd "$p")" = "$ROOT" ]; then echo "$p"; return 0; fi
  done
  return 1
}

# desktop_place <pid>: sizes the app's window to NARU_DESKTOP_SIZE (WxH
# points, default 1440x900; a fresh dev dir opens at the app's 1000x680,
# too cramped for the checks), shrunk to fit the screen below the menu bar,
# so every run checks the same realistic size (naru task 2960). Then moves it
# to the first screen corner (top-left, top-right, bottom-left,
# bottom-right) where no other dev app's window (target/debug/naru-desktop)
# contains it entirely. A GPUI window that another window covers entirely is
# not redrawn: its accessibility tree is not built and does not follow data
# changes. A corner keeps a strip in view of each of up to four runs (at
# 1440x900 on a 1728x1117 screen, 288 points wide or 184 tall); a window of
# another app (the person's own, say) covering it still freezes it. Prints
# the resulting frame.
desktop_place() {
  local pos held=$UI_LOCK_HELD screen sw sh want w h
  screen=$(osascript -e 'tell application "Finder" to get bounds of window of desktop' 2>/dev/null |
    awk -F', ' '{print $3, $4}')
  case "$screen" in [0-9]*" "[0-9]*) ;; *) return 0 ;; esac
  sw=${screen%% *} sh=${screen##* }
  want="${NARU_DESKTOP_SIZE:-1440x900}"
  case "$want" in *[!0-9x]* | *x*x* | x* | *x) echo "FAIL: NARU_DESKTOP_SIZE must be WxH: $want" >&2; return 1 ;; esac
  case "$want" in *x*) ;; *) echo "FAIL: NARU_DESKTOP_SIZE must be WxH: $want" >&2; return 1 ;; esac
  w=${want%%x*} h=${want##*x}
  [ "$w" -le "$sw" ] || w=$sw
  [ "$h" -le $((sh - 33)) ] || h=$((sh - 33))
  # Under the input lock: two runs placing at once would pick the same corner.
  ui_lock_hold || return 1
  # Resized where it is; only when that does not take (macOS clamps a window
  # grown past the screen's edge) is it moved top-left and resized again, as
  # moving first would briefly cover another run's window parked there.
  local try size
  for try in 1 2; do
    if [ "$try" = 2 ]; then
      osascript -e "tell application \"System Events\" to tell (first process whose unix id is $1) to set position of window 1 to {0, 33}" >/dev/null 2>&1 || true
    fi
    osascript -e "tell application \"System Events\" to tell (first process whose unix id is $1) to set size of window 1 to {$w, $h}" >/dev/null 2>&1 || true
    for _ in 1 2 3 4 5 6 7 8 9 10; do
      size=$(command loki windows --pid "$1" -f json | jq -r '.[0].frame | "\(.width | floor)x\(.height | floor)"')
      [ "$size" = "${w}x$h" ] && break 2
      sleep 0.2
    done
  done
  [ "$size" = "${w}x$h" ] || echo "WARN: window is $size, not the wanted ${w}x$h" >&2
  pos=$(command loki windows -f json | python3 -c '
import json, sys
pid, sw, sh = int(sys.argv[1]), int(sys.argv[2]), int(sys.argv[3])
devs = {int(p) for p in sys.argv[4:]}
ws = [w for w in json.load(sys.stdin) if w.get("title") == "Naru" and w.get("pid") in devs | {pid}]
me = [w["frame"] for w in ws if w.get("pid") == pid]
if not me: sys.exit(1)
w, h = me[0]["width"], me[0]["height"]
others = [w["frame"] for w in ws if w.get("pid") != pid]
top, left = 33, 0
corners = [(left, top), (max(left, sw - w), top), (left, max(top, sh - h)), (max(left, sw - w), max(top, sh - h))]
def inside(x, y, o):
    return o["x"] <= x and o["y"] <= y and x + w <= o["x"] + o["width"] and y + h <= o["y"] + o["height"]
for x, y in corners:
    if not any(inside(x, y, o) for o in others): break
print("%d, %d" % (x, y))
' "$1" $screen \
    $(pgrep -f '[t]arget/debug/naru-desktop' || true)) || { [ -n "$held" ] || ui_lock_release; return 0; }
  osascript -e "tell application \"System Events\" to tell (first process whose unix id is $1) to set position of window 1 to {$pos}" >/dev/null 2>&1 || true
  # Until the move shows, so a run placing next sees it.
  for _ in 1 2 3 4 5 6 7 8 9 10; do
    [ "$(command loki windows --pid "$1" -f json | jq -r '.[0].frame | "\(.x | floor), \(.y | floor)"')" = "$pos" ] && break
    sleep 0.2
  done
  [ -n "$held" ] || { ui_lease; UI_LOCK_HELD=""; }
  echo "ok: window frame $(command loki windows --pid "$1" -f json | jq -r '.[0].frame | "\(.width | floor)x\(.height | floor) at \(.x | floor),\(.y | floor)"') (NARU_DESKTOP_SIZE ${w}x$h)"
}

# Locks are directories (mkdir is atomic; macOS has no flock): <lock>/pid is
# the holder's pid, <lock>/lease `busy` or the epoch second its lease ends. A
# dead holder's or an ended lease's lock is reclaimed; otherwise it is waited
# on for a bounded time, then the run fails naming the holder. Never pgrep: a
# pattern for a script's name also matches the waiting shell's own command line.
#
#   the input lock, /tmp/naru-desktop-ui.lock: loki() below takes it for each
#     input command and, after it, keeps it on a lease of NARU_UI_LEASE
#     seconds (default 3), renewed by the run's next input command. A run's
#     input steps that follow closely (Ctrl-G, then the line number, then
#     Return) are therefore never split by another run's, which would
#     activate another app between them: GPUI closes a prompt or menu when
#     its app is deactivated. Other runs get it in the gaps (a script's waits,
#     setup, screenshots); a waiter gives up after NARU_UI_LOCK_WAIT seconds
#     (default 300).
#   ui_lock_hold / ui_lock_release: hold the input lock with no lease, around
#     a sequence with longer gaps that must not be split (clipboard + Cmd-V,
#     another app kept frontmost on purpose)
#   audio_lock_hold / audio_lock_release  /tmp/naru-desktop-audio.lock, held
#     for a whole run by the scripts that share naru-audio (:7871) and the
#     system audio devices (desktop-live-audio-live.sh, desktop-live-hub-live.sh)
UI_LOCK=/tmp/naru-desktop-ui.lock
UI_LOCK_WAIT="${NARU_UI_LOCK_WAIT:-300}"
UI_LEASE="${NARU_UI_LEASE:-3}"
UI_LOCK_HELD=""
AUDIO_LOCK=/tmp/naru-desktop-audio.lock
AUDIO_LOCK_WAIT="${NARU_AUDIO_LOCK_WAIT:-900}"
AUDIO_LOCK_HELD=""

# lock_stale <dir> <holder> <lease>: the holder is dead, its lease has ended,
# or it died between mkdir and writing its pid (no pid file 5 s on).
lock_stale() {
  if [ -n "$2" ]; then
    ! kill -0 "$2" 2>/dev/null && return 0
    case "$3" in '' | busy | *[!0-9]*) return 1 ;; esac
    [ "$(date +%s)" -gt "$3" ]
    return
  fi
  [ -d "$1" ] && [ $(($(date +%s) - $(stat -f %m "$1" 2>/dev/null || date +%s))) -gt 5 ]
}
# lock_take <dir> <wait seconds>: takes the lock (or takes back this run's own
# lease on it), marked busy. Returns 1 (with the holder named on stderr) when
# the wait runs out; a caller inside $(...) must pass that on.
lock_take() {
  local dir=$1 end=$((SECONDS + $2)) holder lease
  until mkdir "$dir" 2>/dev/null; do
    holder=$(cat "$dir/pid" 2>/dev/null || true)
    lease=$(cat "$dir/lease" 2>/dev/null || true)
    # Changes to an existing lock happen under a second lock, re-checked
    # there, so a waiter that judged the old lock stale never removes a new
    # holder's, nor this run's lease while it renews it.
    if [ "$holder" = $$ ] || lock_stale "$dir" "$holder" "$lease"; then
      if mkdir "$dir.reclaim" 2>/dev/null; then
        if [ "$(cat "$dir/pid" 2>/dev/null || true)" = $$ ]; then
          echo busy >"$dir/lease"
          rmdir "$dir.reclaim"
          return 0
        fi
        [ "$(cat "$dir/pid" 2>/dev/null || true)" = "$holder" ] &&
          lock_stale "$dir" "$holder" "$(cat "$dir/lease" 2>/dev/null || true)" &&
          rm -rf "${dir:?}"
        rmdir "$dir.reclaim"
      else
        if lock_stale "$dir.reclaim" "" ""; then rmdir "$dir.reclaim" 2>/dev/null || true; fi
      fi
      continue
    fi
    if [ "$SECONDS" -ge "$end" ]; then
      echo "FAIL: the lock $dir is still held by pid ${holder:-?} after $2 s" >&2
      return 1
    fi
    sleep 0.05
  done
  echo busy >"$dir/lease"
  echo $$ >"$dir/pid"
}
# lock_drop <dir>: removes it if this run holds it.
lock_drop() { [ "$(cat "$1/pid" 2>/dev/null)" = $$ ] && rm -rf "${1:?}"; return 0; }
# ui_lease: after an input command, keeps the input lock UI_LEASE more seconds.
ui_lease() { [ "$(cat "$UI_LOCK/pid" 2>/dev/null)" = $$ ] && echo $(($(date +%s) + UI_LEASE)) >"$UI_LOCK/lease"; return 0; }

ui_lock_hold() { [ -n "$UI_LOCK_HELD" ] || { lock_take "$UI_LOCK" "$UI_LOCK_WAIT" && UI_LOCK_HELD=1; }; }
ui_lock_release() { [ -z "$UI_LOCK_HELD" ] || { lock_drop "$UI_LOCK"; UI_LOCK_HELD=""; }; }
audio_lock_hold() { [ -n "$AUDIO_LOCK_HELD" ] || { lock_take "$AUDIO_LOCK" "$AUDIO_LOCK_WAIT" && AUDIO_LOCK_HELD=1; }; }
audio_lock_release() { [ -z "$AUDIO_LOCK_HELD" ] || { lock_drop "$AUDIO_LOCK"; AUDIO_LOCK_HELD=""; }; }

# In-app simulated input (naru task 3003, docs/desktop.md): with
# NARU_DESKTOP_INPUT=app, loki()'s click, click-element, drag, wheel, key and
# type aimed at this run's app ($PID, or its window $W) go to the app's own
# socket (NARU_DESKTOP_INPUT_SOCKET, default $DEV/desktop-input.sock, opened
# by a debug build that scripts/dev-desktop.sh starts) through
# scripts/desktop-sim-input.py: no activation, no cursor move, no input lock.
# menu, click --relative and input aimed at another app (a native save
# panel) still take real OS input below. The socket's app must be $PID.
SIM_SOCK="${NARU_DESKTOP_INPUT_SOCKET:-$DEV/desktop-input.sock}"
SIM_CHECKED=""
sim_input() {
  local a prev="" sub=$1
  [ "${NARU_DESKTOP_INPUT:-}" = app ] && [ -n "${PID:-}" ] || return 1
  case "$sub" in click | click-element | drag | wheel | type | key) ;; *) return 1 ;; esac
  for a in "$@"; do
    case "$prev" in
      --pid) [ "$a" = "$PID" ] || return 1 ;;
      --window) [ "$a" = "${W:-}" ] || return 1 ;;
      --bundle-id) return 1 ;;
    esac
    case "$a" in --relative | --pid=* | --window=* | --bundle-id=*) return 1 ;; esac
    prev=$a
  done
  [ "$sub" = click-element ] && [ "${2:-}" != "${W:-}" ] && return 1
  if [ -z "$SIM_CHECKED" ]; then
    local got
    got=$(python3 "$ROOT/scripts/desktop-sim-input.py" "$SIM_SOCK" ping) ||
      { echo "FAIL: NARU_DESKTOP_INPUT=app but no app answers on $SIM_SOCK" >&2; exit 1; }
    [ "$got" = "$PID" ] ||
      { echo "FAIL: $SIM_SOCK is pid $got's, not this run's app ($PID)" >&2; exit 1; }
    SIM_CHECKED=1
  fi
  return 0
}

loki() {
  case "${1:-}" in
    click | click-element | drag | wheel | type | key | menu) ;;
    *) command loki "$@"; return ;;
  esac
  if sim_input "$@"; then
    python3 "$ROOT/scripts/desktop-sim-input.py" "$SIM_SOCK" "$@"
    return
  fi
  local sub=$1 a targeted="" rc=0 held=$UI_LOCK_HELD
  shift
  for a in "$@"; do
    case "$a" in --pid | --window | --bundle-id) targeted=1 ;; esac
  done
  ui_lock_hold || return 1
  if [ -n "$targeted" ] || [ "$sub" = click-element ] || [ -z "${PID:-}" ]; then
    command loki "$sub" "$@" || rc=$?
  else
    command loki "$sub" --pid "$PID" "$@" || rc=$?
  fi
  [ -n "$held" ] || { ui_lease; UI_LOCK_HELD=""; }
  return "$rc"
}

# reveal_in <pane ax id> <ax id>: wheel-scrolls the pane (window $W) until the
# element's centre sits inside the pane's frame; loki's click-element does not
# scroll, so an element below the fold "clicks" without effect. A missing
# element or pane returns at once.
reveal_in() {
  local pane=$1 id=$2 y top bottom x dy
  for _ in $(seq 40); do
    y=$(command loki find "$W" --id "$id" -f json | jq -r '.[0].frame // empty | (.y + .height / 2) | floor')
    read -r x top bottom < <(command loki find "$W" --id "$pane" -f json | jq -r '.[0].frame // empty | "\((.x + .width / 2) | floor) \(.y | floor) \((.y + .height) | floor)"') || true
    [ -n "$y" ] && [ -n "$bottom" ] || return 0
    if [ "$y" -lt $((top + 40)) ]; then dy=-250
    elif [ "$y" -gt $((bottom - 40)) ]; then dy=250
    else return 0; fi
    loki wheel --window "$W" "$x" $(((top + bottom) / 2)) "0,$dy" >/dev/null
    sleep 0.15
  done
  return 0
}
