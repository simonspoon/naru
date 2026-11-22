#!/usr/bin/env bash
# Live check of the native desktop app's Chat panel (naru task 2987,
# docs/desktop.md "The Chat panel"). macOS only, needs loki, curl and a display.
# Expects the app already running via scripts/dev-desktop.sh (the dev env,
# ~/.naru-dev) and the dev serve on :7771. Never the real install. No audio
# device is opened and no microphone is read.
#
# Starts a throwaway session (`naru live start --no-agent`), posts 40 turns so
# the transcript overflows, opens the Chat dock panel and asserts:
#   - the newest turn is on screen inside the transcript (`live-turns`);
#   - a wheel scroll up shows "Jump to latest"; one more Naru turn makes it
#     read "Jump to latest (1 new)"; clicking it brings the newest turn into view;
#   - with the pointer away the composer (`live-input`) is hidden, a click in
#     the chat's bottom strip shows it, and it hides again about 1 s after the
#     pointer goes away (loki has no bare mouse move: a click moves it);
#   - the Auto/Draft switch (`live-auto-send`) flips its label and the layout
#     file remembers Draft (`panels.liveAutoSend` false), and Auto removes it;
#   - a PNG on the clipboard pasted with cmd+v into the focused composer stages
#     a chip (`live-staged-image`), and the turn sent with it carries the
#     picture (`image_path`, a PNG at /api/live/turns/<id>/ink) and clears the
#     chip (the person's clipboard text is saved and restored; skipped when it
#     holds an image or files);
#   - Attach opens an open panel; a JPEG picked there stages a chip and the
#     turn sent with no words carries it as a PNG.
# NARU_CHAT_SHOT=<path> keeps a window screenshot of the chat at the end.
# The session ends on exit; the Auto/Draft switch is put back to Auto.
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-chat-live: skipped (macOS only)"; exit 0; fi
fail() { echo "FAIL: $*" >&2; exit 1; }

. "$(dirname "$0")/desktop-live-lib.sh"
[ "$((10#$PORT))" != 7777 ] || fail "refusing port 7777 (the real install's)"
case "$DEV" in
  "$HOME/.naru"|"$HOME/.naru/"*|"$HOME/.mesa"|"$HOME/.mesa/"*|"$HOME/Library/Application Support/naru"*|"$HOME/Library/Application Support/Naru"*|"$HOME/Library/Application Support/mesa"*)
    echo "FAIL: refusing NARU_DEV_DIR=$DEV (the real install's data)" >&2; exit 1 ;;
esac
naru_dev() { NARU_HOME="$DEV" NARU_DB="$DEV/naru.db" naru "$@"; }
SERVE="http://127.0.0.1:$PORT"
LAYOUT="$DEV/desktop/layout.json"

PID=$(desktop_pid) || fail "naru-desktop is not running from $ROOT (scripts/dev-desktop.sh); or set NARU_DESKTOP_PID"
desktop_place "$PID"
W=$(loki windows --title Naru --pid "$PID" -f json | jq -r '.[0].window_id // empty')
[ -n "$W" ] || fail "no window titled Naru for pid $PID"

tmp=""
started=""
CLIP_PREV=""
CLIP_SAVED=""
restore() { if [ -s "$CLIP_PREV" ]; then pbcopy <"$CLIP_PREV"; else osascript -e 'set the clipboard to ""' >/dev/null; fi; }
cleanup() {
  [ -n "$CLIP_SAVED" ] && restore
  # Put Auto back if a failure left Draft on.
  if [ "$(title live-auto-send 2>/dev/null)" = Draft ]; then click live-auto-send >/dev/null 2>&1 || true; fi
  [ -n "$started" ] && naru_dev live stop >/dev/null 2>&1
  [ -n "$tmp" ] && rm -rf "${tmp:?}"
  true
}
trap cleanup EXIT
tmp=$(mktemp -d)

