#!/usr/bin/env bash
# Live check of the native desktop app's Voice tab speech tools (naru task
# 2963, docs/desktop.md): the voice test, adding / exporting / importing a
# cloned voice and the voice design panel. macOS only, needs loki, jq, python3,
# a display and the BlackHole 2ch loopback device. Expects the app already
# running via scripts/dev-desktop.sh with its own audio address:
#
#   NARU_DEV_DIR=~/.naru-dev-2963-voices NARU_DEV_PORT=7785 \
#   NARU_AUDIO_URL=http://127.0.0.1:7786 scripts/dev-desktop.sh
#
# (the address is $NARU_VOICES_AUDIO_PORT, default NARU_DEV_PORT+1). The audio
# daemon is a loopback stub started here (models, voices, the multipart add, the
# export, speech as a minute-long tone, or 0.4 s for the voice af_short and for a design take), so the clone and design requests are exact and
# no speech model is needed; the app's debug build plays it to BlackHole 2ch
# only, never the real speakers. Runs in parallel with other worktrees' runs:
# own NARU_DEV_DIR/NARU_DEV_PORT, input serialized by desktop-live-lib.sh. Never
# the real install.
#
# Asserts, on the Voice tab at 1440x900:
#   - the test button reads test, then stop while the sample sounds (the stub
#     saw the drafted voice, af_heart, nothing saved), stop again silences it,
#     and a sample played to its end goes back to test by itself;
#   - a clone (name, clip path, transcript) reaches the stub as a multipart add
#     for the model in force, its note says it can be picked, the voice shows
#     in the voice choices and as an export button;
#   - export writes <voice>.naru-voice.json to the downloads folder (the live
#     check removes it), never over an existing file;
#   - a voice file read from a path is imported under another name, and one for
#     another model is refused before any request;
#   - the design panel auditions (the description as instructions, a short
#     line, sounding), keeps (the reference script), re-rolls and saves the
#     reference script as the clone's transcript.
# config.json is backed up first and restored on exit, and must not have changed.
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-prefs-voices-live: skipped (macOS only)"; exit 0; fi
fail() { echo "FAIL: $*" >&2; exit 1; }

. "$(dirname "$0")/desktop-live-lib.sh"
CFG="$DEV/config.json"
AUDIO_PORT="${NARU_VOICES_AUDIO_PORT:-$((PORT + 1))}"
[ "$AUDIO_PORT" != 7870 ] && [ "$AUDIO_PORT" != 7777 ] || fail "refusing audio port $AUDIO_PORT (the real install's)"
case "$DEV" in
  "$HOME/.naru"|"$HOME/.naru/"*|"$HOME/.mesa"|"$HOME/.mesa/"*|"$HOME/Library/Application Support/naru"*|"$HOME/Library/Application Support/Naru"*|"$HOME/Library/Application Support/mesa"*)
    echo "FAIL: refusing NARU_DEV_DIR=$DEV (the real install's data)" >&2; exit 1 ;;
esac
say -a '?' 2>&1 | grep -q 'BlackHole 2ch' || fail "no BlackHole 2ch audio device (brew install blackhole-2ch): this check never plays to the real speakers"
PID=$(desktop_pid) || fail "naru-desktop is not running from $ROOT (scripts/dev-desktop.sh); or set NARU_DESKTOP_PID"
ps eww -p "$PID" 2>/dev/null | tr ' ' '\n' | grep -qx "NARU_AUDIO_URL=http://127.0.0.1:$AUDIO_PORT" ||
  fail "the app (pid $PID) was not started with NARU_AUDIO_URL=http://127.0.0.1:$AUDIO_PORT (see the header)"
desktop_place "$PID"
W=$(loki windows --title Naru --pid "$PID" -f json | jq -r '.[0].window_id // empty')
[ -n "$W" ] || fail "no window titled Naru for pid $PID"

