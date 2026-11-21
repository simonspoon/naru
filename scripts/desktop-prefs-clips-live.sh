#!/usr/bin/env bash
# Live check of the native desktop app's Settings > Voice > People clip
# recorder and player (naru task 2963, docs/desktop.md). macOS only, needs
# loki, jq, python3, sox (with coreaudio), say, a display and the BlackHole 2ch
# loopback device. Expects the app already running via scripts/dev-desktop.sh
# (a debug build, which opens ONLY "BlackHole 2ch" for input and output; the dev
# env, own NARU_DEV_DIR/NARU_DEV_PORT). Never the real mic, speakers or daemon.
#
# naru-audio itself is a stub started here on 127.0.0.1:7871 (the dev daemon's
# port, which dev-desktop.sh points the app at; the run FAILs if something
# already listens there): the real daemon would need its speaker model, and
# this check is about what the app sends and plays. The stub keeps one person
# and stores the clips POSTed to it. BlackHole is shared by every run: the audio
# lock (desktop-live-lib.sh) is held from the first sound to the end.
#
# Asserts:
#   - Settings > Voice shows the stub's person; "add clip" opens the recorder;
#     "record" shows the clock, the meter and the text to read;
#   - `say -a "BlackHole 2ch"` reads that text into the loopback while recording:
#     the take appears by itself at 12 s (prefs-rec-take reads "Recorded 0:12;
#     peak level N dBFS" with N above -40) and neither warning shows;
#   - "save clip" POSTs a 16 kHz mono 16-bit WAV of 12 s (to 12.6, the capture buffer after the stop) whose peak the stub
#     measures above -40 dBFS, and the clip is listed with the length the stub measured;
#   - "play" sounds the stored clip on BlackHole (sox records the loopback:
#     peak above 0.02 within 9 s, the clip opens with about 3 s of the recorder's lead-in silence), the button reads "stop" while it plays, and
#     "stop" puts it back to "play".
# config.json is backed up first and restored on exit, whatever happens.
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-prefs-clips-live: skipped (macOS only)"; exit 0; fi
fail() { echo "FAIL: $*" >&2; exit 1; }

. "$(dirname "$0")/desktop-live-lib.sh"
case "$DEV" in
  "$HOME/.naru"|"$HOME/.naru/"*|"$HOME/.mesa"|"$HOME/.mesa/"*|"$HOME/Library/Application Support/naru"*|"$HOME/Library/Application Support/Naru"*|"$HOME/Library/Application Support/mesa"*)
    echo "FAIL: refusing NARU_DEV_DIR=$DEV (the real install's data)" >&2; exit 1 ;;
esac
CFG="$DEV/config.json"
AUDIO_PORT=7871
say -a '?' 2>&1 | grep -q 'BlackHole 2ch' || fail "no BlackHole 2ch audio device (brew install blackhole-2ch): this check never touches the real mic or speakers"
command -v sox >/dev/null || fail "no sox (brew install sox)"
command -v python3 >/dev/null || fail "no python3"
if lsof -nP -iTCP:"$AUDIO_PORT" -sTCP:LISTEN >/dev/null 2>&1; then
  fail "something already listens on :$AUDIO_PORT (the dev naru-audio port); this check starts its own stub there"
fi

PID=$(desktop_pid) || fail "naru-desktop is not running from $ROOT (scripts/dev-desktop.sh); or set NARU_DESKTOP_PID"
desktop_place "$PID"
audio_lock_hold
W=$(loki windows --title Naru --pid "$PID" -f json | jq -r '.[0].window_id // empty')
[ -n "$W" ] || fail "no window titled Naru for pid $PID"

tmp=$(mktemp -d)
had_cfg=0
[ -f "$CFG" ] && { had_cfg=1; cp -p "$CFG" "$tmp/config.json"; }
stub_pid=""
cleanup() {
  [ -n "$stub_pid" ] && kill "$stub_pid" 2>/dev/null
  if [ "$had_cfg" = 1 ]; then cp -p "$tmp/config.json" "$CFG"; else rm -f "$CFG"; fi
  rm -rf "${tmp:?}"
  audio_lock_release
  true
}
trap cleanup EXIT

# --- the stub naru-audio ----------------------------------------------------------
mkdir -p "$tmp/clips"
cat >"$tmp/stub.py" <<'PY'
import json, os, re, struct, sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

PEOPLE = "/v1/audio/speaker/people"
DIR = sys.argv[2]
state = {"next": 1, "people": [{"id": 1, "name": "Clip Tester", "owner": False, "clips": []}]}

def wav_info(b):
    """(rate, channels, bits, samples) of a PCM WAV."""
    fmt = struct.unpack_from("<HHIIHH", b, 20)
    n = struct.unpack_from("<I", b, 40)[0]
    return fmt[2], fmt[1], fmt[5], b[44:44 + n]