# frame <id>: "x y w h" of the first element with that AX id; title <id>: its label.
frame() { loki find "$W" --id "$1" -f json | jq -r '.[0].frame // empty | "\(.x) \(.y) \(.width) \(.height)"'; }
title() { loki find "$W" --id "$1" -f json | jq -r '.[0].title // empty'; }
has_element() { [ -n "$(loki find "$W" --id "$1" -f json | jq -r '.[0].identifier // empty')" ]; }
gone() { ! has_element "$1"; }
wait_for() {
  local secs=$1 what=$2; shift 2
  for _ in $(seq 1 $((secs * 2))); do "$@" && return 0; sleep 0.5; done
  fail "timed out after ${secs}s waiting for $what"
}
# at_pt <x> <y>: a real click, the only way loki moves the pointer.
at_pt() { loki click --pid "$PID" "$1" "$2" >/dev/null; }
click() {
  local x y w h
  wait_for 10 "$1" has_element "$1"
  read -r x y w h <<<"$(frame "$1")"
  at_pt "$(python3 -c "print(int($x + $w / 2))")" "$(python3 -c "print(int($y + $h / 2))")"
}
# in_transcript <turn id>: the turn's frame lies inside the transcript's.
in_transcript() {
  local t l
  t=$(frame live-turns); l=$(frame "live-turn-$1")
  [ -n "$t" ] && [ -n "$l" ] || return 1
  python3 - "$t" "$l" <<'PY'
import sys
tx, ty, tw, th = map(float, sys.argv[1].split())
lx, ly, lw, lh = map(float, sys.argv[2].split())
sys.exit(0 if ly >= ty - 1 and ly + lh <= ty + th + 1 and lx >= tx - 1 else 1)
PY
}
last_turn() { curl -fsS "$SERVE/api/live" | jq -r '.turns | last | .id'; }
last_user_image_turn() {
  curl -fsS "$SERVE/api/live" | jq -r '[.turns[] | select(.role == "user" and .image_path != null)] | last | .id // empty'
}
# chat_point <fraction of the panel's height>: a point inside the Chat panel.
chat_point() {
  local x y w h
  read -r x y w h <<<"$(frame dock-panel-chat)"
  python3 -c "print(int($x + $w / 2), int($y + $h * $1))"
}
# away: pointer to the top of the transcript, far above the bottom strip (a
# click there only focuses the transcript; the header row holds End).
away() { local x y w h; read -r x y w h <<<"$(frame live-turns)"; at_pt "$(python3 -c "print(int($x + $w / 2))")" "$(python3 -c "print(int($y + 12))")"; }
# strip: pointer into the bottom strip of the chat body.
strip() { local x y w h; read -r x y w h <<<"$(frame dock-panel-chat)"; at_pt "$(python3 -c "print(int($x + $w / 2))")" "$(python3 -c "print(int($y + $h - 20))")"; }

[ "$(naru_dev live status | jq -r '.id // empty')" = "" ] || fail "a live session is already running on the dev db; end it first"
started=1
sid=$(naru_dev live start --no-agent | jq -r '.id')
[ -n "$sid" ] || fail "could not start the throwaway live session"
echo "ok: started live session $sid"

# 40 turns, alternating the person and Naru, so the transcript overflows.
for i in $(seq 1 40); do
  if [ $((i % 2)) = 1 ]; then
    curl -fsS -X POST "$SERVE/api/live/utterance" -H 'Content-Type: application/json' \
      -d "{\"text\":\"chat check turn $i from the person, with enough words to wrap a line or two in a narrow panel\"}" >/dev/null
  else
    naru_dev live say --quiet "chat check turn $i from naru, with enough words to wrap a line or two in a narrow panel" >/dev/null
  fi
done
echo "ok: posted 40 turns"

has_element dock-panel-chat || click layout-talk
wait_for 15 "the Chat panel" has_element dock-panel-chat
wait_for 15 "the transcript" has_element live-turns
last=$(last_turn)
wait_for 15 "the newest turn ($last) on screen" in_transcript "$last"
echo "ok: the transcript is bounded and shows the newest turn"

# ---- scrolled away: the pill ----
has_element live-jump-latest && fail "the pill shows at the bottom"
read -r x y w h <<<"$(frame live-turns)"
cx=$(python3 -c "print(int($x + $w / 2))"); cy=$(python3 -c "print(int($y + $h / 2))")
loki wheel --pid "$PID" "$cx" "$cy" 0,-1500 >/dev/null
wait_for 10 "the pill" has_element live-jump-latest
[ "$(title live-jump-latest)" = "Jump to latest" ] || fail "the pill reads '$(title live-jump-latest)'"
in_transcript "$last" && fail "the newest turn is still on screen after scrolling up"
echo "ok: a wheel scroll up shows the pill, away from the newest turn"
naru_dev live say --quiet "a turn that arrives while you are scrolled away" >/dev/null
pill_is_new() { [ "$(title live-jump-latest)" = "Jump to latest (1 new)" ]; }
wait_for 15 "the pill to count one new turn" pill_is_new
echo "ok: the pill reads (1 new)"
click live-jump-latest
last=$(last_turn)
wait_for 10 "the newest turn ($last) on screen" in_transcript "$last"
wait_for 5 "the pill to go" gone live-jump-latest
echo "ok: the pill jumped to the newest turn and following resumed"

# ---- the composer reveals itself ----
away
sleep 1.5
gone live-input || fail "the composer is shown with the pointer away and nothing typed"
echo "ok: the composer is hidden with the pointer away"
strip
wait_for 5 "the composer in the bottom strip" has_element live-input
echo "ok: the pointer in the bottom strip shows the composer"
# Timed rather than sampled: a loki click and find take ~0.3-0.5 s each, so a
# fixed sleep then a look can land past the 1 s delay.
t0=$(python3 -c 'import time; print(time.time())')
away
wait_for 5 "the composer to hide about a second after the pointer left" gone live-input
held=$(python3 -c "import time; print(round(time.time() - $t0, 2))")
python3 -c "import sys; sys.exit(0 if 0.8 <= $held <= 4.5 else 1)" \
  || fail "the composer hid ${held}s after the pointer left, not about 1 s"
echo "ok: the composer hides after the delay (${held}s)"