tmp=$(mktemp -d)
had_cfg=0
[ -f "$CFG" ] && { had_cfg=1; cp -p "$CFG" "$tmp/config.json"; }
stub_pid=""
# Where the app exports to: its NARU_DOWNLOADS_DIR, else the real ~/Downloads
# (only the files this run made are removed). Start the app with
# NARU_DOWNLOADS_DIR=$NARU_DEV_DIR/downloads to keep the check off it.
DOWNLOADS=$(ps eww -p "$PID" 2>/dev/null | tr ' ' '\n' | sed -n 's/^NARU_DOWNLOADS_DIR=//p' | head -1)
DOWNLOADS="${DOWNLOADS:-$HOME/Downloads}"
exports=()
cleanup() {
  [ -n "$stub_pid" ] && kill "$stub_pid" 2>/dev/null
  for f in "${exports[@]:-}"; do [ -n "$f" ] && rm -f -- "$f"; done
  if [ "$had_cfg" = 1 ]; then cp -p "$tmp/config.json" "$CFG"; else rm -f "$CFG"; fi
  rm -rf "${tmp:?}"
  true
}
trap cleanup EXIT

# --- the stub naru-audio --------------------------------------------------------
cat >"$tmp/stub.py" <<'PY'
import json, math, struct, sys, threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

port, log = int(sys.argv[1]), sys.argv[2]
cloned = {}
lock = threading.Lock()

def wav(seconds, rate=24000):
    n = int(seconds * rate)
    pcm = b"".join(struct.pack("<h", int(3000 * math.sin(i * 0.12))) for i in range(n))
    head = b"RIFF" + struct.pack("<I", 36 + len(pcm)) + b"WAVEfmt " + struct.pack("<IHHIIHH", 16, 1, 1, rate, rate * 2, 2, 16)
    return head + b"data" + struct.pack("<I", len(pcm)) + pcm

TONE = wav(60.0)
SHORT = wav(0.4)

def field(body, name):
    key = b'name="' + name.encode() + b'"\r\n\r\n'
    at = body.find(key)
    if at < 0:
        return ""
    at += len(key)
    return body[at:body.find(b"\r\n--", at)].decode("utf-8", "replace")

class H(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.0"
    def log_message(self, *a):
        pass
    def send(self, status, kind, body):
        self.send_response(status)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)
    def js(self, status, value):
        self.send(status, "application/json", json.dumps(value).encode())
    def go(self, method):
        n = int(self.headers.get("Content-Length") or 0)
        body = self.rfile.read(n) if n else b""
        route, _, query = self.path.partition("?")
        fields = {k: field(body, k) for k in ("name", "text", "model")} if route == "/v1/audio/voices" and method == "POST" else {}
        with lock:
            with open(log, "a") as f:
                f.write(json.dumps({"method": method, "path": self.path, "fields": fields, "body": body.decode("utf-8", "replace")[:4000]}) + "\n")
        if method == "GET" and route == "/v1/models":
            data = [{"id": "kokoro", "x_kind": "tts", "x_default": False}, {"id": "tiny", "x_kind": "stt"},
                    {"id": "qwen", "x_kind": "tts", "x_default": True, "x_clone": True,
                     "x_clone_requires_transcript": True, "x_instruct": True}]
            return self.js(200, {"data": data})
        if route == "/v1/audio/voices" and method == "GET":
            model = query[len("model="):] if query.startswith("model=") else ""
            voices = [{"id": "af_heart", "cloned": False}]
            if model in ("", "qwen"):
                with lock:
                    voices += [{"id": k, "cloned": True} for k in cloned]
            return self.js(200, {"voices": voices})
        if route == "/v1/audio/voices" and method == "POST":
            name = field(body, "name")
            with lock:
                if name in cloned:
                    return self.js(409, {"error": {"message": "voice exists"}})
                cloned[name] = field(body, "text")
            return self.js(201, {"id": name, "duration": 7.5})
        if route.startswith("/v1/audio/voices/") and method == "GET":
            name = route.rsplit("/", 1)[1]
            with lock:
                text = cloned.get(name)
            if text is None:
                return self.js(404, {"error": {"message": "no such voice"}})
            import base64
            return self.js(200, {"name": name, "text": text, "model": "qwen",
                                 "wav_base64": base64.b64encode(SHORT).decode()})
        if route == "/v1/audio/speech" and method == "POST":
            try:
                ask = json.loads(body.decode("utf-8", "replace"))
            except ValueError:
                ask = {}
            # af_short and a designed take end by themselves; any other voice sounds for a minute.
            short = ask.get("voice") == "af_short" or "instructions" in ask
            return self.send(200, "audio/wav", SHORT if short else TONE)
        self.js(404, {"error": {"message": "no such route"}})
    def do_GET(self):
        self.go("GET")
    def do_POST(self):
        self.go("POST")