class H(BaseHTTPRequestHandler):
    def log_message(self, *a): pass
    def send(self, code, body=b"", kind="application/json"):
        self.send_response(code)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)
    def js(self, code, obj): self.send(code, json.dumps(obj).encode())
    def body(self):
        n = int(self.headers.get("Content-Length") or 0)
        return self.rfile.read(n)
    def do_GET(self):
        if self.path == PEOPLE:
            return self.js(200, {"model": "stub", "people": state["people"]})
        m = re.fullmatch(PEOPLE + r"/(\d+)/clips/(\d+)/audio", self.path)
        if m:
            f = os.path.join(DIR, "clip-%s.wav" % m.group(2))
            if os.path.exists(f):
                return self.send(200, open(f, "rb").read(), "audio/wav")
        self.js(404, {"error": {"message": "no such route"}})
    def do_POST(self):
        b = self.body()
        m = re.fullmatch(PEOPLE + r"/(\d+)/clips", self.path)
        if m:
            at = b.find(b"RIFF")
            if at < 0:
                return self.js(422, {"error": {"message": "no wav"}})
            wav = b[at:]
            rate, ch, bits, data = wav_info(wav)
            state["next"] += 1
            cid = state["next"]
            open(os.path.join(DIR, "clip-%d.wav" % cid), "wb").write(wav)
            samples = struct.unpack("<%dh" % (len(data) // 2), data[: len(data) // 2 * 2])
            peak = max((abs(s) for s in samples), default=0)
            json.dump({"rate": rate, "channels": ch, "bits": bits, "seconds": len(samples) / rate,
                       "peak": peak / 32768.0}, open(os.path.join(DIR, "clip-%d.json" % cid), "w"))
            for p in state["people"]:
                if p["id"] == int(m.group(1)):
                    p["clips"].append({"id": cid, "created_at": 1700000000, "seconds": len(samples) / rate, "has_audio": True})
            return self.js(201, {"id": cid})
        self.js(404, {"error": {"message": "no such route"}})
    def do_DELETE(self): self.js(200, {"deleted": True})

ThreadingHTTPServer(("127.0.0.1", int(sys.argv[1])), H).serve_forever()
PY
python3 "$tmp/stub.py" "$AUDIO_PORT" "$tmp/clips" &
stub_pid=$!
for _ in $(seq 40); do curl -s "http://127.0.0.1:$AUDIO_PORT/v1/audio/speaker/people" >/dev/null 2>&1 && break; sleep 0.1; done
curl -s "http://127.0.0.1:$AUDIO_PORT/v1/audio/speaker/people" | jq -e '.people[0].id == 1' >/dev/null || fail "the stub naru-audio did not come up on :$AUDIO_PORT"
echo "ok: stub naru-audio on :$AUDIO_PORT"

loki tree "$W" --depth 1 -f json >/dev/null   # the throwaway query
sleep 1

has_element() { [ -n "$(loki find "$W" --id "$1" -f json | jq -r '.[0].identifier // empty')" ]; }
# reveal <ax id>: wheel-scrolls the Settings pane until the element sits inside
# the window (an offscreen element "clicks" without effect).
reveal() {
  local fr wr y wy wh dy
  case "$1" in prefs-*) ;; *) return 0 ;; esac
  for _ in $(seq 40); do
    fr=$(loki find "$W" --id "$1" -f json | jq -r '.[0].frame | "\(.y|floor)"')
    wr=$(loki windows --title Naru --pid "$PID" -f json | jq -r '.[0].frame | "\(.x|floor) \(.y|floor) \(.height|floor)"')
    set -- "$1" "$fr" $wr
    y=$2 wx=$3 wy=$4 wh=$5
    if [ "$y" -lt $((wy + 175)) ]; then dy=-250
    elif [ "$y" -gt $((wy + wh - 70)) ]; then dy=250
    else return 0; fi
    loki wheel --window "$W" $((wx + 700)) $((wy + 400)) "0,$dy" >/dev/null
    sleep 0.15
  done
  return 0
}
click() {
  for _ in 1 2 3 4 5 6 7 8 9 10; do
    if has_element "$1"; then
      reveal "$1"
      loki click-element "$W" --id "$1" >/dev/null && return 0
    fi
    sleep 0.5
  done
  fail "no element $1"
}
label() { loki find "$W" --id "$1" -f json | jq -r '.[0].title // empty'; }
shot() { loki screenshot --window "$W" -o "${2:-/tmp/desktop-prefs-clips-live-fail-$$.png}" >/dev/null 2>&1 && echo "screenshot: ${2:-/tmp/desktop-prefs-clips-live-fail-$$.png}" >&2; true; }
wait_for() {
  local secs=$1 what=$2; shift 2
  local n=$((secs * 4))
  for _ in $(seq "$n"); do
    "$@" && return 0
    sleep 0.25
  done
  shot "$what"
  fail "$what (not within ${secs} s)"
}
label_is() { [ "$(label "$1")" = "$2" ]; }
gone() { ! has_element "$1"; }