# ---- Auto / Draft ----
strip
wait_for 5 "the composer" has_element live-auto-send
[ "$(title live-auto-send)" = Auto ] || fail "the switch reads '$(title live-auto-send)', not Auto (a Draft left over?)"
click live-auto-send
draft_on() { [ "$(title live-auto-send)" = Draft ]; }
wait_for 5 "Draft" draft_on
saved_draft() { [ "$(jq -r '.panels | if has("liveAutoSend") then .liveAutoSend else "absent" end' "$LAYOUT")" = false ]; }
wait_for 5 "the layout file to remember Draft" saved_draft
echo "ok: the switch reads Draft and the layout file remembers it"
click live-auto-send
auto_on() { [ "$(title live-auto-send)" = Auto ]; }
wait_for 5 "Auto" auto_on
saved_auto() { [ "$(jq -r '.panels | if has("liveAutoSend") then .liveAutoSend else "absent" end' "$LAYOUT")" = absent ]; }
wait_for 5 "the layout file to forget Draft" saved_auto
echo "ok: back to Auto, the layout file holds nothing"

# ---- a pasted picture ----
if osascript -e 'clipboard info' | grep -Eq 'PNGf|TIFF|furl|JPEG'; then
  echo "skip: the clipboard holds an image or files; not pasting"
else
  CLIP_PREV="$tmp/clip.txt"
  pbpaste >"$CLIP_PREV" 2>/dev/null || true
  base64 -D >"$tmp/pixel.png" <<<'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGP4z8DwHwAFAAH/q842iQAAAABJRU5ErkJggg=='
  sips -z 60 60 "$tmp/pixel.png" >/dev/null
  osascript -e "set the clipboard to (read (POSIX file \"$tmp/pixel.png\") as «class PNGf»)"
  CLIP_SAVED=1
  strip
  click live-input
  loki key --window "$W" cmd+v >/dev/null
  wait_for 5 "the staged chip" has_element live-staged-image
  has_element live-staged-image-remove || fail "no x on the chip"
  restore; CLIP_SAVED=""
  echo "ok: cmd+v staged the picture as a chip"
  prev=$(last_user_image_turn)
  loki type --window "$W" "chat picture check" >/dev/null
  click live-send
  newer_image_turn() { local t; t=$(last_user_image_turn); [ -n "$t" ] && [ "$t" != "$prev" ]; }
  wait_for 10 "the turn with the picture" newer_image_turn
  turn=$(last_user_image_turn)
  curl -fsS "$SERVE/api/live/turns/$turn/ink" -o "$tmp/sent.png"
  [ "$(head -c 4 "$tmp/sent.png" | tail -c 3)" = PNG ] || fail "turn $turn's picture is not a PNG"
  wait_for 5 "the chip to clear" gone live-staged-image
  echo "ok: the sent turn $turn carries the picture and the chip is gone"
fi

# ---- a picture through the Attach picker (a JPEG: re-encoded to PNG) ----
# path_panel <path>: waits for the app's open panel, goes to <path> (Go to
# Folder) and confirms.
path_panel() {
  local panel=""
  for _ in $(seq 20); do
    panel=$(loki windows --pid "$PID" -f json | jq -r '[.[] | select(.title != "Naru")][0].window_id // empty')
    [ -n "$panel" ] && break
    sleep 0.25
  done
  [ -n "$panel" ] || fail "no open panel"
  sleep 0.5
  loki key cmd+shift+g >/dev/null
  sleep 1
  loki type "$1" >/dev/null
  sleep 0.7
  loki key return >/dev/null
  sleep 1
  # Some macOS versions open a full file path at the first Return; a second
  # one then would reach the composer and send.
  panel=$(loki windows --pid "$PID" -f json | jq -r '[.[] | select(.title != "Naru")][0].window_id // empty')
  [ -z "$panel" ] || loki key return >/dev/null
}
base64 -D >"$tmp/dot.png" <<<'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGP4z8DwHwAFAAH/q842iQAAAABJRU5ErkJggg=='
sips -z 60 60 -s format jpeg "$tmp/dot.png" --out "$tmp/attach.jpg" >/dev/null
strip
click live-attach
path_panel "$tmp/attach.jpg"
wait_for 10 "the staged chip from the picker" has_element live-staged-image
echo "ok: Attach staged a JPEG as a picture"
prev=$(last_user_image_turn)
strip
click live-send
newer_attached() { local t; t=$(last_user_image_turn); [ -n "$t" ] && [ "$t" != "$prev" ]; }
wait_for 10 "the turn with the attached picture" newer_attached
turn=$(last_user_image_turn)
curl -fsS "$SERVE/api/live/turns/$turn/ink" -o "$tmp/attached.png"
[ "$(head -c 4 "$tmp/attached.png" | tail -c 3)" = PNG ] || fail "turn $turn's picture is not a PNG"
wait_for 5 "the chip to clear" gone live-staged-image
echo "ok: the sent turn $turn carries the attached picture (empty text) and the chip is gone"

if [ -n "${NARU_CHAT_SHOT:-}" ]; then
  loki screenshot --window "$W" -o "$NARU_CHAT_SHOT" >/dev/null
  echo "ok: screenshot $NARU_CHAT_SHOT"
fi
echo "PASS: desktop chat panel"