ThreadingHTTPServer(("127.0.0.1", port), H).serve_forever()
PY
: >"$tmp/log.jsonl"
lsof -i ":$AUDIO_PORT" -sTCP:LISTEN >/dev/null 2>&1 && fail "port $AUDIO_PORT is already taken (set NARU_VOICES_AUDIO_PORT)"
python3 -I "$tmp/stub.py" "$AUDIO_PORT" "$tmp/log.jsonl" &
stub_pid=$!
for _ in $(seq 40); do curl -s -m 1 "http://127.0.0.1:$AUDIO_PORT/v1/models" >/dev/null && break; sleep 0.25; done
curl -s -m 1 "http://127.0.0.1:$AUDIO_PORT/v1/models" >/dev/null || fail "the stub did not start"
: >"$tmp/log.jsonl"
requests() { jq -s -c --arg m "$1" --arg p "$2" '[.[] | select(.method == $m and (.path | split("?")[0]) == $p)]' "$tmp/log.jsonl"; }
count() { requests "$1" "$2" | jq 'length'; }

loki tree "$W" --depth 1 -f json >/dev/null   # the throwaway query
sleep 1

has_element() { [ -n "$(loki find "$W" --id "$1" -f json | jq -r '.[0].identifier // empty')" ]; }
no_element() { ! has_element "$1"; }
reveal() {
  local fr wr y wy wh dy
  case "$1" in prefs-*) ;; *) return 0 ;; esac
  for _ in $(seq 60); do
    fr=$(loki find "$W" --id "$1" -f json | jq -r '.[0].frame | "\(.y|floor)"')
    wr=$(loki windows --title Naru --pid "$PID" -f json | jq -r '.[0].frame | "\(.x|floor) \(.y|floor) \(.height|floor)"')
    set -- "$1" "$fr" $wr
    y=$2 wx=$3 wy=$4 wh=$5
    if [ "$y" -lt $((wy + 175)) ]; then dy=-250
    elif [ "$y" -gt $((wy + wh - 90)) ]; then dy=250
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
shot() { loki screenshot --window "$W" -o "/tmp/desktop-prefs-voices-live-fail-$$.png" >/dev/null 2>&1 && echo "screenshot: /tmp/desktop-prefs-voices-live-fail-$$.png" >&2; true; }
wait_for() {
  local secs=$1 what=$2; shift 2
  local n=$((secs * 4))
  for _ in $(seq "$n"); do
    "$@" && return 0
    sleep 0.25
  done
  shot
  fail "$what (not within ${secs} s)"
}
label_is() { [ "$(label "$1")" = "$2" ]; }
label_has() { case "$(label "$1")" in *"$2"*) return 0 ;; *) return 1 ;; esac; }
type_into() { click "$1"; loki key --window "$W" cmd+a >/dev/null; loki key --window "$W" backspace >/dev/null; loki type --window "$W" "$2" >/dev/null; }
count_is() { [ "$(count "$1" "$2")" = "$3" ]; }