# --- 1. the recorder -----------------------------------------------------------------
click nav-settings
click settings-tab-voice
wait_for 15 "the stub's person in the People section" has_element prefs-person-1
echo "ok: Settings > Voice lists the person"
click prefs-person-1-add-clip
wait_for 5 "the recorder's record button" has_element prefs-rec-start
click prefs-rec-start
wait_for 5 "the clock" has_element prefs-rec-clock
wait_for 5 "the meter" has_element prefs-rec-meter
wait_for 5 "the text to read" has_element prefs-rec-script
echo "ok: recording shows the clock, the meter and the text"
# The loopback hears the text read aloud (~10 s); the take ends by itself at 12 s.
say -a "BlackHole 2ch" -r 150 "Every morning I make coffee and look over the day ahead. Some days are quiet, with a few messages and a walk at lunch." &
say_pid=$!
wait_for 25 "the take (auto-stop at 12 s)" has_element prefs-rec-take
wait "$say_pid" 2>/dev/null || true
take=$(label prefs-rec-take)
echo "take: $take"
case "$take" in "Recorded 0:12; peak level "*) ;; *) fail "unexpected take line: $take" ;; esac
peak=$(echo "$take" | sed -n 's/.*peak level \(-\{0,1\}[0-9]*\) dBFS.*/\1/p')
[ -n "$peak" ] && [ "$peak" -gt -40 ] || fail "the take's peak $peak dBFS is not above -40 (BlackHole heard nothing?)"
has_element prefs-rec-silent && fail "the silent warning shows on a loud take"
has_element prefs-rec-short && fail "the short warning shows on a 12 s take"
echo "ok: take of 12 s, peak $peak dBFS, no warnings"
# The window with the finished take, for the record.
shot take "${NARU_CLIPS_SHOT:-/tmp/desktop-prefs-clips.png}"

# --- 2. save ----------------------------------------------------------------------------
click prefs-rec-save
clip_id=""
find_clip() {
  clip_id=$(curl -s "http://127.0.0.1:$AUDIO_PORT/v1/audio/speaker/people" | jq -r '.people[0].clips[0].id // empty')
  [ -n "$clip_id" ]
}
wait_for 10 "the stub to hold the uploaded clip" find_clip
info="$tmp/clips/clip-$clip_id.json"
[ "$(jq -r '"\(.rate) \(.channels) \(.bits)"' "$info")" = "16000 1 16" ] || fail "uploaded WAV is not 16 kHz mono 16-bit: $(cat "$info")"
jq -e '.seconds >= 11.9 and .seconds <= 12.6 and .peak > 0.01' "$info" >/dev/null || fail "uploaded WAV is not a loud 12 s clip: $(cat "$info")"
echo "ok: the stub got a 16 kHz mono 16-bit WAV: $(jq -c . "$info")"
wait_for 10 "the clip listed" has_element "prefs-clip-1-$clip_id"
want=$(jq -r '"\(.seconds * 10 | round / 10) s"' "$info")
case "$(label "prefs-clip-1-$clip_id")" in *"· $want") ;; *) fail "clip line '$(label "prefs-clip-1-$clip_id")' does not end with '· $want'" ;; esac
wait_for 5 "the recorder closed" gone prefs-rec-save
echo "ok: the clip is listed ($(label "prefs-clip-1-$clip_id")) and the recorder closed"

# --- 3. play -----------------------------------------------------------------------------
click "prefs-clip-1-$clip_id-play"
# After the click (which may wait for the input lock): the 12 s clip is sounding.
sox -q -t coreaudio "BlackHole 2ch" "$tmp/heard.wav" trim 0 9 2>/dev/null &
sox_pid=$!
wait_for 5 "the button to read stop while playing" label_is "prefs-clip-1-$clip_id-play" stop
wait "$sox_pid" 2>/dev/null || true
heard=$(sox "$tmp/heard.wav" -n stat 2>&1 | sed -n 's/^Maximum amplitude: *//p')
[ -n "$heard" ] || fail "sox heard no file from BlackHole"
awk -v h="$heard" 'BEGIN { exit !(h > 0.02) }' || fail "the loopback heard peak $heard (<= 0.02): nothing was played"
echo "ok: play sounded on BlackHole (peak $heard), button reads stop"
click "prefs-clip-1-$clip_id-play"
wait_for 5 "the button to read play after stop" label_is "prefs-clip-1-$clip_id-play" play
echo "ok: stop cut the playback"

echo "desktop-prefs-clips-live: PASS"