# --- open the Voice tab -------------------------------------------------------------
click nav-settings
click settings-tab-voice
wait_for 30 "the speech test button" has_element prefs-speech-test
wait_for 30 "the clone form (the stub's default model clones)" has_element prefs-clone-add
echo "ok: the Voice tab shows the test button and the clone form"

# --- 1. the voice test --------------------------------------------------------------
type_into prefs-speech-voice "af_heart"
click prefs-speech-test
wait_for 15 "the test button to read stop while the sample sounds" label_is prefs-speech-test "stop"
count_is POST /v1/audio/speech 1 || fail "expected one speech request"
spoke=$(requests POST /v1/audio/speech | jq -r '.[0].body | fromjson | "\(.voice)|\(.model)|\(.input | length > 20)"')
[ "$spoke" = "af_heart|default|true" ] || fail "the sample asked for '$spoke'"
no_element prefs-speech-test-error || fail "the test reported an error: $(label prefs-speech-test-error)"
echo "ok: the test sounds the drafted voice (stub saw $spoke)"
# A click that lands while another run holds the screen may not register: press
# again only while the button still reads stop.
for _ in 1 2 3 4; do
  label_is prefs-speech-test "stop" || break
  click prefs-speech-test
  for _ in 1 2 3 4 5 6 7 8; do label_is prefs-speech-test "stop" || break; sleep 0.25; done
done
wait_for 5 "stop to silence the sample" label_is prefs-speech-test "test"
echo "ok: pressing it again stops it"
type_into prefs-speech-voice "af_short"
click prefs-speech-test
wait_for 15 "a short sample to be asked for" count_is POST /v1/audio/speech 2
wait_for 15 "a sample played to its end to read test again" label_is prefs-speech-test "test"
no_element prefs-speech-test-error || fail "the test reported an error: $(label prefs-speech-test-error)"
echo "ok: a sample played to its end goes back to test by itself"

# --- 2. clone, then export -------------------------------------------------------------
cname="live_c_$$"
printf 'RIFF....WAVE-live-check-clip' >"$tmp/clip.wav"
type_into prefs-clone-name "$cname"
type_into prefs-clone-path "$tmp/clip.wav"
type_into prefs-clone-text "hello from the live check"
click prefs-clone-add
wait_for 15 "the clone's note" has_element prefs-clone-note
label_has prefs-clone-note "Added “$cname”" || fail "clone note: $(label prefs-clone-note)"
label_has prefs-clone-note "pick it in the voice list" || fail "clone note: $(label prefs-clone-note)"
added=$(requests POST /v1/audio/voices | jq -r '.[0].fields | "\(.name)|\(.text)|\(.model)"')
[ "$added" = "$cname|hello from the live check|qwen" ] || fail "the add carried '$added': want the name, transcript and the model in force"
wait_for 15 "the cloned voice offered as a choice" has_element "prefs-speech-voice-choice-$cname"
wait_for 15 "the cloned voice's export button" has_element "prefs-export-$cname"
echo "ok: clone $cname reached the stub with its transcript and model, and is offered"

exp="$DOWNLOADS/$cname.naru-voice.json"
exp2="$DOWNLOADS/$cname (1).naru-voice.json"
exports+=("$exp" "$exp2")
[ ! -e "$exp" ] || fail "$exp already exists"
click "prefs-export-$cname"
wait_for 15 "the export note" has_element prefs-export-note
[ "$(jq -r '"\(.format) \(.version) \(.name) \(.text) \(.model)"' "$exp")" = "naru-voice 1 $cname hello from the live check qwen" ] || fail "the exported file: $(cat "$exp")"
click "prefs-export-$cname"
wait_for 15 "a second export beside the first" test -e "$exp2"
echo "ok: export wrote $cname.naru-voice.json, and a second export did not overwrite it"

# --- 3. import ---------------------------------------------------------------------------
iname="live_i_$$"
jq -n --arg n "$iname" '{format:"naru-voice",version:1,name:$n,text:"good morning live",wav_base64:"UklGRg==",model:"kokoro"}' >"$tmp/other.json"
jq -n --arg n "$iname" '{format:"naru-voice",version:1,name:$n,text:"good morning live",wav_base64:"UklGRg==",model:"qwen"}' >"$tmp/voice.json"
before=$(count POST /v1/audio/voices)
type_into prefs-import-path "$tmp/other.json"
click prefs-import-load
wait_for 10 "the other-model refusal" has_element prefs-import-model-error
click prefs-import-go
sleep 1
[ "$(count POST /v1/audio/voices)" = "$before" ] || fail "a file for another model was sent"
echo "ok: a voice file for another model is refused before any request"
type_into prefs-import-path "$tmp/voice.json"
click prefs-import-load
wait_for 10 "the file's text" has_element prefs-import-text
no_element prefs-import-model-error || fail "the matching file was refused"
imported="${iname}_2"
type_into prefs-import-name "$imported"
click prefs-import-go
wait_for 15 "the import note" has_element prefs-import-note
label_has prefs-import-note "Added “$imported”" || fail "import note: $(label prefs-import-note)"
requests POST /v1/audio/voices | jq -e --arg n "$imported" '[.[] | select(.fields.name == $n and .fields.text == "good morning live")] | length == 1' >/dev/null || fail "the import did not reach the stub as $imported"
echo "ok: import added $imported from a voice file"

# --- 4. design ---------------------------------------------------------------------------
dname="live_d_$$"
wait_for 15 "the design panel" has_element prefs-design-description
type_into prefs-design-description "a calm, warm voice for the live check"
speech_before=$(count POST /v1/audio/speech)
click prefs-design-audition
wait_for 15 "the audition to land" has_element prefs-design-keep
wait_for 15 "the audition's play button" has_element prefs-design-play-sample
req=$(requests POST /v1/audio/speech | jq -c '.[-1].body | fromjson | {instructions, stream, model}')
[ "$req" = '{"instructions":"a calm, warm voice for the live check","stream":false,"model":"qwen"}' ] || fail "the audition asked for $req"
click prefs-design-keep
wait_for 15 "the reference clip" has_element prefs-design-reference
requests POST /v1/audio/speech | jq -e '.[-1].body | fromjson | .input | startswith("Good morning!")' >/dev/null || fail "keep did not read the reference script"
click prefs-design-reroll
wait_for 15 "the re-roll's request" count_is POST /v1/audio/speech $((speech_before + 3))
type_into prefs-design-name "$dname"
click prefs-design-save
wait_for 15 "the design's saved note" has_element prefs-design-note
label_has prefs-design-note "Added “$dname”" || fail "design note: $(label prefs-design-note)"
requests POST /v1/audio/voices | jq -e --arg n "$dname" '[.[] | select(.fields.name == $n and (.fields.text | startswith("Good morning!")) and .fields.model == "qwen")] | length == 1' >/dev/null || fail "the design was not saved with the reference script"
echo "ok: design auditioned, kept, re-rolled and saved $dname with the reference script as its transcript"
reveal prefs-design-save
if [ -n "${NARU_VOICES_SHOT:-}" ]; then
  loki screenshot --window "$W" -o "$NARU_VOICES_SHOT" >/dev/null && echo "screenshot: $NARU_VOICES_SHOT"
fi

# --- 5. nothing was saved -----------------------------------------------------------------
if [ "$had_cfg" = 1 ]; then
  [ "$(shasum "$CFG" | cut -d' ' -f1)" = "$(shasum "$tmp/config.json" | cut -d' ' -f1)" ] || fail "config.json changed: the tools must save nothing"
else
  [ ! -e "$CFG" ] || fail "config.json was created: the tools must save nothing"
fi
echo "ok: config.json is untouched"

echo "desktop-prefs-voices-live: PASS"
