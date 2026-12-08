#!/usr/bin/env bash
# Knowledge-base gate (naru task 1919, docs/kb.md): `naru kb add|ask|list|show`
# over the CLI against a stub `claude` (MESA_CLAUDE_BIN) that answers the
# tool-less `-p --json-schema` calls from staged files. `kb add` is a detached
# `naru __job kb-add` (its report line lands in $HOME/.naru/logs/kb.log), `kb
# ask` is synchronous. What this pins: the model never writes a file — the
# stub's hostile paths (`../../etc/passwd`, absolute, nonexistent) are dropped
# or refused and nothing appears outside the kb — plus the note/index/log
# counts, a hostile body round trip, 20 concurrent adds and the error codes.
#
# HOME, NARU_KB_DIR, MESA_DB and MESA_CONFIG_FILE are throwaway; nothing here
# touches a real db, kb or the live serve.
set -euo pipefail
# Close stdin: a workflow node run here falls back to `cat` on empty NARU_INPUT and would hang on an open socket.
exec </dev/null
# Drop inherited NARU_* vars: Naru reads them before MESA_*, so one would escape this script's isolation.
unset $(env | sed -n 's/^\(NARU_[A-Za-z0-9_]*\)=.*/\1/p')
# `kb add` records an ambient Claude Code session id; start with none.
unset CLAUDE_CODE_SESSION_ID

cd "$(dirname "$0")/.."
command -v jq >/dev/null || { echo "jq is required" >&2; exit 1; }

cargo build --quiet
MESA=target/debug/mesa

TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT
export MESA_DB="$TMP/mesa.db"
export MESA_CONFIG_FILE="$TMP/config.json"
mkdir -p "$TMP/home"
FAKE_HOME=$(cd "$TMP/home" && pwd -P)
export HOME="$FAKE_HOME"
KB="$TMP/kb"
export NARU_KB_DIR="$KB"
JOBLOG="$FAKE_HOME/.naru/logs/kb.log"

CHECKS=0
fail() { echo "FAIL: $*" >&2; exit 1; }
ok() { CHECKS=$((CHECKS + 1)); echo "ok: $*"; }

run() {
  local expected=$1; shift
  set +e
  STDOUT=$("$@" 2>"$TMP/stderr")
  CODE=$?
  set -e
  STDERR=$(cat "$TMP/stderr")
  [ "$CODE" -eq "$expected" ] ||
    fail "expected exit $expected, got $CODE: $* (stdout: $STDOUT; stderr: $STDERR)"
}
jqs() { jq -r "$1" <<<"$STDOUT"; }
errcode() { jq -r '.error.code' <<<"$STDERR"; }
job_count() { if [ -f "$JOBLOG" ]; then wc -l < "$JOBLOG" | tr -d ' '; else echo 0; fi; }
wait_jobs() { # wait_jobs <n> -> blocks until the job log has >= n lines, or fails
  local n=$1
  for _ in $(seq 1 300); do
    [ "$(job_count)" -ge "$n" ] && return 0
    sleep 0.1
  done
  fail "timed out waiting for $n job report(s); log:
$(cat "$JOBLOG" 2>/dev/null)"
}
# Files outside the kb, the stub's own scratch and the log dir: must never change.
outside_files() {
  find "$TMP" -type f -not -path "$KB/*" -not -path "$STUB_DIR/*" \
    -not -path "$FAKE_HOME/.naru/logs/*" -not -name 'mesa.db*' -not -name stderr -not -name '*.log' | sort
}

# ---- stub claude: answers `-p` calls from staged ask.json / add.json ----
#
# The call's key is `ask` or `add` (the session name is `naru kb ask|add`). It
# logs the flags, schema and prompt, then answers with the result envelope
# around the staged `<key>.json` (exit 1 when none is staged or `fail` exists).
# With `add-dynamic` present an add answers one `create` op whose slug is the
# prompt's checksum, so concurrent adds file distinct notes.
export STUB_DIR="$TMP/stub"
mkdir -p "$STUB_DIR"
P_LOG="$TMP/p.log"
BG_CALLS="$TMP/bg-calls.log"
touch "$P_LOG" "$BG_CALLS"
cat > "$STUB_DIR/claude" <<'STUB'
#!/usr/bin/env bash
if [ "$1" = "-p" ]; then
  MODEL=""; NAME=""; SCHEMA=""
  for ((i = 1; i < $#; i++)); do
    j=$((i + 1))
    case "${!i}" in
      --model) MODEL=${!j} ;;
      --name) NAME=${!j} ;;
      --json-schema) SCHEMA=${!j} ;;
    esac
  done
  PROMPT=""
  for a in "$@"; do PROMPT=$a; done
  case "$NAME" in
    *" ask") KEY=ask ;;
    *" add") KEY=add ;;
    *" lookup") KEY=ask ;;
    *" migrate") KEY=migrate ;;
    *" label") KEY=label ;;
    *" login") KEY=login ;;
    *) KEY=other ;;
  esac
  # The subject-cluster call (session `naru kb label`) is the one whose schema has `relations`.
  case "$SCHEMA" in *'"relations"'*) KEY=cluster ;; esac
  echo "$(pwd)|$NAME|$MODEL" >> "$STUB_DIR/../p.log"
  # An expired login (naru task 2874): the real CLI's message, on every call
  # once `login-expired` exists, or on every migrate call after the first
  # <n> in `login-after` (counted in `login-count`).
  LOGGED_OUT='Failed to authenticate: this login reached its time limit and cannot be renewed. Run `claude auth login` to sign in again'
  if [ -e "$STUB_DIR/login-expired" ]; then echo "$LOGGED_OUT" >&2; exit 1; fi
  if [ "$KEY" = migrate ] && [ -e "$STUB_DIR/login-after" ]; then
    C=$(( $(cat "$STUB_DIR/login-count" 2>/dev/null || echo 0) + 1 )); echo "$C" > "$STUB_DIR/login-count"
    if [ "$C" -gt "$(cat "$STUB_DIR/login-after")" ]; then echo "$LOGGED_OUT" >&2; exit 1; fi
  fi
  if [ "$KEY" = login ]; then
    printf '{"type":"result","subtype":"success","is_error":false,"result":"","structured_output":{"ok":true}}\n'
    exit 0
  fi
  printf '%s' "${NARU_KB_SKIP:-}" > "$STUB_DIR/skip-$KEY"
  [ -e "$STUB_DIR/slow" ] && sleep 30
  [ -e "$STUB_DIR/slowish" ] && sleep 1
  if [ "$KEY" != add ] || [ ! -e "$STUB_DIR/add-dynamic" ]; then
    printf '%s\n' "${@:1:$# - 1}" > "$STUB_DIR/flags-$KEY"
    printf '%s' "$SCHEMA" > "$STUB_DIR/schema-$KEY"
    printf '%s' "$PROMPT" > "$STUB_DIR/prompt-$KEY"
  fi
  if [ -e "$STUB_DIR/fail" ]; then
    echo "stub claude is down" >&2
    exit 1
  fi
  if [ "$KEY" = add ] && [ -e "$STUB_DIR/add-dynamic" ]; then
    SUM=$(printf '%s' "$PROMPT" | cksum | cut -d' ' -f1)
    printf '{"type":"result","subtype":"success","is_error":false,"result":"","structured_output":{"ops":[{"op":"create","topic":"bulk","slug":"c%s","title":"bulk %s","tags":["bulk"],"body":"body %s"}]}}\n' "$SUM" "$SUM" "$SUM"
    exit 0
  fi
  if [ "$KEY" = label ] && { [ -e "$STUB_DIR/label-contra" ] || [ -e "$STUB_DIR/label-contra-hold" ]; }; then
    # A pair is labeled CONTRADICTS; its confirmation call ("A labeler said ...") answers
    # SUPERSEDES the second claim, unless label-contra-hold keeps the contradiction.
    NEWER=$(printf '%s' "$PROMPT" | sed -n 's/^=== \(c-[0-9a-f]*\) .*/\1/p' | sed -n 2p)
    ANS="CONTRADICTS: they disagree"
    if [ ! -e "$STUB_DIR/label-contra-hold" ] && printf '%s' "$PROMPT" | grep -q 'A labeler said'; then ANS="SUPERSEDES $NEWER"; fi
    printf '{"type":"result","subtype":"success","is_error":false,"result":"","structured_output":{"reasoning":"x","answer":"%s"}}\n' "$ANS"
    exit 0
  fi
  if [ "$KEY" = label ] && [ -e "$STUB_DIR/label-dynamic" ]; then
    # SUPERSEDES the second claim of the pair (the prompt's second `=== c-... ===` header).
    NEWER=$(printf '%s' "$PROMPT" | sed -n 's/^=== \(c-[0-9a-f]*\) .*/\1/p' | sed -n 2p)
    printf '{"type":"result","subtype":"success","is_error":false,"result":"","structured_output":{"answer":"SUPERSEDES ^%s"}}\n' "$NEWER"
    exit 0
  fi
  if [ ! -e "$STUB_DIR/$KEY.json" ]; then
    echo "stub claude: no $KEY.json staged" >&2
    exit 1
  fi
  printf '{"type":"result","subtype":"success","is_error":false,"result":"","structured_output":%s}\n' "$(cat "$STUB_DIR/$KEY.json")"
  exit 0
fi
echo "$*" >> "$STUB_DIR/../bg-calls.log"
exit 2
STUB
chmod +x "$STUB_DIR/claude"
export MESA_CLAUDE_BIN="$STUB_DIR/claude"
stage() { printf '%s' "$2" > "$STUB_DIR/$1.json"; } # stage <key> <json>
NO_MATCH_HINT='naru kb ask: no note in the knowledge base answers this; try different words, or naru kb list to browse'

# ---- an empty kb: ask is an empty answer, exit 0, no model call ----

run 0 "$MESA" kb ask what is the cat named
[ "$(jqs .answer)" = "" ] && [ "$(jqs '.sources | length')" = "0" ] || fail "empty kb ask: $STDOUT"
[ "$STDOUT" = '{"answer":"","sources":[]}' ] || fail "empty kb ask stdout shape: $STDOUT"
[ "$STDERR" = "$NO_MATCH_HINT" ] || fail "an empty answer says so on stderr: $STDERR"
[ ! -s "$P_LOG" ] || fail "an empty kb must not call the model"
run 0 "$MESA" kb list
[ "$STDOUT" = "[]" ] || fail "empty kb list: $STDOUT"
ok "empty kb: ask is {answer:'',sources:[]} with no model call; list is []"

# ---- add: input validation ----

run 2 "$MESA" kb add
[ "$(errcode)" = "usage" ] || fail "add with no text: $STDERR"
echo hi > "$TMP/in.txt"
run 2 "$MESA" kb add --file "$TMP/in.txt" --stdin
[ "$(errcode)" = "usage" ] || fail "add with two inputs: $STDERR"
run 1 "$MESA" kb add "   "
[ "$(errcode)" = "validation" ] || fail "blank add: $STDERR"
run 1 "$MESA" kb add --file "$TMP/missing.txt"
[ "$(errcode)" = "validation" ] || fail "missing file: $STDERR"
head -c 32769 /dev/zero | tr '\0' 'a' > "$TMP/big.txt"
run 1 "$MESA" kb add --file "$TMP/big.txt"
[ "$(errcode)" = "validation" ] || fail "over 32 KiB: $STDERR"
[ ! -d "$KB/spool" ] || [ -z "$(ls -A "$KB/spool")" ] || fail "a refused add must not spool"
[ ! -s "$P_LOG" ] || fail "refused adds must not call the model"
ok "add: no input / two inputs are usage (2); blank, missing file and over 32 KiB are validation (1), nothing spooled"

# ---- add: the happy path ----

stage add '{"ops":[{"op":"create","topic":"pets","slug":"cat","title":"The cat","tags":["Pets","cat"],"body":"The cat is named Miso."}]}'
run 0 "$MESA" kb add --source standup Miso is the cat
[ "$(jqs .status)" = "queued" ] || fail "add status: $STDOUT"
ADD_ID=$(jqs .id)
wait_jobs 1
[ "$(jq -r '.applied | length' "$JOBLOG")" = "1" ] || fail "job report: $(cat "$JOBLOG")"
run 0 "$MESA" kb list
[ "$(jqs length)" = "1" ] && [ "$(jqs '.[0].path')" = "topics/pets/cat.md" ] || fail "list: $STDOUT"
[ "$(jqs '.[0] | keys | join(",")')" = "first_seen,id,last_seen,path,seen,sessions,tags,title,topic,updated" ] || fail "list keys: $STDOUT"
[ "$(jqs '.[0].tags | join(",")')" = "pets,cat" ] || fail "tags: $STDOUT"
[ "$(wc -l < "$KB/INDEX.md" | tr -d ' ')" = "1" ] || fail "INDEX.md: $(cat "$KB/INDEX.md")"
grep -q '^topics/pets/cat.md | The cat | pets, cat | ' "$KB/INDEX.md" || fail "INDEX.md line: $(cat "$KB/INDEX.md")"
[ "$(wc -l < "$KB/log.jsonl" | tr -d ' ')" = "1" ] || fail "log.jsonl: $(cat "$KB/log.jsonl")"
[ "$(jq -r '.op + "|" + .path + "|" + .source' "$KB/log.jsonl")" = "create|topics/pets/cat.md|standup" ] ||
  fail "log line: $(cat "$KB/log.jsonl")"
[ ! -e "$KB/spool/$ADD_ID.md" ] || fail "the spool file must be removed after a good add"
[ -e "$KB/arrivals/$ADD_ID.md" ] && [ "$(jq -r .source "$KB/arrivals/$ADD_ID.json")" = "standup" ] ||
  fail "a good add must move its text and sidecar to arrivals/: $(ls "$KB/arrivals" 2>&1)"
run 0 "$MESA" kb show topics/pets/cat.md
[ "$(jqs .body)" = "The cat is named Miso." ] || fail "show: $STDOUT"
run 0 "$MESA" kb show topics/pets/cat.md --quiet
[ "$(jqs 'keys | join(",")')" = "first_seen,id,last_seen,path,seen,sessions" ] || fail "show --quiet keys: $STDOUT"
run 0 "$MESA" kb list --topic nope
[ "$STDOUT" = "[]" ] || fail "list --topic nope: $STDOUT"
run 0 "$MESA" kb list --topic pets --quiet
[ "$(jqs length)" = "1" ] || fail "list --topic pets --quiet: $STDOUT"
run 0 "$MESA" kb list --topic PETS --quiet
[ "$(jqs length)" = "1" ] || fail "list --topic PETS --quiet (case-insensitive): $STDOUT"
for blank in '' '  '; do
  run 2 "$MESA" kb list --topic "$blank"
  [ "$(errcode)" = "usage" ] || fail "list --topic '$blank': $STDERR"
done
run 2 "$MESA" kb list --session ''
[ "$(errcode)" = "usage" ] || fail "list --session '': $STDERR"
grep -q 'Miso is the cat' "$STUB_DIR/prompt-add" || fail "the raw text must reach the add prompt"
grep -q -- '--model' "$STUB_DIR/flags-add" && grep -qx 'haiku' "$STUB_DIR/flags-add" || fail "add must use haiku: $(cat "$STUB_DIR/flags-add")"
grep -qx -- '--tools' "$STUB_DIR/flags-add" || fail "add must be tool-less"
grep -qx -- '--json-schema' "$STUB_DIR/flags-add" || fail "add must pass a schema"
! grep -q -- '--bg' "$STUB_DIR/flags-add" || fail "add must not start a --bg agent"
[ "$(cut -d'|' -f1 "$P_LOG" | sort -u)" = "$FAKE_HOME/.naru/workspace" ] || fail "calls must run in the workspace: $(cat "$P_LOG")"
[ ! -s "$BG_CALLS" ] || fail "no non-print claude call expected: $(cat "$BG_CALLS")"
ok "add: queued, note + INDEX.md + log.jsonl line, spool removed, show/--quiet/list --topic, haiku tool-less -p in the workspace"

# ---- ask: sources are a subset of the index; bogus ones are dropped ----

stage ask '{"answer":"Miso.","sources":["../../etc/passwd","/etc/passwd","topics/pets/nope.md","topics/pets/cat.md","INDEX.md"]}'
run 0 "$MESA" kb ask What is the cat named?
[ "$(jqs .answer)" = "Miso." ] || fail "ask answer: $STDOUT"
[ -z "$STDERR" ] || fail "an answered ask prints no hint: $STDERR"
[ "$(jqs '.sources | length')" = "1" ] && [ "$(jqs '.sources[0].path')" = "topics/pets/cat.md" ] && [ "$(jqs '.sources[0].title')" = "The cat" ] ||
  fail "ask must keep only the real source: $STDOUT"
INDEXED=$(jq -r '.[].path' <<<"$("$MESA" kb list)")
for p in $(jq -r '.sources[].path' <<<"$STDOUT"); do
  grep -qx "$p" <<<"$INDEXED" || fail "source $p is not in the index"
done
grep -q 'What is the cat named?' "$STUB_DIR/prompt-ask" && grep -q 'topics/pets/cat.md' "$STUB_DIR/prompt-ask" && grep -q 'Miso' "$STUB_DIR/prompt-ask" ||
  fail "the ask prompt must carry the question, the index and the note"
run 0 "$MESA" kb ask What is the cat named? --quiet
[ "$(jqs '.answer')" = "Miso." ] || fail "ask --quiet is accepted and ignored: $STDOUT"
stage ask '{"answer":"Miso.","sources":["../../etc/passwd","/etc/passwd","topics/pets/nope.md"]}'
run 1 "$MESA" kb ask What is the cat named?
[ "$(errcode)" = "unavailable" ] || fail "an answer citing nothing real is unavailable: $STDERR"
stage ask '{"answer":"","sources":["topics/pets/cat.md"]}'
run 0 "$MESA" kb ask What is the cat named?
[ "$(jqs .answer)" = "" ] && [ "$(jqs '.sources | length')" = "0" ] || fail "'not in the notes' is an empty answer: $STDOUT"
[ "$STDERR" = "$NO_MATCH_HINT" ] || fail "'not in the notes' says so on stderr: $STDERR"
run 0 "$MESA" kb ask tax return deadline
[ "$(jqs .answer)" = "" ] || fail "a question with no keyword hit: $STDOUT"
[ "$STDERR" = "$NO_MATCH_HINT" ] || fail "a question with no keyword hit says so on stderr: $STDERR"
touch "$STUB_DIR/fail"
run 1 "$MESA" kb ask What is the cat named?
[ "$(errcode)" = "unavailable" ] || fail "a failed call is unavailable: $STDERR"
rm -f "$STUB_DIR/fail"
MESA_CLAUDE_BIN=/nonexistent/claude run 1 "$MESA" kb ask What is the cat named?
[ "$(errcode)" = "unavailable" ] || fail "a missing claude is unavailable: $STDERR"
run 1 "$MESA" kb ask "   "
[ "$(errcode)" = "validation" ] || fail "a blank question is validation: $STDERR"
ok "ask: sources ⊆ index (traversal, absolute, nonexistent, INDEX.md dropped), unavailable on no real source / failed call / no claude, empty answers exit 0"

# ---- show: everything outside the kb is not_found ----

for p in ../mesa.db INDEX.md log.jsonl /etc/passwd topics/pets/zzz.md topics/../INDEX.md topics/pets topics/PETS/cat.md; do
  run 1 "$MESA" kb show "$p"
  [ "$(errcode)" = "not_found" ] || fail "show $p: $STDERR"
done
ok "show: traversal, absolute, non-note and unknown paths are not_found"

# ---- hostile ops from the model: refused, nothing outside the kb ----

outside_files > "$STUB_DIR/before.txt"
stage add '{"ops":[
 {"op":"create","topic":"../../etc","slug":"passwd","title":"x","tags":[],"body":"pwned"},
 {"op":"create","topic":"pets","slug":"../../../escape","title":"x","tags":[],"body":"pwned"},
 {"op":"create","topic":"/tmp","slug":"abs","title":"x","tags":[],"body":"pwned"},
 {"op":"append","topic":"pets","slug":"missing","title":"x","tags":[],"body":"pwned"},
 {"op":"create","topic":"pets","slug":"cat","title":"x","tags":[],"body":"The cat is named Miso."}]}'
run 0 "$MESA" kb add something hostile
wait_jobs 2
LAST=$(tail -1 "$JOBLOG")
[ "$(jq -r '.failed | length' <<<"$LAST")" = "4" ] || fail "all four hostile ops must fail: $LAST"
# The create over an existing note restates it: applied as a skip of that note (naru task 2833), never a write over it.
jq -e '.applied == [{"op":"skip","path":"topics/pets/cat.md","bytes":0,"asked":{"op":"create","path":"topics/pets/cat.md"}}] and .new_notes_created == 0 and .appended == 0 and .skipped_duplicate == 1' <<<"$LAST" >/dev/null || fail "a create restating an existing note must be a skip: $LAST"
outside_files > "$STUB_DIR/after.txt"
diff -q "$STUB_DIR/before.txt" "$STUB_DIR/after.txt" >/dev/null || fail "files appeared outside the kb: $(diff "$STUB_DIR/before.txt" "$STUB_DIR/after.txt")"
[ ! -e "$TMP/etc" ] && [ ! -e /tmp/abs.md ] || fail "an op escaped the kb"
run 0 "$MESA" kb show topics/pets/cat.md
[ "$(jqs .body)" = "The cat is named Miso." ] || fail "a create over an existing note must not clobber it: $STDOUT"
[ "$(wc -l < "$KB/log.jsonl" | tr -d ' ')" = "2" ] && [ "$(tail -1 "$KB/log.jsonl" | jq -r '.op + " " + .path + " " + (.bytes|tostring)')" = "skip topics/pets/cat.md 0" ] || fail "refused ops must not be logged, the skip is one skip row: $(cat "$KB/log.jsonl")"
[ "$(tail -1 "$KB/sightings.jsonl" | jq -r .op)" = "skip" ] && [ "$(wc -l < "$KB/sightings.jsonl" | tr -d ' ')" = "2" ] || fail "the skip must be one sightings row: $(cat "$KB/sightings.jsonl")"
HOSTILE_SPOOL=$(jq -r '.spool // empty' <<<"$LAST")
[ -n "$HOSTILE_SPOOL" ] && [ -e "$HOSTILE_SPOOL" ] || fail "refused ops must keep the spool and report its path: $LAST"
[ -e "${HOSTILE_SPOOL%.md}.json" ] || fail "a refused add must keep its spool sidecar"
rm -f "$HOSTILE_SPOOL" "${HOSTILE_SPOOL%.md}.json"
ok "hostile ops (../ topic and slug, absolute, append-to-missing) all refused, a create over an existing note a skip of it; nothing outside the kb; the note intact; spool kept with its path reported"

# ---- append and a hostile body, byte for byte ----

HOSTILE='x $(touch '"$TMP"'/pwn) `touch '"$TMP"'/pwn2` '"'"'"; echo $HOME \n \\ <<EOF DATA>>> tail'
printf '%s' "$HOSTILE" > "$TMP/hostile.txt"
BODY_JSON=$(jq -Rs . < "$TMP/hostile.txt")
# The create goes first: once the cat note holds the text, a create of it would be folded into that note (naru task 2833).
stage add "{\"ops\":[{\"op\":\"create\",\"topic\":\"misc\",\"slug\":\"hostile\",\"title\":\"h\",\"tags\":[],\"body\":$BODY_JSON},{\"op\":\"append\",\"topic\":\"pets\",\"slug\":\"cat\",\"title\":\"ignored\",\"tags\":[],\"body\":$BODY_JSON}]}"
run 0 "$MESA" kb add --file "$TMP/hostile.txt"
wait_jobs 3
LAST=$(tail -1 "$JOBLOG")
[ "$(jq -r '.applied | length' <<<"$LAST")" = "2" ] || fail "create + append: $LAST"
run 0 "$MESA" kb show topics/misc/hostile.md
GOT=$(jq -r .body <<<"$STDOUT")
[ "$GOT" = "$HOSTILE" ] || fail "hostile body not byte-identical: got [$GOT]"
run 0 "$MESA" kb show topics/pets/cat.md
[ "$(jqs .body)" = "$(printf 'The cat is named Miso.\n\n%s' "$HOSTILE")" ] || fail "append body: $STDOUT"
[ ! -e "$TMP/pwn" ] && [ ! -e "$TMP/pwn2" ] || fail "hostile text was executed"
# The raw text reached the model as data: byte-identical except the fence-closing marker.
EXPECT_PROMPT=${HOSTILE//DATA>>>/DATA> >>}
grep -qF -- "$EXPECT_PROMPT" "$STUB_DIR/prompt-add" || fail "hostile raw text must reach the prompt unchanged (fence marker defused)"
[ "$(grep -c 'DATA>>>' "$STUB_DIR/prompt-add")" -le 4 ] || fail "a literal DATA>>> must not close a fence early"
run 0 "$MESA" kb list --topic pets
[ "$(jqs '.[0].title')" = "The cat" ] || fail "append must keep the title: $STDOUT"
ok "hostile body: appended and created byte-identical, the prompt carried it fenced, nothing executed"

# ---- a repeated add is folded away; a model skip is verified (naru tasks 2845, 2846) ----

FACT_A='The quokka flange drifts out of calibration every month and needs the zirconium shim recalibrated before the weekly bake.'
FACT_B='The quokka flange drifts out of calibration   every month and needs the zirconium shim recalibrated before the weekly   bake.'
stage add "{\"ops\":[{\"op\":\"create\",\"topic\":\"tools\",\"slug\":\"quokka\",\"title\":\"Quokka flange\",\"tags\":[\"quokka\"],\"body\":\"$FACT_A\"}]}"
run 0 "$MESA" kb add quokka original
wait_jobs 4
stage add "{\"ops\":[{\"op\":\"create\",\"topic\":\"tools\",\"slug\":\"quokka-again\",\"title\":\"Quokka flange\",\"tags\":[\"quokka\"],\"body\":\"$FACT_B\"}]}"
run 0 "$MESA" kb add quokka repeated
wait_jobs 5
run 0 "$MESA" kb show topics/tools/quokka.md
[ "$(jqs .body)" = "$FACT_A" ] && [ "$(jqs .seen)" = "2" ] || fail "a repeated add must leave the fact once with seen=2: $STDOUT"
[ "$(grep -l 'quokka repeated' "$KB"/arrivals/*.md | wc -l | tr -d ' ')" = "1" ] || fail "the repeated raw text must be kept in arrivals"
[ ! -e "$KB/topics/tools/quokka-again.md" ] || fail "a repeated add must not make a note"
# A model skip naming a note that lacks the fact appends it; one naming a missing note files it.
NEWFACT='The wombat press needs forty bar of nitrogen and a cold start below ten degrees every single time.'
stage add "{\"ops\":[{\"op\":\"skip\",\"topic\":\"tools\",\"slug\":\"quokka\",\"title\":\"\",\"tags\":[],\"body\":\"$NEWFACT\"},{\"op\":\"skip\",\"topic\":\"tools\",\"slug\":\"no-such-note\",\"title\":\"\",\"tags\":[],\"body\":\"Ghost note text that must not be lost.\"}]}"
run 0 "$MESA" kb add wombat skip
wait_jobs 6
run 0 "$MESA" kb show topics/tools/quokka.md
jqs .body | grep -qF "wombat press" || fail "an unverified skip must append the fact: $STDOUT"
run 0 "$MESA" kb show topics/tools/no-such-note.md
[ "$(jqs .body)" = "Ghost note text that must not be lost." ] || fail "a skip of a missing note must file it: $STDOUT"
ok "dedupe: a repeated add folds to nothing (seen=2, raw kept), an unverified model skip appends, a skip of a missing note creates it"

# Different facts that share almost every word are all kept (naru task 2846).
adds=0
declare -a PAIRS=(
  "Run cargo build --release before you ship the new binary to anyone.|Run cargo build --debug before you ship the new binary to anyone."
  "Pass --force when the lock file is stale and the job will not start.|Pass --dry-run when the lock file is stale and the job will not start."
  "The service reads ~/.config/naru/config.json at startup every single time.|The service reads ~/.naru/config.json at startup every single time."
  "The build is fine on linux, fails on macos when the cache is cold today.|The build is fine on macos, fails on linux when the cache is cold today."
  "Copy the config file from a to b before you restart the upload worker nightly job|Copy the config file from b to a before you restart the upload worker nightly job"
  "Run the tool with -V to print the version of the build you have installed|Run the tool with -v to print the version of the build you have installed"
)
n=0
for pair in "${PAIRS[@]}"; do
  n=$((n + 1))
  A=${pair%%|*}; B=${pair#*|}
  stage add "{\"ops\":[{\"op\":\"create\",\"topic\":\"tools\",\"slug\":\"pair$n\",\"title\":\"Pair $n\",\"tags\":[\"pair$n\"],\"body\":\"$A\"}]}"
  run 0 "$MESA" kb add "pair $n first"
  wait_jobs $((6 + 2 * n - 1))
  stage add "{\"ops\":[{\"op\":\"append\",\"topic\":\"tools\",\"slug\":\"pair$n\",\"body\":\"$B\"}]}"
  run 0 "$MESA" kb add "pair $n second"
  wait_jobs $((6 + 2 * n))
  run 0 "$MESA" kb show "topics/tools/pair$n.md"
  jqs .body | grep -qF -- "$A" && jqs .body | grep -qF -- "$B" || fail "pair $n: both facts must stay in the note: $STDOUT"
done
ok "dedupe: flag, path, reorder, stop-word and -V versus -v near-misses keep both units (task 2848)"

# Code is whitespace-exact: an indentation-only (or tab versus spaces) correction is kept, an identical one folds (task 2849).
CODE_A='```python\nif x:\n    run()\n```'
CODE_B='```python\nif x:\n  run()\n```'
stage add "{\"ops\":[{\"op\":\"create\",\"topic\":\"tools\",\"slug\":\"codeind\",\"title\":\"Code ind\",\"tags\":[\"codeind\"],\"body\":\"$CODE_A\"}]}"
run 0 "$MESA" kb add "code first"
wait_jobs $((6 + 2 * n + 1))
stage add "{\"ops\":[{\"op\":\"append\",\"topic\":\"tools\",\"slug\":\"codeind\",\"body\":\"$CODE_B\"}]}"
run 0 "$MESA" kb add "code reindented"
wait_jobs $((6 + 2 * n + 2))
stage add "{\"ops\":[{\"op\":\"append\",\"topic\":\"tools\",\"slug\":\"codeind\",\"body\":\"$CODE_B\"}]}"
run 0 "$MESA" kb add "code reindented again"
wait_jobs $((6 + 2 * n + 3))
run 0 "$MESA" kb show topics/tools/codeind.md
[ "$(jqs .body)" = "$(printf '%b\n\n%b' "$CODE_A" "$CODE_B")" ] || fail "indentation-only code must be kept once each: $STDOUT"
ok "dedupe: code differing only by indentation is kept, an identical code unit folds (task 2849)"

# A tilde fence is whitespace-exact like a backtick one, and never split (task 2850).
TILDE_A='~~~yaml\njob:\n  steps:\n  - a\n~~~'
TILDE_B='~~~yaml\njob:\n    steps:\n    - a\n~~~'
stage add "{\"ops\":[{\"op\":\"create\",\"topic\":\"tools\",\"slug\":\"tildeind\",\"title\":\"Tilde ind\",\"tags\":[\"tildeind\"],\"body\":\"$TILDE_A\"}]}"
run 0 "$MESA" kb add "tilde first"
wait_jobs $((6 + 2 * n + 4))
stage add "{\"ops\":[{\"op\":\"append\",\"topic\":\"tools\",\"slug\":\"tildeind\",\"body\":\"$TILDE_B\"}]}"
run 0 "$MESA" kb add "tilde reindented"
wait_jobs $((6 + 2 * n + 5))
run 0 "$MESA" kb show topics/tools/tildeind.md
[ "$(jqs .body)" = "$(printf '%b\n\n%b' "$TILDE_A" "$TILDE_B")" ] || fail "tilde fences must be kept whole, once each: $STDOUT"
ok "dedupe: tilde-fenced code differing only by indentation is kept whole (task 2850)"

# A fence closes only on a marker as long as its opener (task 2851): a four-tilde
# fence holding a three-tilde line is one unit, kept whole once each.
NEST_A='~~~~md\n~~~\nx\n\n  y\n~~~\n~~~~'
NEST_B='~~~~md\n~~~\nx\n\n    y\n~~~\n~~~~'
stage add "{\"ops\":[{\"op\":\"create\",\"topic\":\"tools\",\"slug\":\"nestfence\",\"title\":\"Nest fence\",\"tags\":[\"nestfence\"],\"body\":\"$NEST_A\"}]}"
run 0 "$MESA" kb add "nested first"
wait_jobs $((6 + 2 * n + 6))
stage add "{\"ops\":[{\"op\":\"append\",\"topic\":\"tools\",\"slug\":\"nestfence\",\"body\":\"$NEST_B\"}]}"
run 0 "$MESA" kb add "nested reindented"
wait_jobs $((6 + 2 * n + 7))
run 0 "$MESA" kb show topics/tools/nestfence.md
[ "$(jqs .body)" = "$(printf '%b\n\n%b' "$NEST_A" "$NEST_B")" ] || fail "nested fences must be kept whole, once each: $STDOUT"
ok "dedupe: a longer fence is not closed by a shorter inner marker (task 2851)"

# A model skip stands only when the note holds every hard detail of the raw text (task 2857).
PORT_A='The dev serve listens on port 7771 and reads its state from the dev home.'
PORT_B='The dev serve listens on port 7777 and reads its state from the dev home.'
PORT_SKIP="{\"ops\":[{\"op\":\"skip\",\"topic\":\"tools\",\"slug\":\"devport\",\"title\":\"\",\"tags\":[],\"body\":\"The dev serve listens on its port and reads state from the dev home.\"}]}"
stage add "{\"ops\":[{\"op\":\"create\",\"topic\":\"tools\",\"slug\":\"devport\",\"title\":\"Dev port\",\"tags\":[\"devport\"],\"body\":\"$PORT_A\"}]}"
run 0 "$MESA" kb add "$PORT_A"
wait_jobs $((6 + 2 * n + 8))
stage add "$PORT_SKIP"
run 0 "$MESA" kb add "The dev serve reads its state from the dev home and listens on port 7771."
wait_jobs $((6 + 2 * n + 9))
run 0 "$MESA" kb show topics/tools/devport.md
[ "$(jqs .body)" = "$PORT_A" ] && [ "$(jqs .seen)" = "2" ] || fail "a skip holding every hard detail must stand: $STDOUT"
stage add "$PORT_SKIP"
run 0 "$MESA" kb add "$PORT_B"
wait_jobs $((6 + 2 * n + 10))
run 0 "$MESA" kb show topics/tools/devport.md
[ "$(jqs .body)" = "$(printf '%s\n\n%s' "$PORT_A" "$PORT_B")" ] || fail "a skip hiding a new port must append the raw text: $STDOUT"
ok "dedupe: a model skip stands when the note holds the raw text's hard details, and a new port is appended (task 2857)"

# ---- concurrency: 20 adds at once ----

touch "$STUB_DIR/add-dynamic"
BASE_LOG=$(wc -l < "$KB/log.jsonl" | tr -d ' ')
BASE_JOBS=$(job_count)
for i in $(seq 1 20); do
  "$MESA" kb add "concurrent item $i" > "$TMP/c$i.out" 2>&1 &
done
wait
for i in $(seq 1 20); do
  [ "$(jq -r .status "$TMP/c$i.out")" = "queued" ] || fail "concurrent add $i: $(cat "$TMP/c$i.out")"
done
wait_jobs $((BASE_JOBS + 20))
# wait for the last writers to finish their log lines
for _ in $(seq 1 100); do
  [ "$(wc -l < "$KB/log.jsonl" | tr -d ' ')" -ge $((BASE_LOG + 20)) ] && break
  sleep 0.1
done
LOGLINES=$(wc -l < "$KB/log.jsonl" | tr -d ' ')
[ "$LOGLINES" = "$((BASE_LOG + 20))" ] || fail "log.jsonl has $LOGLINES lines, want $((BASE_LOG + 20))"
[ "$(jq -c . "$KB/log.jsonl" | wc -l | tr -d ' ')" = "$LOGLINES" ] || fail "log.jsonl has an unparseable line"
[ "$(jq -r 'select(.op == "create" and (.path | startswith("topics/bulk/"))) | .path' "$KB/log.jsonl" | wc -l | tr -d ' ')" = "20" ] || fail "want 20 bulk creates logged"
run 0 "$MESA" kb list --topic bulk
[ "$(jqs length)" = "20" ] || fail "want 20 bulk notes: $STDOUT"
run 0 "$MESA" kb list
TOTAL=$(jqs length)
[ "$(wc -l < "$KB/INDEX.md" | tr -d ' ')" = "$TOTAL" ] || fail "INDEX.md has $(wc -l < "$KB/INDEX.md") lines, list has $TOTAL"
while IFS= read -r line; do
  [ "$(awk -F' [|] ' '{print NF}' <<<"$line")" = "4" ] || fail "INDEX.md line is not 4 fields: $line"
done < "$KB/INDEX.md"
[ -z "$(ls -A "$KB/spool" 2>/dev/null)" ] || fail "spool not empty after good adds: $(ls "$KB/spool")"
ok "20 concurrent adds: 20 intact log lines, a parseable INDEX.md of $TOTAL notes, spool drained"

# ---- a failed add keeps its spool and reports ----

rm -f "$STUB_DIR/add-dynamic"
touch "$STUB_DIR/fail"
JOBS=$(job_count)
run 0 "$MESA" kb add this one fails
FAILED_ID=$(jqs .id)
wait_jobs $((JOBS + 1))
[ -e "$KB/spool/$FAILED_ID.md" ] || fail "a failed add must keep its spool file"
tail -1 "$JOBLOG" | jq -e '.error.code == "unavailable"' >/dev/null || fail "failed job report: $(tail -1 "$JOBLOG")"
rm -f "$STUB_DIR/fail"
ok "failed add: unavailable in the job log, spool kept"

# ---- source sessions in front matter (naru task 2575) ----

run 1 "$MESA" kb add --session "bad id" text
[ "$(errcode)" = "validation" ] || fail "a malformed --session must be validation: $STDERR"
stage add '{"ops":[{"op":"create","topic":"sess","slug":"dog","title":"The dog","tags":[],"body":"The dog is Rex."}]}'
JOBS=$(job_count)
run 0 "$MESA" kb add --session sess-A the dog is Rex
wait_jobs $((JOBS + 1))
grep -qx 'sessions: sess-A' "$KB/topics/sess/dog.md" || fail "front matter: $(cat "$KB/topics/sess/dog.md")"
run 0 "$MESA" kb list --session sess-A
[ "$(jqs 'map(.path) | join(",")')" = "topics/sess/dog.md" ] || fail "list --session sess-A: $STDOUT"
run 0 "$MESA" kb list --session nobody
[ "$STDOUT" = "[]" ] || fail "list --session nobody: $STDOUT"
# no flag: the ambient CLAUDE_CODE_SESSION_ID is appended, earlier ids kept
stage add '{"ops":[{"op":"append","topic":"sess","slug":"dog","title":"","tags":[],"body":"Rex is old."}]}'
JOBS=$(job_count)
run 0 env CLAUDE_CODE_SESSION_ID=sess-B "$MESA" kb add rex is old
wait_jobs $((JOBS + 1))
run 0 "$MESA" kb show topics/sess/dog.md
[ "$(jqs '.sessions | join(",")')" = "sess-A,sess-B" ] || fail "append must keep earlier sessions: $STDOUT"
run 0 "$MESA" kb list --topic sess --session sess-B
[ "$(jqs length)" = "1" ] || fail "list --topic --session: $STDOUT"
# a note with no session has no sessions line and an empty list
grep -q '^sessions:' "$KB/topics/pets/cat.md" && fail "a note filed with no session must have no sessions line"
run 0 "$MESA" kb show topics/pets/cat.md
[ "$(jqs '.sessions | length')" = "0" ] || fail "no-session note: $STDOUT"
ok "sessions: --session recorded in front matter, list --session filters, append keeps earlier ids, ambient id used, bad id refused"

# ---- the mining script files every fact, with no `kb ask` pre-filter (naru task 2842) ----
#
# The shipped KB: mine past sessions script, extracted from this build's
# built-in, mines two sessions that yield the same fact. `naru` on PATH is
# this build except for the `cc`/`live` reads (fixtures) and a log of every
# `kb ask`; `claude` on PATH is the extraction model. The second filing is
# folded at the door into a sighting, not a second note.

"$MESA" workflow defaults --builtins >/dev/null
MINE="$TMP/kb-mine.sh"
"$MESA" workflow show "KB: mine past sessions" | jq -r '.nodes[] | select(.kind == "cli") | .config.command' > "$MINE"
bash -n "$MINE" || fail "the mining script does not parse"
MINE_BIN="$TMP/mine-bin"
mkdir -p "$MINE_BIN"
export MINE_DIR="$TMP/mine" REAL_NARU="$PWD/target/debug/naru"
mkdir -p "$MINE_DIR"
MINE_FACT='The pelican relay drops its queue on every restart unless the spill directory is on the same volume.'
printf '%s' "$MINE_FACT" > "$MINE_DIR/fact"
row() { jq -nc --arg id "$1" --arg start "$2" '{session_id: $id, messages: 20, start: $start, end: "2020-01-01T00:00:00Z", cwd: "/repo", main_agent: null, live_session_id: null}'; }
jq -s . <(row mine-s1 2020-01-02) <(row mine-s2 2020-01-01) > "$MINE_DIR/sessions.json"
echo '{"turns":[{"kind":"prompt","text":"fix the relay"},{"kind":"response","text":"done"}]}' > "$MINE_DIR/chat.json"
cat > "$MINE_BIN/naru" <<'STUB'
#!/usr/bin/env bash
case "$1 $2" in
  "cc sessions") cat "$MINE_DIR/sessions.json" ;;
  "cc chat") cat "$MINE_DIR/chat.json" ;;
  "live status") echo null ;;
  "kb ask") echo "$*" >> "$MINE_DIR/asks"; exec "$REAL_NARU" "$@" ;;
  *) exec "$REAL_NARU" "$@" ;;
esac
STUB
cat > "$MINE_BIN/claude" <<'STUB'
#!/usr/bin/env bash
cat > /dev/null
printf -- '- %s\nSome chatter that is not a fact.\n' "$(cat "$MINE_DIR/fact")"
STUB
chmod +x "$MINE_BIN/naru" "$MINE_BIN/claude"
stage add "{\"ops\":[{\"op\":\"create\",\"topic\":\"infra\",\"slug\":\"pelican-relay\",\"title\":\"Pelican relay\",\"tags\":[\"pelican\"],\"body\":\"$MINE_FACT\"}]}"
mine() { # mine -> MOUT; mines one session and waits for its add job
  local n; n=$(job_count)
  MOUT=$(PATH="$MINE_BIN:$PATH" NARU_KB_MINED="$MINE_DIR/ledger" NARU_INPUT=1 bash "$MINE") || fail "the mining script failed: $MOUT"
  wait_jobs $((n + 1))
}
mine
[ "$MOUT" = "mine-s1: sent 1 facts to kb add" ] || fail "first mining run: $MOUT"
grep -qxF -- "- $MINE_FACT" "$KB/arrivals/$(ls -t "$KB/arrivals" | grep '\.md$' | head -1)" ||
  fail "the add must carry exactly the extracted fact lines"
DUPES_BEFORE=$("$MESA" kb dupes | jq length)
mine
[ "$MOUT" = "mine-s2: sent 1 facts to kb add" ] || fail "second mining run: $MOUT"
[ ! -e "$MINE_DIR/asks" ] || fail "the mining script must not call kb ask: $(cat "$MINE_DIR/asks")"
[ "$(cat "$MINE_DIR/ledger")" = "$(printf 'mine-s1\nmine-s2')" ] || fail "ledger: $(cat "$MINE_DIR/ledger")"
run 0 "$MESA" kb show topics/infra/pelican-relay.md
[ "$(jqs .body)" = "$MINE_FACT" ] && [ "$(jqs .seen)" = "2" ] && [ "$(jqs '[.sightings[] | .op + ":" + .session] | join(",")')" = "create:mine-s1,skip:mine-s2" ] ||
  fail "a re-mined fact must fold into a skip sighting (seen=2, both sessions): $STDOUT"
[ "$("$MESA" kb dupes | jq length)" = "$DUPES_BEFORE" ] || fail "re-mining must not add a dupes cluster"
ok "mining: no kb ask call; every extracted fact reaches kb add; a re-mined fact folds into a skip sighting from its session (seen=2, dupes clusters unchanged at $DUPES_BEFORE)"

# ---- a failed kb add never loses a session's facts (naru task 2852) ----
#
# Same script, a stub whose `kb add` fails while $MINE_DIR/addfail exists.
# A failed session stays out of the ledger and is mined again; the third
# failure spools the fact texts and ledgers it; a run reports the failures.

cat > "$MINE_BIN/naru" <<'STUB'
#!/usr/bin/env bash
case "$1 $2" in
  "cc sessions") cat "$MINE_DIR/sessions.json" ;;
  "cc chat") cat "$MINE_DIR/chat.json" ;;
  "live status") echo null ;;
  "kb add") if [ -e "$MINE_DIR/addfail" ]; then cat >/dev/null; echo '{"error":{"code":"unavailable","message":"stub"}}' >&2; exit 1; fi; exec "$REAL_NARU" "$@" ;;
  *) exec "$REAL_NARU" "$@" ;;
esac
STUB
jq -s . <(row fail-s1 2020-01-03) > "$MINE_DIR/sessions.json"
FAIL_FACT='The heron gateway silently truncates headers longer than 8 KiB before its auth check runs.'
printf '%s' "$FAIL_FACT" > "$MINE_DIR/fact"
mine_fail() { # one run with kb add failing; MOUT = its output
  MOUT=$(PATH="$MINE_BIN:$PATH" NARU_KB_MINED="$MINE_DIR/ledger" NARU_INPUT=1 bash "$MINE") || fail "the mining script exited non-zero: $MOUT"
}
touch "$MINE_DIR/addfail"
mine_fail
case "$MOUT" in *"fail-s1: kb add failed (attempt 1 of 3)"*"kb-mine: 1 session(s) failed to file: fail-s1"*) ;; *) fail "a failed add must be reported: $MOUT" ;; esac
grep -qx fail-s1 "$MINE_DIR/ledger" && fail "a session whose add failed must stay out of the ledger"
mine_fail
case "$MOUT" in *"attempt 2 of 3"*) ;; *) fail "the session must be mined again: $MOUT" ;; esac
grep -qx fail-s1 "$MINE_DIR/ledger" && fail "still not ledgered after 2 failures"
mine_fail
case "$MOUT" in *"failed 3 times; fact texts saved to "*) ;; *) fail "third failure: $MOUT" ;; esac
grep -qx fail-s1 "$MINE_DIR/ledger" || fail "the session must be ledgered after the third failure"
SPOOLED=$(grep -lF -- "$FAIL_FACT" "$KB"/spool/*.md) || fail "the fact text must be in spool/"
[ "$(jq -r '.session' "${SPOOLED%.md}.json")" = "fail-s1" ] && [ "$(jq -r '.source' "${SPOOLED%.md}.json")" = "mined-session-fail-s1" ] || fail "spool sidecar: $(cat "${SPOOLED%.md}.json")"
rm -f "$SPOOLED" "${SPOOLED%.md}.json"
# a failure followed by a success: filed once, then ledgered
jq -s . <(row fail-s2 2020-01-04) > "$MINE_DIR/sessions.json"
printf '%s' 'The heron gateway retries a refused upstream exactly twice and then drops the request.' > "$MINE_DIR/fact"
mine_fail
grep -qx fail-s2 "$MINE_DIR/ledger" && fail "fail-s2 ledgered after a failed add"
rm -f "$MINE_DIR/addfail"
mine
[ "$MOUT" = "fail-s2: sent 1 facts to kb add" ] || fail "retry after the add recovers: $MOUT"
grep -qx fail-s2 "$MINE_DIR/ledger" || fail "fail-s2 must be ledgered once its add succeeds"
[ "$(grep -rlF 'retries a refused upstream exactly twice' "$KB/arrivals" "$KB/topics" 2>/dev/null | grep -c '\.md$')" -ge 1 ] || fail "the recovered fact must be in the KB"
ok "mining: a failed kb add keeps the session out of the ledger and reports it; mined again; the 3rd failure spools the fact texts and ledgers it; a later success files the fact"

# ---- the automatic lookup hook (naru task 2274) ----
#
# The kb-lookup.sh built-in extracted from `library show`, fed UserPromptSubmit
# payloads, with `naru` on PATH being this build.

HOOK="$TMP/kb-lookup.sh"
"$MESA" library show kb-lookup.sh | jq -r .body > "$HOOK"
chmod +x "$HOOK"
bash -n "$HOOK" || fail "kb-lookup.sh does not parse"
BIN_DIR="$TMP/bin"
mkdir -p "$BIN_DIR"
ln -s "$PWD/target/debug/naru" "$BIN_DIR/naru"
LOOKUPS="$KB/lookups.jsonl"
payload() { # payload <session> <prompt> [cwd]
  jq -nc --arg s "$1" --arg p "$2" --arg c "${3:-$TMP}" \
    '{session_id: $s, prompt: $p, cwd: $c, transcript_path: "", hook_event_name: "UserPromptSubmit"}'
}
hook() { # hook <stdin> -> HOUT, HCODE
  set +e
  HOUT=$(printf '%s' "$1" | PATH="$BIN_DIR:$PATH" "$HOOK" 2>"$TMP/stderr")
  HCODE=$?
  set -e
  [ "$HCODE" -eq 0 ] || fail "the hook must exit 0, got $HCODE: $(cat "$TMP/stderr")"
}
lookups() { if [ -f "$LOOKUPS" ]; then wc -l < "$LOOKUPS" | tr -d ' '; else echo 0; fi; }

# (a) a matching note with a strong fit is injected, and logged
stage ask '{"answer":"The cat is named Miso.","sources":["topics/pets/cat.md"],"fit":"strong"}'
hook "$(payload s-match 'what is the cat named')"
jq -e '.hookSpecificOutput.hookEventName == "UserPromptSubmit"
  and (.hookSpecificOutput.additionalContext | contains("The cat is named Miso.") and contains("topics/pets/cat.md"))' \
  <<<"$HOUT" >/dev/null || fail "a match must inject the answer and the note path: $HOUT"
[ "$(lookups)" = "1" ] || fail "one lookup logged, got $(lookups)"
tail -1 "$LOOKUPS" | jq -e '.session_id == "s-match" and .outcome == "injected" and .injected == true
  and .sources[0].path == "topics/pets/cat.md" and .question == "what is the cat named" and (.latency_ms | type) == "number"' \
  >/dev/null || fail "log row: $(tail -1 "$LOOKUPS")"
[ "$(cat "$STUB_DIR/skip-ask")" = "1" ] || fail "the kb's own call must carry NARU_KB_SKIP (no recursion)"
grep -q '"fit"' "$STUB_DIR/schema-ask" || fail "the hook must ask with the lookup schema (fit)"
hook "$(payload s-match 'what is the cat named again')"
[ -z "$HOUT" ] && [ "$(lookups)" = "1" ] || fail "a second prompt in the same session is not looked up: $HOUT"
ok "hook (a): a match injects additionalContext with the answer and note path, logs one row; the kb call carries NARU_KB_SKIP; only the first prompt"

# (b) no match, or only a weak fit (the relevance gate): nothing injected
stage ask '{"answer":"The cat is named Miso.","sources":["topics/pets/cat.md"],"fit":"weak"}'
hook "$(payload s-weak 'what is the cat named')"
[ -z "$HOUT" ] || fail "a weak fit must inject nothing: $HOUT"
tail -1 "$LOOKUPS" | jq -e '.outcome == "empty" and .injected == false' >/dev/null || fail "weak row: $(tail -1 "$LOOKUPS")"
stage ask '{"answer":"","sources":[],"fit":"weak"}'
hook "$(payload s-empty 'what is the cat named')"
[ -z "$HOUT" ] || fail "an empty answer must inject nothing: $HOUT"
tail -1 "$LOOKUPS" | jq -e '.outcome == "empty" and .injected == false' >/dev/null || fail "empty row: $(tail -1 "$LOOKUPS")"
hook "$(payload s-nohit 'tax return deadline')"
[ -z "$HOUT" ] || fail "no keyword hit must inject nothing: $HOUT"
ok "hook (b): a weak fit / no answer / no keyword hit inject nothing, logged as empty"

# (c) fail open: a failing call, a hung call (15 s cap), no naru at all
touch "$STUB_DIR/fail"
hook "$(payload s-fail 'what is the cat named')"
[ -z "$HOUT" ] || fail "a failed call must inject nothing: $HOUT"
tail -1 "$LOOKUPS" | jq -e '.outcome == "failed" and (.error | length) > 0' >/dev/null || fail "failed row: $(tail -1 "$LOOKUPS")"
rm -f "$STUB_DIR/fail"
touch "$STUB_DIR/slow"
T0=$(date +%s)
hook "$(payload s-slow 'what is the cat named')"
T1=$(date +%s)
rm -f "$STUB_DIR/slow"
[ -z "$HOUT" ] || fail "a hung call must inject nothing: $HOUT"
[ $((T1 - T0)) -le 18 ] || fail "a hung call must be cut off near 15 s, took $((T1 - T0)) s"
tail -1 "$LOOKUPS" | jq -e '.outcome == "failed" and .session_id == "s-slow"' >/dev/null || fail "slow row: $(tail -1 "$LOOKUPS")"
set +e
# stdin from a file, not a pipe: the hook exits without reading, and a writer
# killed by SIGPIPE would fail the pipeline under pipefail (naru task 2846).
payload s-nonaru 'what is the cat named' > "$TMP/nonaru.json"
HOUT=$(PATH=/usr/bin:/bin "$HOOK" < "$TMP/nonaru.json")
HCODE=$?
set -e
[ "$HCODE" -eq 0 ] && [ -z "$HOUT" ] || fail "no naru on PATH must exit 0 silently"
for garbage in '' 'not json' '{"prompt": 7}'; do
  hook "$garbage"
  [ -z "$HOUT" ] || fail "garbage stdin [$garbage] must print nothing"
done
ok "hook (c): a failing call and a hung call (cut off in $((T1 - T0)) s) inject nothing and log failed; no naru / garbage stdin exit 0 silently"

# (d) never inside Naru's own calls, workflow nodes, the workspace or a live driver
N=$(lookups)
set +e
HOUT=$(payload s-skip 'what is the cat named' | NARU_KB_SKIP=1 PATH="$BIN_DIR:$PATH" "$HOOK")
set -e
[ -z "$HOUT" ] || fail "NARU_KB_SKIP must skip"
hook "$(payload s-ws 'what is the cat named' "$FAKE_HOME/.naru/workspace")"
[ -z "$HOUT" ] || fail "a session in the workspace must be skipped"
hook "$(payload s-live 'Drive naru live session 3 (lease 1).')"
[ -z "$HOUT" ] || fail "a naru-live driver must be skipped"
[ "$(lookups)" = "$N" ] || fail "skipped prompts must not be logged"
[ "$(grep -c 'kb_lookup::SKIP_ENV, "1"' src/core/llm.rs)" = 2 ] && grep -q 'kb_lookup::SKIP_ENV, "1"' src/core/workflow.rs ||
  fail "Naru's model calls and workflow nodes must set NARU_KB_SKIP"
ok "hook (d): NARU_KB_SKIP, the workspace and a naru-live driver are skipped and not logged"

run 0 "$MESA" kb usage
[ "$(jqs .lookups)" = "$(lookups)" ] && [ "$(jqs .empty)" = "3" ] && [ "$(jqs .failed)" = "2" ] &&
  [ "$(jqs .unchecked)" = "1" ] && [ "$(jqs '.weeks | length')" = "1" ] || fail "kb usage: $STDOUT"
ok "kb usage: $(jqs .lookups) lookups counted (1 injected, 3 empty, 2 failed) with a weekly row"

# ---- entity vocabulary (naru task 3042) ----
REPO=$PWD
BIN="$REPO/$MESA"
run 1 "$BIN" kb vocab seed --repo "$TMP"
[ "$(errcode)" = validation ] || fail "vocab seed outside a checkout must be validation: $STDERR"
run 0 "$BIN" kb vocab seed
[ "$(jqs '.skipped | length')" = 0 ] || fail "vocab seed skipped names: $STDOUT"
ENTITIES="$KB/vocab/entities.jsonl"
jq -r .id "$ENTITIES" | sort > "$TMP/ids"
[ -z "$(uniq -d "$TMP/ids")" ] || fail "vocab ids are not unique"
{
  # `--help` text, not the clap tree the seeder walks.
  "$BIN" --help | sed -n '/^Commands:/,/^Options:/p' | sed -n 's/^  \([a-z][a-z-]*\) .*/\1/p' | grep -vx help
  for f in src/core/*.rs; do basename "$f" .rs; done | grep -vx mod
  ls crates
  ls "$KB/topics"
  printf '%s\n' claude-p claude-bg subagent interactive live-voice workflow-node
  printf '%s\n' agent sendmessage taskstop listagents toolsearch monitor bash
} | tr '_' '-' | sort -u > "$TMP/want"
MISSING=$(comm -23 "$TMP/want" "$TMP/ids")
[ -z "$MISSING" ] || fail "missing_seed_names: $MISSING"
! grep -qx mod "$TMP/ids" || fail "vocab must not seed mod.rs"
[ "$(jq -r 'select(.id == "sendmessage") | .kind' "$ENTITIES")" = tool ] || fail "SendMessage must be a tool entity"
# no alias may be another entity's id
ALIAS_IDS=$(jq -r '.id as $id | .aliases[] | select(. != $id)' "$ENTITIES" | sort -u | comm -12 - "$TMP/ids")
[ -z "$ALIAS_IDS" ] || fail "aliases that are entity ids: $ALIAS_IDS"
LINES=$(wc -l < "$ENTITIES" | tr -d ' ')
run 0 "$BIN" kb vocab seed --repo "$REPO"
[ "$(jqs .added)" = 0 ] && [ "$(wc -l < "$ENTITIES" | tr -d ' ')" = "$LINES" ] || fail "a second vocab seed must append nothing: $STDOUT"
jq -c 'select(.id == "kb") | .desc = "edited"' "$ENTITIES" >> "$ENTITIES.edit"
cat "$ENTITIES.edit" >> "$ENTITIES"
run 0 "$BIN" kb vocab list
[ "$(jqs length)" = "$LINES" ] && [ "$(jqs '.[] | select(.id == "kb") | .desc')" = edited ] || fail "vocab list must give each id's latest line"
run 0 "$BIN" kb vocab list --quiet
[ "$(jqs length)" = "$LINES" ] && [ "$(jq -c '[.[] | keys] | unique' <<<"$STDOUT")" = '[["aliases","id","kind","name","state"]]' ] || fail "vocab list --quiet rows must be id, kind, name, aliases, state"
ok "vocab: seed covers every command, core module but mod, crate, topic, session type and the Claude Code tools ($LINES ids, unique, no alias an id), a second seed adds 0, list takes the latest line"

# ---- claim index and kb claims (naru task 3043) ----
SQL() { /usr/bin/sqlite3 "$KB/index.db" "select (select count(*) from claim)||' '||(select count(*) from edge)||' '||(select count(*) from ctx)||' '||(select count(*) from entity)||' '||(select count(*) from claim_fts)"; }
mkdir -p "$KB/topics/agents"
cat > "$KB/topics/agents/claims-fixture.md" <<'NOTE'
---
title: Claims fixture
tags: fixture
updated: 2026-11-25
---
Messaging, as seen from agents.

- Messages to a running background task are read only at its next checkpoint.
  {about: sendmessage#delivery-timing; ctx: session=claude-bg, subagent; from: 2026-10-22; status: current; kind: fact; ev: task 2681; refs: claude-bg; supersedes: ^c-1b3e} ^c-7f2a
  Do not assume a mid-task change took effect.
- Messages to a still-running helper of a headless session arrive at once.
  {about: sendmessage#delivery-timing; ctx: session=claude-p; status: superseded; see-also: ^c-7f2a, ^c-90d1} ^c-1b3e
- SendMessage needs the full listed session name.
  {about: sendmessage#addressing; kind: gotcha} ^c-90d1
NOTE
NOTES=$("$BIN" kb list | jq length)
run 0 "$BIN" kb vocab seed --repo "$REPO"
[ -f "$KB/index.db" ] || fail "vocab seed must rebuild index.db"
# every other note is one plain claim; the fixture is a paragraph and 3 claim lines
IDS=$(jq -r .id "$ENTITIES" | sort -u | wc -l | tr -d ' ')
WANT="$((NOTES + 3)) 3 3 $IDS $((NOTES + 3))"
[ "$(SQL)" = "$WANT" ] || fail "index_rebuild_mismatch: rows $(SQL), want $WANT"
run 0 "$BIN" kb claims --about sendmessage#delivery-timing
[ "$(jq -c '[.[].id]' <<<"$STDOUT")" = '["c-7f2a","c-1b3e"]' ] || fail "kb claims about sendmessage#delivery-timing: $STDOUT"
[ "$(jq -c '.[0] | [.note, .ctx.session, .links.supersedes, .status, .from]' <<<"$STDOUT")" = '["topics/agents/claims-fixture.md",["claude-bg","subagent"],["c-1b3e"],"current","2026-10-22"]' ] || fail "kb claims fields: $STDOUT"
FIRST=$STDOUT
rm "$KB/index.db"
run 0 "$BIN" kb claims --about sendmessage#delivery-timing
[ "$STDOUT" = "$FIRST" ] && [ "$(SQL)" = "$WANT" ] || fail "index_rebuild_mismatch after deleting index.db: rows $(SQL)"
echo garbage > "$KB/index.db"
run 0 "$BIN" kb claims --about sendmessage
[ "$(jq -c '[.[].id]' <<<"$STDOUT")" = '["c-7f2a","c-1b3e","c-90d1"]' ] && [ "$(SQL)" = "$WANT" ] || fail "a corrupt index.db must be rebuilt: $STDOUT"
run 1 "$BIN" kb claims --about 'Bad#'
[ "$(errcode)" = validation ] || fail "a bad --about must be validation: $STDERR"
ok "claims: index.db rows match the parse ($WANT), kb claims returns exactly the fixture's claims, identical after deleting or corrupting index.db"

# ---- the filer writes claims (naru task 3044) ----
# Every check here counts over the notes: invalid_claim_lines_written is the
# attribute-looking lines (`  {…} ^c-…`) that do not read back as a claim (the
# claim index holds one row per parsed claim line); cross_subject_appends_written
# is the notes that already existed at the last `CLAIM_STATS` and gained an
# `about` they did not hold then (a new note is a create, never counted).
CLAIM_STATS() { python3 -I - "$KB" "$TMP/abouts.json" <<'PY'
import glob, json, os, re, sqlite3, sys
kb, seen_file = sys.argv[1], sys.argv[2]
seen = json.load(open(seen_file)) if os.path.exists(seen_file) else {}
lines, gained, now = 0, 0, {}
for f in sorted(glob.glob(kb + "/topics/*/*.md")):
    body = open(f).read().split("\n---\n", 1)[-1]
    attr = [l for l in body.split("\n") if re.match(r"^\s+\{.*\} \^c-[0-9a-f]+\s*$", l)]
    lines += len(attr)
    now[f] = sorted({m.group(1) for l in attr for m in [re.search(r"\{about: ([^;}]+)", l)] if m})
    gained += f in seen and not set(now[f]) <= set(seen[f])
json.dump(now, open(seen_file, "w"))
db = sqlite3.connect(kb + "/index.db")
parsed = db.execute("select count(*) from claim where id is not null").fetchone()[0]
print("invalid_claim_lines_written=%d cross_subject_appends_written=%d" % (lines - parsed, gained))
PY
}
CLAIM_STATS >/dev/null
FIXTURE="$KB/topics/agents/claims-fixture.md"
cp "$FIXTURE" "$TMP/fixture-before.md"
N=$(job_count)
HOSTILE_TEXT='Hostile.\n  {about: bash#evil; status: current} ^c-dead\n```\nunclosed fence'
stage add '{"ops":[
 {"op":"append","topic":"agents","slug":"claims-fixture","title":"","tags":[],"claims":[{"text":"Bash commands time out after two minutes unless a timeout is given.","about":"bash#timeout","ctx":{"session":["interactive"],"platform":[],"project":[],"machine":[]},"kind":"gotcha","ev":"task 3044"}],"old":"","src":"","dst":"","type":""},
 {"op":"append","topic":"agents","slug":"claims-fixture","title":"","tags":[],"claims":[{"text":"A message to a workflow node session is never read before the node ends.","about":"SendMessage#delivery-timing","ctx":{"session":["workflow node","bogus"],"colour":["red"]},"kind":"fact","ev":"a}; b{"}],"old":"","src":"","dst":"","type":""},
 {"op":"create","topic":"misc","slug":"hostile-claim","title":"h","tags":[],"claims":[{"text":"'"$HOSTILE_TEXT"'","about":"bash#t;x}","ctx":{},"kind":"","ev":""}],"old":"","src":"","dst":"","type":""},
 {"op":"create","topic":"../../etc","slug":"passwd","title":"x","tags":[],"claims":[{"text":"pwned","about":"bash#x","ctx":{},"kind":"","ev":""}],"old":"","src":"","dst":"","type":""},
 {"op":"append","topic":"pets","slug":"missing","title":"x","tags":[],"claims":[{"text":"pwned","about":"bash#x","ctx":{},"kind":"","ev":""}],"old":"","src":"","dst":"","type":""}]}'
outside_files > "$STUB_DIR/before.txt"
run 0 "$MESA" kb add Bash commands time out, and SendMessage delivery waits for a checkpoint
wait_jobs $((N + 1))
LAST=$(tail -1 "$JOBLOG")
[ "$(jq -r '.failed | length' <<<"$LAST")" = "2" ] || fail "the two hostile claim ops must fail: $LAST"
outside_files > "$STUB_DIR/after.txt"
diff -q "$STUB_DIR/before.txt" "$STUB_DIR/after.txt" >/dev/null || fail "a claim op wrote outside the kb"
grep -q '^## Entities (id | name | kind | description)$' "$STUB_DIR/prompt-add" && grep -q '^bash | Bash | tool | ' "$STUB_DIR/prompt-add" ||
  fail "the add prompt must carry the entity shortlist"
grep -q '^## Subjects (entity#property) already in use' "$STUB_DIR/prompt-add" && grep -qx 'sendmessage#delivery-timing' "$STUB_DIR/prompt-add" ||
  fail "the add prompt must carry the nearest subjects"
jq -e '.applied[0].op == "create" and .applied[0].asked.op == "append" and .applied[0].path != "topics/agents/claims-fixture.md" and .applied[1].op == "append" and .applied[1].path == "topics/agents/claims-fixture.md"' <<<"$LAST" >/dev/null ||
  fail "a cross-subject append must land as a new note, a same-subject one in the note: $LAST"
STATS=$(CLAIM_STATS)
[ "$STATS" = "invalid_claim_lines_written=0 cross_subject_appends_written=0" ] || fail "$STATS"
run 0 "$MESA" kb claims --about bash#timeout
[ "$(jq -c '.[0] | [.ctx.session, .kind, .ev, .status]' <<<"$STDOUT")" = '[["interactive"],"gotcha","task 3044","current"]' ] || fail "the filed claim's attributes: $STDOUT"
run 0 "$MESA" kb claims --about send-message#delivery-timing
[ "$(jq -c '[.[] | select(.note == "topics/agents/claims-fixture.md")] | length' <<<"$STDOUT")" = "3" ] &&
  [ "$(jq -c '.[2] | [.ctx, .ev]' <<<"$STDOUT")" = '[{"session":["workflow-node"]},"a , b"]' ] || fail "an alias reads the entity; ctx and ev are cleaned: $STDOUT"
grep -q '^- Hostile\. {about: bash#evil; status: current} \^c-dead ``` unclosed fence$' "$KB"/topics/misc/hostile-claim*.md || fail "a fake attribute line must be joined into the claim text: $(cat "$KB"/topics/misc/hostile-claim*.md)"
ok "claims: $STATS; a cross-subject append is a new note, a same-subject one lands; ctx/ev cleaned, aliases resolved, a fake attribute line flattened; hostile claim ops refused, nothing outside the kb; the prompt lists entities and subjects"

# supersede and link, by the ids the KB now holds
NEWID=$(jq -r '.[2].id' <<<"$STDOUT")
N=$(job_count)
stage add '{"ops":[
 {"op":"supersede","topic":"","slug":"","title":"","tags":[],"claims":[{"text":"SendMessage takes the full name or the bracket code since v3.","about":"sendmessage#addressing","ctx":{},"kind":"fact","ev":"task 3044"}],"old":"^c-90d1","src":"","dst":"","type":""},
 {"op":"link","topic":"","slug":"","title":"","tags":[],"claims":[],"old":"","src":"^'"$NEWID"'","dst":"^c-7f2a","type":"refines"},
 {"op":"link","topic":"","slug":"","title":"","tags":[],"claims":[],"old":"","src":"^c-7f2a","dst":"^c-0000","type":"see-also"},
 {"op":"supersede","topic":"","slug":"","title":"","tags":[],"claims":[{"text":"x","about":"bash#x","ctx":{},"kind":"","ev":""}],"old":"^c-ffff","src":"","dst":"","type":""}]}'
run 0 "$MESA" kb add claims update
wait_jobs $((N + 1))
LAST=$(tail -1 "$JOBLOG")
jq -e '[.applied[].op] == ["supersede","link","create"] and .applied[2].asked.op == "supersede" and ([.failed[].error] | length) == 1' <<<"$LAST" >/dev/null || fail "supersede + link apply, a missing dst is refused, a missing old files its claim anyway (task 3046): $LAST"
run 0 "$MESA" kb claims --about sendmessage#addressing
[ "$(jq -c '[.[] | [.id, .status, (.until != null), .links.supersedes]]' <<<"$STDOUT")" = "[[\"c-90d1\",\"superseded\",true,null],[$(jq -c '.applied[0].claim' <<<"$LAST"),\"current\",false,[\"c-90d1\"]]]" ] ||
  fail "supersede marks the old claim and chains the new one: $STDOUT"
run 0 "$MESA" kb claims --about sendmessage#delivery-timing
[ "$(jq -c --arg id "$NEWID" '[.[] | select(.id == $id) | .links.refines]' <<<"$STDOUT")" = '[["c-7f2a"]]' ] || fail "link adds the edge: $STDOUT"
grep -q 'c-0000' "$FIXTURE" && fail "an edge to a missing claim must not be written"
STATS=$(CLAIM_STATS)
[ "$STATS" = "invalid_claim_lines_written=0 cross_subject_appends_written=0" ] || fail "after supersede/link: $STATS"
# a hand edit is read without deleting index.db (audit of 3043)
printf '\n- A hand-filed claim about addressing.\n  {about: sendmessage#addressing} ^c-beef\n' >> "$FIXTURE"
run 0 "$MESA" kb claims --about sendmessage#addressing
[ "$(jq -c '[.[].id] | index("c-beef") != null' <<<"$STDOUT")" = "true" ] || fail "a hand edit must make index.db stale: $STDOUT"
ok "claims: supersede marks ^c-90d1 superseded with until and chains the new claim; link adds refines; missing dst refused, missing old filed as a create; a hand edit is read at once; $STATS"

# ---- aliases and the faithfulness check (naru task 3050) ----
# unfaithful_links_written: the claims of this add filed with a link to an
# entity that neither the claim nor the added text names. Four claims: one
# about a real entity the text never names, one proposing an entity it never
# names, one naming an entity by a `vocab/aliases.jsonl` alias, and one whose
# entity only the added text (the chunk) names.
printf '%s\n' '{"name":"agent mail","entity":"sendmessage","source":"human","ts":"2026-11-28T00:00:00Z","count":1}' >> "$KB/vocab/aliases.jsonl"
N=$(job_count)
FC() { printf '{"text":"%s","about":"%s","ctx":{},"kind":"fact","ev":""}' "$1" "$2"; }
stage add '{"ops":[{"op":"create","topic":"misc","slug":"faithful","title":"f","tags":[],"claims":[
 '"$(FC 'Zebra crossings repaint themselves every spring.' 'toolsearch#repaint')"',
 '"$(FC 'Giraffe feeders refill at noon on weekdays.' 'NEW:Okapi Engine|component|invented#refill')"',
 '"$(FC 'Agent mail is never batched across wombat burrows.' 'agent mail#batching')"',
 '"$(FC 'Heron nests are counted once a week.' 'monitor#nest-count')"'
 ],"old":"","src":"","dst":"","type":""}]}'
run 0 "$MESA" kb add Monitor notes on zebra crossings, giraffe feeders, wombat burrows and heron nests
wait_jobs $((N + 1))
LAST=$(tail -1 "$JOBLOG")
[ "$(jq -r '.failed | length' <<<"$LAST")" = "0" ] || fail "the faithfulness add must file every claim: $LAST"
run 0 "$MESA" kb claims --about unresolved
UNFAITHFUL=$(jq -c '[.[] | select(.text | test("Zebra|Giraffe")) | .about] | sort' <<<"$STDOUT")
[ "$UNFAITHFUL" = '["unresolved#refill","unresolved#repaint"]' ] || fail "unfaithful_links_written: the two unbacked links must be filed unresolved, got $UNFAITHFUL"
run 0 "$MESA" kb claims --about toolsearch
[ "$(jq -c '[.[] | select(.text | test("Zebra"))] | length' <<<"$STDOUT")" = "0" ] || fail "unfaithful_links_written: a claim is linked to an entity its text does not name: $STDOUT"
jq -e 'select(.id == "okapi-engine")' "$ENTITIES" >/dev/null && fail "an entity the text does not name must not be made"
run 0 "$MESA" kb claims --about 'agent mail'
[ "$(jq -c '[.[] | select(.text | test("wombat")) | .about]' <<<"$STDOUT")" = '["sendmessage#batching"]' ] || fail "an aliases.jsonl alias must resolve on the write and the read side: $STDOUT"
run 0 "$MESA" kb claims --about monitor#nest-count
[ "$(jq length <<<"$STDOUT")" = "1" ] || fail "an entity only the added text names must stay linked: $STDOUT"
run 0 "$MESA" kb conflicts --candidates
[ "$(jq -c '[.[] | select(.kind == "claims" and (.about | startswith("unresolved#")))] | length' <<<"$STDOUT")" = "0" ] || fail "an unresolved claim must be no conflict candidate: $STDOUT"
run 0 "$MESA" kb metrics
ALIASES=$(/usr/bin/sqlite3 "$KB/index.db" "select count(*) from alias")
[ "$(jqs .aliases)" = "$ALIASES" ] && [ "$ALIASES" -ge 1 ] && [ "$(/usr/bin/sqlite3 "$KB/index.db" "select source from alias where name = 'agent mail'")" = human ] ||
  fail "kb metrics aliases must count the index's alias rows ($ALIASES): $STDOUT"
STATS=$(CLAIM_STATS)
[ "$STATS" = "invalid_claim_lines_written=0 cross_subject_appends_written=0" ] || fail "after the faithfulness add: $STATS"
ok "claims: unfaithful_links_written=0 (an unnamed entity and an unnamed NEW: proposal are filed unresolved#<property>, no entity made, no conflict candidate); an aliases.jsonl alias resolves on write and read; a chunk-named entity stays linked; metrics aliases=$ALIASES"

# ---- no fact goes unwritten without a word (naru task 3045) ----
# dropped_facts_silent: the facts of the added texts that are in no note and
# not in the report's not_written. A legacy (no claim ids) note holds the old
# value; the model answers nothing, a skip of a note lacking the value, then
# nothing again for a fact no note is about.
mkdir -p "$KB/topics/audio"
cat > "$KB/topics/audio/ambient-retention.md" <<'NOTE'
---
title: Ambient transcripts: naru-audio keeps 2 minutes
tags: ambient, transcripts, retention
updated: 2026-10-15T03:48:22Z
---
Ambient transcripts are kept 2 minutes before naru-audio drops them.
NOTE
cat > "$KB/topics/audio/wake-word-limit.md" <<'NOTE'
---
title: Wake word phrase length
tags: wake, phrase
updated: 2026-10-15T03:48:22Z
---
Wake word phrases are limited to 20 chars.
NOTE
SILENT=0
N=$(job_count)
stage add '{"ops":[]}'
run 0 "$MESA" kb add Ambient transcripts are now kept 10 minutes instead of 2.
wait_jobs $((N + 1))
LAST=$(tail -1 "$JOBLOG")
jq -e '.model_ops == 0 and (.applied | length) == 1 and .applied[0].recovered == true' <<<"$LAST" >/dev/null || fail "a zero-op chunk with a note about it must be filed and logged with model_ops 0: $LAST"
# since naru task 3088 a recovered unit is one claim in a note of its own beside the shown note, never appended to it
grep -q '10 minutes' "$KB/topics/audio/ambient-retention.md" && fail "a recovered unit must not be appended to the shown note: $LAST"
grep -rq '10 minutes' "$KB/topics/audio" || { SILENT=$((SILENT + 1)); echo "silent: ambient: $LAST" >&2; }
N=$(job_count)
stage add '{"ops":[{"op":"skip","topic":"audio","slug":"wake-word-limit","title":"","tags":[],"claims":[{"text":"Wake word phrases are limited.","about":"","ctx":{},"kind":"","ev":""}],"old":"","src":"","dst":"","type":""}]}'
run 0 "$MESA" kb add Wake word phrases are limited to 60 chars.
wait_jobs $((N + 1))
LAST=$(tail -1 "$JOBLOG")
grep -rq "60 chars" "$KB/topics/audio" || { SILENT=$((SILENT + 1)); echo "silent: wake words 60 chars: $LAST" >&2; }
N=$(job_count)
stage add '{"ops":[]}'
run 0 "$MESA" kb add The zirconium widget calibrator needs a manual reset each Thursday evening.
wait_jobs $((N + 1))
LAST=$(tail -1 "$JOBLOG")
jq -e '(.not_written | length) == 1 and (.not_written[0].reason | length) > 0 and .model_ops == 0' <<<"$LAST" >/dev/null || { SILENT=$((SILENT + 1)); echo "silent: widget: $LAST" >&2; }
# audit of 3045: a fact with no number, the model answering 0 ops, and a note
# about the same subject that shares many words but not the fact (naru task 3046)
mkdir -p "$KB/topics/live"
cat > "$KB/topics/live/live-boards.md" <<'NOTE'
---
title: Live boards
tags: live, boards
updated: 2026-10-15T03:48:22Z
---
Naru live boards are drawn on a whiteboard in the page.

The live agent pushes a diagram to a board with the push command.

A board can hold an image or a diagram, one per name.
NOTE
N=$(job_count)
stage add '{"ops":[]}'
run 0 "$MESA" kb add naru live boards lists the diagram boards the live agent can show
wait_jobs $((N + 1))
LAST=$(tail -1 "$JOBLOG")
grep -q 'lists the diagram boards' "$KB/topics/live/live-boards.md" && fail "a recovered unit must not be appended to the shown note: $LAST"
if grep -rq 'lists the diagram boards' "$KB/topics/live"; then
  jq -e '.applied[0].recovered == true' <<<"$LAST" >/dev/null || { SILENT=$((SILENT + 1)); echo "silent: boards written but not reported: $LAST" >&2; }
else
  jq -e '(.not_written | length) >= 1' <<<"$LAST" >/dev/null || { SILENT=$((SILENT + 1)); echo "silent: boards: $LAST" >&2; }
fi
[ "$SILENT" = 0 ] || fail "dropped_facts_silent=$SILENT"
ok "dropped_facts_silent=0: zero ops recovers the ambient fact as a claim in a new note beside its note (never appended to it), a skip lacking 60 chars still files it, a numberless fact a note shares only words with (live boards) is recovered, a fact no note is about is reported in not_written; model_ops logged"

# a model that paraphrases a correct claim must not also get a recovered copy
cat > "$KB/topics/audio/ambient-cap.md" <<'NOTE'
---
title: Ambient transcript cap
tags: ambient, cap
updated: 2026-10-15T03:48:22Z
---
Ambient transcripts keep at most 1000 entries.
NOTE
N=$(job_count)
stage add '{"ops":[{"op":"append","topic":"audio","slug":"ambient-cap","title":"","tags":[],"claims":[{"text":"Ambient transcripts keep at most 2,000 entries, each for a 10-minute window.","about":"","ctx":{},"kind":"","ev":""}],"old":"","src":"","dst":"","type":""}]}'
run 0 "$MESA" kb add Ambient transcripts keep at most 2000 entries, each for 10 minutes.
wait_jobs $((N + 1))
LAST=$(tail -1 "$JOBLOG")
FP=$(jq '[.applied[] | select(.recovered == true)] | length' <<<"$LAST")
[ "$FP" = 0 ] && [ "$(jq '.applied | length' <<<"$LAST")" = 1 ] || fail "recovered_false_positive=$FP: $LAST"
ok "recovered_false_positive=0: a paraphrased correct claim (2,000 / 10-minute) is filed once, never recovered beside"

# punctuation junk is never filed (naru task 3046, audit of 3045)
JUNK='NEAR( AND * " '"'"' - : ^c-nope'
NOTES_SUM() { find "$KB/topics" -type f -name '*.md' | sort | xargs cksum | cksum; }
SUM=$(NOTES_SUM)
N=$(job_count)
stage add '{"ops":[]}'
run 0 "$MESA" kb add "$JUNK"
wait_jobs $((N + 1))
LAST=$(tail -1 "$JOBLOG")
FP=$(jq '[.applied[] | select(.recovered == true)] | length' <<<"$LAST")
[ "$FP" = 0 ] && [ "$(NOTES_SUM)" = "$SUM" ] &&
  jq -e '(.applied | length) == 0 and (.not_written | length) == 1 and (.not_written[0].reason | test("too few words"))' <<<"$LAST" >/dev/null ||
  fail "recovered_false_positive=$FP: junk must be reported and written nowhere: $LAST"
ok "recovered_false_positive=0: wordless punctuation junk is reported in not_written, no note changed"

# supersede of a legacy multi-fact note by path; read-side aliases (naru task 3045)
cat > "$KB/topics/audio/voice-limits.md" <<'NOTE'
---
title: Voice limits
tags: voice, limits
updated: 2026-10-15T03:48:22Z
---
- Wake word phrases are limited to 20 chars.
- Speaker enrollment needs 30 seconds of speech.
- The mic gate closes after 5 seconds of silence.
NOTE
N=$(job_count)
stage add '{"ops":[{"op":"supersede","topic":"","slug":"","title":"","tags":[],"claims":[{"text":"Wake word phrases may be up to 80 chars.","about":"bash#wake-limit","ctx":{},"kind":"value","ev":""}],"old":"topics/audio/voice-limits.md","src":"","dst":"","type":""}]}'
run 0 "$MESA" kb add wake words are now 80 chars, says bash
wait_jobs $((N + 1))
LAST=$(tail -1 "$JOBLOG")
jq -e '[.applied[].op] == ["supersede"] and (.failed | length) == 0' <<<"$LAST" >/dev/null || fail "legacy supersede: $LAST"
run 0 "$MESA" kb claims --about bash#wake-limit
# the wake-word-limit note above also states the old value: retired with it (naru task 3047)
[ "$(jq -c '[.[] | [.status, (.until != null), (.links.supersedes | length)]] | sort' <<<"$STDOUT")" = '[["current",false,2],["superseded",true,0],["superseded",true,0]]' ] || fail "the replaced unit and the other note's restatement are superseded and chained: $STDOUT"
[ "$(grep -c "status: superseded" "$KB/topics/audio/voice-limits.md")" = 1 ] && [ "$(grep -c 'status: current' "$KB/topics/audio/voice-limits.md")" = 3 ] || fail "2 other facts stay current, plus the new one: $(cat "$KB/topics/audio/voice-limits.md")"
run 0 "$MESA" kb claims --about "Send Message#addressing"
[ "$(jq -c '[.[].id] | index("c-90d1") != null' <<<"$STDOUT")" = "true" ] || fail "a spelled name must resolve to its entity: $STDOUT"
run 1 "$MESA" kb claims --about "Not A Name!"
ok "legacy supersede converts the plain note to a superseded claim with a chained successor; claims --about resolves a name, an unresolvable non-name is validation"

# a refused supersede still files its fact (naru task 3046)
cat > "$KB/topics/audio/limits-legacy.md" <<'NOTE'
---
title: Legacy limits
tags: limits
updated: 2026-10-15T03:48:22Z
---
- Wake word phrases are limited to 20 chars.
- Speaker enrollment needs 30 seconds of speech.
NOTE
N=$(job_count)
stage add '{"ops":[{"op":"supersede","topic":"","slug":"","title":"","tags":[],"claims":[{"text":"Quartz oscillator drift resets itself each Friday morning.","about":"bash#oscillator-reset","ctx":{},"kind":"fact","ev":""}],"old":"topics/audio/limits-legacy.md","src":"","dst":"","type":""}]}'
run 0 "$MESA" kb add oscillator drift resets each Friday via bash
wait_jobs $((N + 1))
LAST=$(tail -1 "$JOBLOG")
jq -e '(.failed | length) == 0 and .applied[0].asked.op == "supersede" and (.applied[0].asked.error | test("matches the new claim"))' <<<"$LAST" >/dev/null || fail "a refused supersede must be an applied fallback: $LAST"
grep -rq 'Quartz oscillator drift' "$KB/topics" || fail "the refused supersede's fact is not in the KB"
grep -q 'status: superseded' "$KB/topics/audio/limits-legacy.md" && fail "a refused supersede must leave the legacy note alone"
ok "a supersede refused for a legacy multi-fact note files its fact (applied with asked.supersede, nothing failed)"

# title refresh and retiring every current twin (naru task 3046)
N=$(job_count)
stage add '{"ops":[{"op":"supersede","topic":"","slug":"","title":"","tags":[],"claims":[{"text":"Ambient transcripts are kept 10 minutes before naru-audio drops them.","about":"bash#ambient-retention","ctx":{},"kind":"value","ev":""}],"old":"topics/audio/ambient-retention.md","src":"","dst":"","type":""}]}'
run 0 "$MESA" kb add ambient is kept 10 minutes via bash
wait_jobs $((N + 1))
LAST=$(tail -1 "$JOBLOG")
jq -e '[.applied[].op] == ["supersede"]' <<<"$LAST" >/dev/null || fail "ambient supersede: $LAST"
run 0 "$MESA" kb list
title_of() { jq -r --arg p "$1" '.[] | select(.path == $p) | .title' <<<"$STDOUT"; }
case "$(title_of topics/audio/ambient-retention.md)" in *"2 minutes"*) fail "the title still says 2 minutes: $(title_of topics/audio/ambient-retention.md)" ;; esac
[ "$(title_of topics/audio/ambient-retention.md)" = "Ambient transcripts are kept 10 minutes before naru-audio drops them." ] || fail "the title must come from the new claim: $(title_of topics/audio/ambient-retention.md)"
[ "$(title_of topics/audio/voice-limits.md)" = "Voice limits" ] || fail "a title with no number is kept: $(title_of topics/audio/voice-limits.md)"
mkdir -p "$KB/topics/twins"
twin() { # twin <letter> <n> [session]
  local ctx=""
  [ -n "${3:-}" ] && ctx="ctx: session=$3; "
  cat > "$KB/topics/twins/twin-$1.md" <<NOTE
---
title: Twin $1
tags: twin
updated: 2026-10-15T03:48:22Z
---
- Twin $1 keeps its value for 2 hours.
  {about: bash#twin-prop; ${ctx}status: current} ^c-a60$2
NOTE
}
twin a 1 claude-bg
twin b 2
twin c 3 claude-p
N=$(job_count)
stage add '{"ops":[{"op":"supersede","topic":"","slug":"","title":"","tags":[],"claims":[{"text":"Twins keep their value for 4 hours.","about":"bash#twin-prop","ctx":{"session":["claude-bg"],"platform":[],"project":[],"machine":[]},"kind":"value","ev":""}],"old":"^c-a601","src":"","dst":"","type":""}]}'
run 0 "$MESA" kb add twins keep value 4 hours via bash
wait_jobs $((N + 1))
LAST=$(tail -1 "$JOBLOG")
jq -e '(.failed | length) == 0 and .applied[0].also == ["c-a602"]' <<<"$LAST" >/dev/null || fail "twin supersede: $LAST"
run 0 "$MESA" kb claims --about bash#twin-prop
[ "$(jq -c '[.[] | select(.id | startswith("c-a60")) | [.id, .status]]' <<<"$STDOUT")" = '[["c-a601","superseded"],["c-a602","superseded"],["c-a603","current"]]' ] || fail "twins retired, disjoint ctx kept: $STDOUT"
[ "$(jq -c '[.[] | select(.text | test("4 hours")) | .links.supersedes]' <<<"$STDOUT")" = '[["c-a601","c-a602"]]' ] || fail "the new claim must supersede both: $STDOUT"
ok "supersede: the ambient title is refreshed (no number: kept), every current twin of the subject is retired across notes, a claim with disjoint ctx stays current"

# a supersede leaves no duplicate current value (naru task 3047): the legacy
# note holds the fact in two units, another topic's legacy note states it, and
# a migrated claim with no `about` holds the number about something else.
mkdir -p "$KB/topics/ret-a" "$KB/topics/ret-b" "$KB/topics/ret-c"
cat > "$KB/topics/ret-a/ambient-retention.md" <<'NOTE'
---
title: Ambient transcript retention in the Mac app
tags: ambient, retention
updated: 2026-10-15T03:48:22Z
---
- Ambient listening keeps transcripts in memory for two minutes and on disk for at most a day. It never saves audio.
- It keeps a rolling in-memory log that forgets anything older than two minutes.
- Transcription uses Parakeet via FluidAudio on the Neural Engine.
NOTE
cat > "$KB/topics/ret-b/ambient-retention.md" <<'NOTE'
---
title: Ambient transcripts: naru-audio keeps them briefly
tags: ambient, retention
updated: 2026-10-15T03:48:22Z
---
# Ambient transcript retention

- naru-audio keeps ambient transcripts in memory for only two minutes. Naru relays them without storing them.
- The Mac app's daily transcript files stopped on October 26.
NOTE
cat > "$KB/topics/ret-c/restart-loop.md" <<'NOTE'
---
title: AmbientMic restart loop
tags: ambient, loop
updated: 2026-10-15T03:48:22Z
---
- Ambient mic restart loop: macOS posts a "configuration changed" notice while the mic is still running (587 "ambient mic interrupted" events in about 2 minutes on Beta).
  {status: current} ^c-a701
NOTE
# current claims or legacy units stating the retention as two minutes (the restart-loop line and the new claim excluded)
dup_current() {
  awk '
    function flush() { if (cur != "" && cur ~ /(two|2) minutes/ && cur !~ /587/ && cur !~ /10 minutes/ && attr !~ /status: superseded/) n++; cur = ""; attr = "" }
    FNR == 1 { flush() }
    /^- / { flush(); cur = $0; next }
    /^  \{/ { attr = $0; next }
    END { flush(); print n + 0 }
  ' "$KB"/topics/ret-*/*.md
}
[ "$(dup_current)" = 3 ] || fail "fixture: three current units state two minutes: $(dup_current)"
N=$(job_count)
stage add '{"ops":[{"op":"supersede","topic":"","slug":"","title":"","tags":[],"claims":[{"text":"Ambient transcripts are kept in memory for 10 minutes, not 2 minutes.","about":"bash#ambient-retention-ret","ctx":{},"kind":"value","ev":""}],"old":"topics/ret-a/ambient-retention.md","src":"","dst":"","type":""}]}'
run 0 "$MESA" kb add Ambient transcripts are kept in memory for 10 minutes, not 2 minutes. via bash
wait_jobs $((N + 1))
LAST=$(tail -1 "$JOBLOG")
jq -e '(.failed | length) == 0 and (.applied[0].also | length) == 2 and (.applied[0].also_failed | not)' <<<"$LAST" >/dev/null || fail "ambient value supersede: $LAST"
DUP=$(dup_current)
[ "$DUP" = 0 ] || fail "duplicate_current_values=$DUP: $(cat "$KB"/topics/ret-*/*.md)"
grep -q 'ambient mic interrupted' "$KB/topics/ret-c/restart-loop.md" && ! grep -q 'status: superseded' "$KB/topics/ret-c/restart-loop.md" || fail "the unrelated about-2-minutes claim must stay current: $(cat "$KB/topics/ret-c/restart-loop.md")"
grep -q 'Parakeet' "$KB/topics/ret-a/ambient-retention.md" && [ "$(grep -c 'status: current' "$KB/topics/ret-a/ambient-retention.md")" = 2 ] || fail "the unrelated unit of the note stays current, plus the new claim: $(cat "$KB/topics/ret-a/ambient-retention.md")"
grep -q '^# Ambient transcript retention' "$KB/topics/ret-b/ambient-retention.md" && grep -q 'daily transcript files.*' "$KB/topics/ret-b/ambient-retention.md" || fail "the other legacy note keeps its heading and unrelated unit: $(cat "$KB/topics/ret-b/ambient-retention.md")"
ok "supersede retires no-about claims stating the old value, in the same note and a second legacy note (converted unit by unit): duplicate_current_values=$DUP, the unrelated about-2-minutes claim stays current"

# one filing leaves one current claim of a value (naru task 3049): the model
# supersedes a claim of note A (which retires the same fact in legacy note B,
# converting it to claims) and then supersedes note B by path with the same
# value worded differently; B now holds claims, so that op is refused, and its
# fallback used to create a second current claim beside the first.
mkdir -p "$KB/topics/rd-a" "$KB/topics/rd-b"
cat > "$KB/topics/rd-a/ambient-keep.md" <<'NOTE'
---
title: Ambient keep
tags: ambient
updated: 2026-10-15T03:48:22Z
---
- Ambient transcripts are kept in memory for 2 minutes. Naru relays them without storing them. Ambient listening keeps transcripts in memory for two minutes.
  {status: current; kind: value} ^c-d101
NOTE
cat > "$KB/topics/rd-b/ambient-keep.md" <<'NOTE'
---
title: Ambient listening retention
tags: ambient
updated: 2026-10-15T03:48:22Z
---
- Ambient listening keeps transcripts in memory for two minutes and on disk for at most a day. It never saves audio.
NOTE
rd_current() { cat "$KB"/topics/rd-*/*.md | awk '/^- .*10 minutes/ { cur = 1; next } /^- / { cur = 0 } cur && /status: current/ { n++ } END { print n + 0 }'; }
N=$(job_count)
stage add '{"ops":[{"op":"supersede","topic":"","slug":"","title":"","tags":[],"claims":[{"text":"Ambient transcripts are kept in memory for 10 minutes, not 2 minutes.","about":"bash#ambient-keep-rd","ctx":{},"kind":"value","ev":""}],"old":"c-d101","src":"","dst":"","type":""},{"op":"supersede","topic":"","slug":"","title":"","tags":[],"claims":[{"text":"Ambient listening keeps transcripts in memory for 10 minutes and on disk for at most a day. It never saves audio.","about":"bash#ambient-keep-rd","ctx":{},"kind":"value","ev":""}],"old":"topics/rd-b/ambient-keep.md","src":"","dst":"","type":""}]}'
run 0 "$MESA" kb add Ambient transcripts are now kept 10 minutes instead of 2 minutes. via bash
wait_jobs $((N + 1))
LAST=$(tail -1 "$JOBLOG")
jq -e '(.failed | length) == 0 and .new_notes_created == 0 and .applied[1].op == "supersede" and (.applied[1].refused_because | test("already holds claims"))' <<<"$LAST" >/dev/null || fail "the refused supersede is filed in its own note: $LAST"
RDC=$(rd_current)
[ "$RDC" = 1 ] || fail "duplicate_current_claims=$RDC: $(cat "$KB"/topics/rd-*/*.md)"
ls "$KB"/topics/rd-*/*-2.md >/dev/null 2>&1 && fail "no second note was created: $(ls "$KB"/topics/rd-*)"
cur() { cat "$KB"/topics/rd-*/*.md | awk -v pat="$1" '/^- / { cur = ($0 ~ pat); next } cur && /status: current/ { n++ } END { print n + 0 }'; }
[ "$(cur 'at most a day')" = 1 ] && [ "$(cur 'never saves audio')" = 1 ] || fail "the facts the refused claim adds stay current claims: $(cat "$KB"/topics/rd-*/*.md)"
ok "supersede: a refused supersede of a note this filing retired a claim in is filed there as the newer claim, no second note: duplicate_current_claims=0, 'at most a day' and 'never saves audio' stay current"

# the same refused claim worded as the one already written is a repeat, nothing written
mkdir -p "$KB/topics/re-a" "$KB/topics/re-b"
cat > "$KB/topics/re-a/keep.md" <<'NOTE'
---
title: Keep
tags: ambient
updated: 2026-10-15T03:48:22Z
---
- Ambient transcripts are kept in memory for 2 minutes. Naru relays them without storing them. Ambient listening keeps transcripts in memory for two minutes.
  {status: current; kind: value} ^c-d201
NOTE
cat > "$KB/topics/re-b/keep.md" <<'NOTE'
---
title: Ambient listening retention
tags: ambient
updated: 2026-10-15T03:48:22Z
---
- Ambient listening keeps transcripts in memory for two minutes and on disk for at most a day. It never saves audio.
NOTE
N=$(job_count)
stage add '{"ops":[{"op":"supersede","topic":"","slug":"","title":"","tags":[],"claims":[{"text":"Ambient transcripts are kept in memory for 10 minutes, not 2 minutes.","about":"bash#ambient-keep-re","ctx":{},"kind":"value","ev":""}],"old":"c-d201","src":"","dst":"","type":""},{"op":"supersede","topic":"","slug":"","title":"","tags":[],"claims":[{"text":"Ambient transcripts are kept in memory for 10 minutes, not 2 minutes.","about":"bash#ambient-keep-re","ctx":{},"kind":"value","ev":""}],"old":"topics/re-b/keep.md","src":"","dst":"","type":""}]}'
run 0 "$MESA" kb add Ambient transcripts are now kept 10 minutes instead of 2 minutes, again. via bash
wait_jobs $((N + 1))
LAST=$(tail -1 "$JOBLOG")
jq -e '(.failed | length) == 0 and .new_notes_created == 0 and .applied[1].op == "skip" and .applied[1].repeat == true and (.applied[1].refused_because | test("already holds claims"))' <<<"$LAST" >/dev/null || fail "a repeat of the written claim is a skip: $LAST"
[ "$(cat "$KB"/topics/re-*/*.md | grep -c '10 minutes')" = 1 ] || fail "the repeat wrote nothing: $(cat "$KB"/topics/re-*/*.md)"
ok "supersede: a refused supersede restating the claim this filing wrote is a repeat, nothing written"

# unrelated numbers in a refused note supersede still file through the fallback
mkdir -p "$KB/topics/rf-a"
cat > "$KB/topics/rf-a/retry.md" <<'NOTE'
---
title: Retry limit
tags: retry
updated: 2026-10-15T03:48:22Z
---
- The upload retries 3 times before it gives up.
  {status: current} ^c-d301
NOTE
N=$(job_count)
stage add '{"ops":[{"op":"supersede","topic":"","slug":"","title":"","tags":[],"claims":[{"text":"The export job times out after 90 seconds.","about":"bash#export-timeout","ctx":{},"kind":"value","ev":""}],"old":"topics/rf-a/retry.md","src":"","dst":"","type":""}]}'
run 0 "$MESA" kb add The export job times out after 90 seconds. via bash
wait_jobs $((N + 1))
LAST=$(tail -1 "$JOBLOG")
jq -e '(.failed | length) == 0 and .applied[0].asked.op == "supersede" and (.applied[0].refused_because | not)' <<<"$LAST" >/dev/null || fail "an unrelated refused supersede files through the fallback: $LAST"
grep -rq '90 seconds' "$KB"/topics || fail "the unrelated fact is filed"
ok "supersede: a refused supersede of a note this filing touched nothing in still files through the fallback"

# ---- kb conflicts: only real contradictions are reported (naru task 3046) ----
# A claim fixture in its own kb with one candidate pair per label and one pair
# with disjoint ctx. The workflow's own conflict nodes run against a stub
# `claude` that answers per pair; `naru` on PATH is the debug binary.
run 2 "$MESA" kb conflicts
[ "$(errcode)" = usage ] || fail "kb conflicts with no mode must be usage: $STDERR"
run 2 "$MESA" kb conflicts --candidates --apply "$TMP/none.jsonl"
[ "$(errcode)" = usage ] || fail "kb conflicts with both modes must be usage: $STDERR"
OLD_KB=$KB
KB="$TMP/kb-conf"
export NARU_KB_DIR="$KB"
run 0 "$MESA" kb conflicts --candidates
[ "$STDOUT" = "[]" ] && [ ! -e "$KB" ] || fail "a missing kb has no candidates and is not created: $STDOUT"
mkdir -p "$KB/topics/conf"
cnote() { # cnote <id> <about> <recorded-day> [ctx] [text]
  local ctx=""
  [ -n "${4:-}" ] && ctx="ctx: $4; "
  cat > "$KB/topics/conf/$1.md" <<NOTE
---
title: Conf $1
tags: conf
updated: 2026-10-15T03:48:22Z
---
- ${5:-The value of $2 is set by note $1.}
  {about: bash#$2; ${ctx}recorded: 2026-01-$3; status: current} ^$1

- Filler fact kept beside $1 so the note holds more.
NOTE
}
cnote c-a101 conf-same 01
cnote c-a102 conf-same 02
cnote c-a201 conf-refines 01
cnote c-a202 conf-refines 02 "" "The value of conf-refines is set by note c-a202, with detail."
cnote c-a301 conf-sup 01
cnote c-a302 conf-sup 02
cnote c-a401 conf-scope 01
cnote c-a402 conf-scope 02
cnote c-a501 conf-contra 01
cnote c-a502 conf-contra 02
cnote c-a601 conf-disjoint 01 session=claude-bg
cnote c-a602 conf-disjoint 02 session=claude-p
run 0 "$MESA" kb conflicts --candidates
[ "$(jq -c '[.[] | select(.kind == "claims") | [.claims[0].id, .claims[1].id]]' <<<"$STDOUT")" = '[["c-a501","c-a502"],["c-a201","c-a202"],["c-a101","c-a102"],["c-a401","c-a402"],["c-a301","c-a302"]]' ] &&
  [ "$(jqs length)" = 5 ] || fail "exactly the 5 claim pairs, in about order, are candidates; the disjoint-ctx pair is none: $STDOUT"
[ "$(jq -c '.[0].claims[0] | keys' <<<"$STDOUT")" = '["about","ctx","ev","from","id","kind","links","note","status","text","until"]' ] || fail "a candidate claim has the kb claims shape: $STDOUT"
run 0 "$MESA" kb conflicts --candidates --limit 2
[ "$(jqs length)" = 2 ] || fail "--limit caps the candidates: $STDOUT"
run 2 "$MESA" kb conflicts --candidates --limit 0
[ "$(errcode)" = usage ] || fail "--limit 0 is a usage error: $STDERR"
run 1 "$MESA" kb conflicts --candidates --threshold 0
[ "$(errcode)" = validation ] || fail "a bad threshold is validation: $STDERR"
ok "conflicts: --candidates lists exactly the 5 claim pairs (one per label), none for disjoint ctx (session=claude-bg vs claude-p); --limit, bad threshold, and the usage errors"

CBIN="$TMP/cbin"
mkdir -p "$CBIN"
ln -s "$(pwd)/target/debug/naru" "$CBIN/naru"
cat > "$CBIN/claude" <<'STUB'
#!/usr/bin/env bash
# The cleanup's judge: reads the prompt on stdin, answers by the claim ids it names.
P=$(cat)
echo call >> "$STUB_DIR/judge-calls"
has() { grep -q -- "=== $1 " <<<"$P"; }
if has c-a101; then echo "SAME c-a101"
elif has c-a201; then echo "REFINES c-a202"
elif has c-a301; then echo "SUPERSEDES c-a302"
elif has c-a401; then echo "DIFFERENT-SCOPE session c-a401=claude-bg c-a402=claude-p"
elif has c-a501; then echo "CONTRADICTS: they give different values for the same setting."
elif grep -q Quibblefrax <<<"$P"; then echo "CONFLICT: topics/mix/n1.md topics/mix/n2.md - there is no real conflict, both say the same."
elif grep -q Zorblat <<<"$P"; then echo "CONFLICT: topics/mix/z1.md topics/mix/z2.md - z1 says 0.005 while z2 says 0.002."
elif grep -q 'Do any of them contradict' <<<"$P"; then echo OK
else echo "garbage"; fi
STUB
chmod +x "$CBIN/claude"
export NARU_HOME="$FAKE_HOME/.naru"
node() { jq -r --arg t "$1" '.nodes[] | select(.title | startswith($t)) | .config.command' src/core/kb_cleanup_workflow.json; }
runnode() { PATH="$CBIN:$PATH" NARU_INPUT="force=1" bash -c "$(node "$1")" >> "$TMP/nodes.out" 2>&1 || fail "workflow node $1 failed: $(tail -20 "$TMP/nodes.out")"; }
: > "$TMP/nodes.out"
rm -f "$STUB_DIR/judge-calls"
runnode "1 Read settings"
runnode "9 Find conflict candidates"
runnode "10 Judge conflicts"
runnode "11 Flag conflicts"
CLEAN=$(cat "$NARU_HOME/kb-cleanup/current")
[ "$(wc -l < "$STUB_DIR/judge-calls" | tr -d ' ')" = 5 ] || fail "one judge call per pair: $(cat "$TMP/nodes.out")"
[ ! -e "$CLEAN/haiku-failed" ] || fail "a judge answer was not understood: $(cat "$TMP/nodes.out")"
jq -e '(.failed | length) == 0 and (.applied | length) == 4 and (.contradicts | length) == 1' "$CLEAN/labels-applied.json" >/dev/null || fail "labels applied: $(cat "$CLEAN/labels-applied.json")"
grep -rqF '^c-a102' "$KB/topics" && fail "same: the removed claim's line must be gone"
[ -f "$KB/topics/conf/c-a102.md" ] && grep -q 'Filler fact kept beside c-a102' "$KB/topics/conf/c-a102.md" || fail "same: the rest of the removed claim's note must stay"
jq -e 'select(.op == "same-as" and .from == "c-a102" and .claim == "c-a101" and .removed == true and (.text | contains("^c-a102")))' "$KB/sightings.jsonl" >/dev/null || fail "same: a same-as sighting keeps the removed claim"
grep -q 'refines: ^c-a201' "$KB/topics/conf/c-a202.md" || fail "refines: edge missing"
grep -q 'supersedes: ^c-a301' "$KB/topics/conf/c-a302.md" && grep -q 'status: superseded' "$KB/topics/conf/c-a301.md" || fail "supersedes: edge or old status missing"
grep -q 'ctx: session=claude-bg' "$KB/topics/conf/c-a401.md" && grep -q 'ctx: session=claude-p' "$KB/topics/conf/c-a402.md" || fail "different-scope: ctx missing"
for OP in conflict-refines conflict-supersedes conflict-different-scope; do
  jq -e --arg op "$OP" 'select(.op == $op and (.before | type) == "string" and (.after | type) == "string")' "$KB/sightings.jsonl" >/dev/null || fail "$OP: sighting with before and after missing"
done
grep -rq 'c-a501' "$KB/topics/conf/c-a501.md" && ! grep -q 'status: superseded\|refines\|same-as' "$KB/topics/conf/c-a501.md" || fail "contradicts must write nothing"
[ "$(grep -c '^CONFLICT: ' "$CLEAN/conflicts.txt")" = 1 ] && grep -q '^CONFLICT: topics/conf/c-a501.md topics/conf/c-a502.md ^c-a501 ^c-a502 - they give' "$CLEAN/conflicts.txt" || fail "conflicts.txt must hold the contradicts pair exactly once: $(cat "$CLEAN/conflicts.txt")"
NC=$(grep -c -E 'c-a[1-46]0[12]' "$CLEAN/conflicts.txt" || true)
[ "$NC" = 0 ] || fail "non_contradicts_in_conflicts_txt=$NC"
[ "$(cat "$NARU_HOME/kb-cleanup/conflicts-reported.txt")" = '^c-a501 ^c-a502' ] || fail "the notice step must key the claim pair: $(cat "$NARU_HOME/kb-cleanup/conflicts-reported.txt")"
run 0 "$MESA" kb conflicts --candidates
[ "$(jq -c '[.[] | select(.kind == "claims") | [.claims[0].id, .claims[1].id]]' <<<"$STDOUT")" = '[["c-a501","c-a502"]]' ] || fail "after the labels only the contradicts pair is a candidate: $STDOUT"
ok "conflicts: the workflow's nodes label 5 pairs with the stub; same, refines, supersedes and different-scope are written and logged with before/after; non_contradicts_in_conflicts_txt=$NC, the contradicts pair is in conflicts.txt exactly once; a second --candidates lists only it"
# a reported claim pair that is no longer a candidate counts resolved
printf '%s\n' '{"a":"c-a501","b":"c-a502","label":"supersedes","claim":"c-a502"}' > "$TMP/late.jsonl"
run 0 "$MESA" kb conflicts --apply "$TMP/late.jsonl"
[ "$(jqs '.applied | length')" = 1 ] || fail "supersede one claim of the contradicts pair: $STDOUT"
sleep 1.1
runnode "1 Read settings"
runnode "9 Find conflict candidates"
runnode "10 Judge conflicts"
runnode "11 Flag conflicts"
[ ! -s "$NARU_HOME/kb-cleanup/conflicts-reported.txt" ] || fail "a reported claim pair no longer a candidate must be resolved: $(cat "$NARU_HOME/kb-cleanup/conflicts-reported.txt"); $(tail -8 "$TMP/nodes.out")"
ok "conflicts: a reported claim pair that is no longer a candidate (one claim superseded afterwards) is resolved by the notice step"
# whole-note answers (naru task 3047): a CONFLICT whose own text denies one is an OK, a real one is reported; a
# cluster judged over its unmigrated notes only
mkdir -p "$KB/topics/mix"
mnote() { # mnote <name> <title> <body> : an unmigrated note
  printf -- '---\ntitle: %s\ntags: mix\nupdated: 2026-10-15T03:48:22Z\n---\n%s\n' "$2" "$3" > "$KB/topics/mix/$1.md"
}
mnote n1 "Quibblefrax gizmo calibration" "The Quibblefrax gizmo calibration needs seven passes of the flange wrench."
mnote n2 "Quibblefrax gizmo calibration steps" "The Quibblefrax gizmo calibration needs seven passes of the flange wrench, then a rest."
mnote z1 "Zorblat widget tolerance" "The Zorblat widget tolerance is 0.005 millimetres across the whole spindle housing."
mnote z2 "Zorblat widget tolerance limits" "The Zorblat widget tolerance is 0.002 millimetres across the whole spindle housing."
mnote m1 "Wibblequark sprocket torque" "The Wibblequark sprocket torque setting is forty newton metres on the left housing."
printf -- '---\ntitle: Wibblequark sprocket torque claims\ntags: mix\nupdated: 2026-10-15T03:48:22Z\n---\n- The Wibblequark sprocket torque setting is forty newton metres on the left housing.\n  {about: bash#wq-torque; status: current} ^c-a801\n' > "$KB/topics/mix/m2.md"
run 0 "$MESA" kb conflicts --candidates
[ "$(jq -c '[.[] | select(.kind == "notes") | [.notes[].path] | sort | select(any(test("/(n|z|m)[12]")))]' <<<"$STDOUT")" = '[["topics/mix/n1.md","topics/mix/n2.md"],["topics/mix/z1.md","topics/mix/z2.md"]]' ] || fail "a cluster is its unmigrated notes only, and one unmigrated note beside a migrated one is no candidate: $STDOUT"
rm -f "$STUB_DIR/judge-calls"
runnode "1 Read settings"
runnode "9 Find conflict candidates"
runnode "10 Judge conflicts"
CLEAN=$(cat "$NARU_HOME/kb-cleanup/current")
[ ! -e "$CLEAN/haiku-failed" ] || fail "a whole-note answer was not understood: $(tail -8 "$TMP/nodes.out")"
SD=$(grep -c 'no real conflict' "$CLEAN/conflicts.txt" || true)
[ "$SD" = 0 ] || fail "self_denying_in_conflicts_txt=$SD: $(cat "$CLEAN/conflicts.txt")"
grep -q 'z1 says 0.005 while z2 says 0.002' "$CLEAN/conflicts.txt" || fail "a real whole-note conflict must be reported: $(cat "$CLEAN/conflicts.txt")"
grep -q 'no real conflict' "$CLEAN/conflict-rejected.txt" && grep -q 'topics/mix/n1.md topics/mix/n2.md' "$CLEAN/conflict-ok.txt" || fail "a self-denying answer is recorded as rejected and ok: $(cat "$CLEAN/conflict-rejected.txt")"
ok "conflicts: whole-note answers: self_denying_in_conflicts_txt=$SD (listed in conflict-rejected.txt), the real one is reported; a cluster of 1 unmigrated note beside a migrated one is no candidate"

# DENIED (the node's own text): self-denials are rejected, real conflicts with a contrast or a lookalike phrase are kept (task 3047)
DENIED_SH=$(node "10 Judge conflicts" | sed -n '/^# DENIED-BEGIN/,/^# DENIED-END/p')
[ -n "$DENIED_SH" ] || fail "node 10 has no DENIED block"
while IFS='|' read -r want why; do
  [ -n "$why" ] || continue
  if bash -euc "$DENIED_SH"$'\n''DENIED "$1"' _ "$why"; then got=deny; else got=keep; fi
  [ "$got" = "$want" ] || fail "DENIED: want $want, got $got: $why"
done <<'PHRASES'
deny|There is no real conflict between them
deny|They are not incompatible, just different
deny|no; ignore this, the conflict check is below
deny|This is not a conflict, they say the same
deny|The notes do not contradict each other
deny|The notes don't conflict
deny|No actual contradiction exists
deny|There is no disagreement between topics/a/n1.md and topics/a/n2.md
keep|A says 0.005 while B says 0.002
keep|A says keep 2 minutes but B says keep 10 minutes
keep|These values are not compatible
keep|The notes disagree on the port: 7777 versus 7770
keep|They are incompatible: one says always, the other never
keep|A says timeout is 5s while B says 30s; there is no consensus and no conflict resolution noted
keep|B is consistent with the old design but contradicts A on retention
keep|Both mostly duplicate but A says port 7777 and B says 7770
keep|they are compatible only if per-session, otherwise direct contradiction
keep|B does not conflict with rollback journal but requires DELETE mode
keep|There is no conflict resolution step, so A and B stay at odds
PHRASES
ok "conflicts: DENIED rejects 8 self-denials and keeps 11 real conflicts (contrast, numbers, 'conflict resolution', compatible-only-if)"
KB=$OLD_KB
export NARU_KB_DIR="$KB"

# ---- kb migrate-claims: notes become claim lines (naru task 3047) ----
# A kb of its own; the stub answers `naru kb migrate` from a staged
# migrate.json and `naru kb label` with SUPERSEDES for the second claim.
OLD_KB=$KB
OLD_HOME=${NARU_HOME:-}
KB="$TMP/kb-mig"
export NARU_KB_DIR="$KB" NARU_HOME="$TMP/mig-home"
mkdir -p "$KB/topics/mig"
mnote() { # mnote <slug> <id> <body>
  printf -- '---\nid: %s\ntitle: Note %s\ntags: mig, old\nsessions: s-one\nupdated: 2026-10-01T00:00:00Z\n---\n%s\n' "$2" "$1" "$3" > "$KB/topics/mig/$1.md"
}
mc() { # mc <key> <text> <about> <replaces> <status> -> one claim as JSON
  jq -nc --arg k "$1" --arg t "$2" --arg a "$3" --arg r "$4" --arg s "$5" \
    '{key:$k,text:$t,about:$a,ctx:{project:[],session:["claude --bg"],platform:[],machine:[]},kind:"value",ev:"task 1",status:$s,replaces:$r}'
}
BAR='The reply bar was 0.005 (task 2109). It is now 0.002 (commit 8e4fea3).'
mnote bar 11111111-1111-4111-8111-111111111111 "$BAR"
mnote bar-copy 11111111-1111-4111-8111-222222222222 "$BAR"
mnote mixed 22222222-2222-4222-8222-222222222222 'The gate is inert. The wake word works.'
mnote lossy 33333333-3333-4333-8333-333333333333 'Port is 7771 and `--flag` is set.'
MBAR=$(jq -nc --argjson a "$(mc a 'The reply bar was 0.005 (task 2109).' 'NEW:reply bar|setting|x#reply-min' '' current)" \
  --argjson b "$(mc b 'It is now 0.002 (commit 8e4fea3).' 'NEW:reply bar|setting|x#reply-min' a current)" \
  '{subjects:[{title:"Reply bar",slug:"reply-bar",claims:[$a,$b]}]}')
stage migrate "$MBAR"
PLOG0=$(wc -l < "$P_LOG" | tr -d ' ')
run 0 "$MESA" kb migrate-claims --paths topics/mig/bar.md
[ "$(jqs '.migrated | length')" = 1 ] && [ "$(jqs '.migrated[0].claims')" = 2 ] && [ "$(jqs '.failed | length')" = 0 ] || fail "migrate: $STDOUT"
BACKUP=$(jqs .backup)
case "$BACKUP" in "$NARU_HOME/kb-backups/kb-"*) ;; *) fail "backup path: $BACKUP" ;; esac
[ -f "$BACKUP/topics/mig/bar.md" ] && ! grep -q '\^c-' "$BACKUP/topics/mig/bar.md" || fail "backup must hold the note as it was"
[ "$(tail -n +$((PLOG0 + 1)) "$P_LOG" | cut -d'|' -f2 | grep -c '^naru kb migrate$')" = 1 ] || fail "one migrate call per note"
grep -q '<<<DATA' "$STUB_DIR/prompt-migrate" && grep -q 'claude -p' "$STUB_DIR/prompt-migrate" && grep -q 'claude --bg' "$STUB_DIR/prompt-migrate" || fail "the prompt must fence the note and teach the session values"
run 0 "$MESA" kb show topics/mig/bar.md
[ "$(jqs .id)" = 11111111-1111-4111-8111-111111111111 ] && [ "$(jqs '.sessions | join(",")')" = s-one ] || fail "id and sessions kept: $STDOUT"
run 0 "$MESA" kb claims --about reply-bar
[ "$(jqs 'length')" = 2 ] || fail "claims: $STDOUT"
[ "$(jqs '[.[] | select(.status == "superseded")] | length')" = 1 ] && [ "$(jqs '[.[] | select(.links.supersedes)] | length')" = 1 ] || fail "replaces becomes a supersedes edge and a superseded older claim: $STDOUT"
[ "$(jqs '[.[] | select(.from == "2026-10-01")] | length')" = 2 ] || fail "from is the note's own day, not the model's: $STDOUT"
grep -q 'ctx: session=claude-bg' "$KB/topics/mig/bar.md" || fail "ctx session written"
jq -e 'select(.op == "migrate" and .path == "topics/mig/bar.md")' "$KB/log.jsonl" >/dev/null || fail "log row"
ok "migrate-claims: one note rewritten in place (id, sessions kept; replaces -> supersedes edge, older superseded; from from the note's own day), backup taken, one call"
# an idempotent re-run: skipped, no backup, no call
PLOG1=$(wc -l < "$P_LOG" | tr -d ' ')
BEFORE_MD=$(cksum < "$KB/topics/mig/bar.md")
run 0 "$MESA" kb migrate-claims --paths topics/mig/bar.md
[ "$(jqs '.skipped[0].reason')" = "already migrated" ] && [ "$(jqs .backup)" = null ] && [ "$(jqs .model_calls.migrate)" = 0 ] && ! grep -q "^naru kb migrate$" <(tail -n +$((PLOG1 + 1)) "$P_LOG" | cut -d"|" -f2) && [ "$(cksum < "$KB/topics/mig/bar.md")" = "$BEFORE_MD" ] || fail "re-run must skip: $STDOUT"
ok "migrate-claims: a re-run skips the migrated note (no backup, no migrate call, file unchanged)"
# a note that mixes subjects is split, with a split row naming the original
MMIX=$(jq -nc --argjson a "$(mc a 'The gate is inert.' 'NEW:ambient gate|component|g#state' '' current)" \
  --argjson b "$(mc b 'The wake word works.' 'NEW:wake word|component|w#state' '' current)" \
  '{subjects:[{title:"Gate",slug:"gate",claims:[$a]},{title:"Wake word",slug:"gate",claims:[$b]}]}')
stage migrate "$MMIX"
run 0 "$MESA" kb migrate-claims --paths topics/mig/mixed.md
[ "$(jqs '.migrated[0].paths | length')" = 2 ] && [ "$(jqs '.migrated[0].paths[0]')" = topics/mig/mixed.md ] || fail "split paths: $STDOUT"
SPLIT=$(jqs '.migrated[0].paths[1]')
[ "$SPLIT" != topics/mig/mixed.md ] || fail "the second subject needs its own path"
run 0 "$MESA" kb show "$SPLIT"
SPLIT_ID=$(jqs .id)
[ "$SPLIT_ID" != 22222222-2222-4222-8222-222222222222 ] && [ "$(jqs '.sessions | join(",")')" = s-one ] || fail "the split-off note has a new id and the sessions: $STDOUT"
jq -e --arg n "$SPLIT_ID" 'select(.op == "split" and .note == $n and .into == $n and .from == "22222222-2222-4222-8222-222222222222" and .path == "topics/mig/mixed.md")' "$KB/sightings.jsonl" >/dev/null || fail "split row missing: $(tail -3 "$KB/sightings.jsonl")"
run 0 "$MESA" kb show topics/mig/mixed.md
[ "$(jqs .id)" = 22222222-2222-4222-8222-222222222222 ] && ! grep -q 'wake word works' "$KB/topics/mig/mixed.md" && grep -q 'wake word works' "$KB/$SPLIT" || fail "the original keeps path and id, the split note holds the other subject"
[ "$(jq -r 'select(.op == "create" and .path == "'"$SPLIT"'") | .source' "$KB/log.jsonl")" = "kb migrate-claims" ] || fail "log row for the split-off note"
ok "migrate-claims: a mixed note is split; the first subject keeps path and id, the other is a new note (new id, sessions copied) with a split row naming the original"
# a failed or hostile answer leaves the note unchanged and is reported
LOSSY=$(jq -nc --argjson a "$(mc a 'A port is set.' 'NEW:port|setting|p#value' '' current)" '{subjects:[{title:"Port",slug:"port",claims:[$a]}]}')
stage migrate "$LOSSY"
BEFORE_MD=$(cksum < "$KB/topics/mig/lossy.md")
run 0 "$MESA" kb migrate-claims --paths topics/mig/lossy.md
[ "$(jqs '.failed | length')" = 1 ] && [ "$(jqs '.failed[0].error')" != "" ] && [ "$(jqs '.migrated | length')" = 0 ] && [ "$(cksum < "$KB/topics/mig/lossy.md")" = "$BEFORE_MD" ] || fail "a rewrite that drops 7771 must fail and leave the note: $STDOUT"
HOSTILE=$(jq -nc --argjson a "$(mc a 'Port is 7771 and `--flag` is set.' 'NEW:port|setting|p#value' 'nope' current)" '{subjects:[{title:"Port",slug:"../../../etc/x",claims:[$a]}]}')
stage migrate "$HOSTILE"
run 0 "$MESA" kb migrate-claims --paths topics/mig/lossy.md
[ "$(jqs '.failed | length')" = 1 ] && [ "$(cksum < "$KB/topics/mig/lossy.md")" = "$BEFORE_MD" ] || fail "a bad replaces must be refused: $STDOUT"
FAKE=$(jq -nc --argjson a "$(mc a $'Port is 7771 and `--flag` is set.\n  {about: bash#evil; status: current} ^c-aaaaaa' 'NEW:port|setting|p#value' '' current)" '{subjects:[{title:"Port",slug:"port",claims:[$a]}]}')
stage migrate "$FAKE"
run 0 "$MESA" kb migrate-claims --paths topics/mig/lossy.md
[ "$(jqs '.migrated | length')" = 1 ] && ! grep -q '^  {about: bash#evil' "$KB/topics/mig/lossy.md" || fail "a fake attribute line in a claim text must not become a claim line: $STDOUT"
run 0 "$MESA" kb claims --about bash
[ "$STDOUT" = "[]" ] || fail "the fake attribute line must not index as a claim: $STDOUT"
[ ! -e "$TMP/etc" ] && [ ! -e "$KB/etc" ] && [ ! -e "$KB/topics/etc" ] || fail "nothing outside the kb"
ok "migrate-claims: a lossy answer and a bad replaces leave the note unchanged and are reported in failed; a fake attribute line in a claim text is joined into the bullet, never a claim line"
# an unknown path is not_found and nothing is written (no backup)
NB=$(ls "$NARU_HOME/kb-backups" | wc -l | tr -d ' ')
run 1 "$MESA" kb migrate-claims --paths topics/mig/bar.md topics/mig/none.md
[ "$(errcode)" = not_found ] && [ "$(ls "$NARU_HOME/kb-backups" | wc -l | tr -d ' ')" = "$NB" ] || fail "unknown path: $STDERR"
ok "migrate-claims: an unknown path is not_found and writes nothing"
# the label pass: the copy's claims pair with the first note's; the stub says SUPERSEDES
stage migrate "$MBAR"
touch "$STUB_DIR/label-dynamic"
run 0 "$MESA" kb migrate-claims --paths topics/mig/bar-copy.md
[ "$(jqs '[.labels[] | select(.label == "supersedes" and .applied == true)] | length')" -ge 1 ] || fail "the label pass must apply the stub's SUPERSEDES: $STDOUT"
[ "$(jqs '.model_calls.label')" -ge 1 ] || fail "label calls counted: $STDOUT"
run 0 "$MESA" kb conflicts --candidates
[ "$(jqs '[.[] | select(.kind == "claims")] | length')" = 0 ] || fail "no claim pair may be left after the labels: $STDOUT"
jq -e 'select(.op == "conflict-supersedes")' "$KB/sightings.jsonl" >/dev/null || fail "the label is logged as a conflict sighting"
rm -f "$STUB_DIR/label-dynamic"
ok "migrate-claims: the label pass labels the pair of the migrated claim with the first note's and applies the stub's SUPERSEDES (conflict-supersedes row), no candidate left"
# the subject-cluster call: two similar notes, two subjects; the answer unifies them and supersedes
CLU='The cluster bar was 7 (task 7001). It is now 9 (commit 9a9a9a9).'
mnote clu-a 44444444-4444-4444-8444-444444444444 "$CLU"
mnote clu-b 55555555-5555-4555-8555-555555555555 "$CLU"
for N in a:alpha b:beta; do
  stage migrate "$(jq -nc --argjson c "$(mc k "$CLU" "NEW:cluster bar|setting|x#${N#*:}" '' current)" '{subjects:[{title:"Clu",slug:"clu",claims:[$c]}]}')"
  run 0 "$MESA" kb migrate-claims --paths "topics/mig/clu-${N%%:*}.md"
  [ "$(jqs '.migrated | length')" = 1 ] || fail "migrate clu-${N%%:*}: $STDOUT"
done
[ "$(jqs '.clusters | length')" = 1 ] && [ "$(jqs '.model_calls.cluster')" -ge 1 ] || fail "the second note's run must make a cluster call: $STDOUT"
run 0 "$MESA" kb claims --about cluster-bar
CA=$(jqs '[.[] | select(.about == "cluster-bar#alpha")][0].id')
CB=$(jqs '[.[] | select(.about == "cluster-bar#beta")][0].id')
[ -n "$CA" ] && [ -n "$CB" ] && [ "$CA" != null ] || fail "the two subjects: $STDOUT"
stage cluster "$(jq -nc --arg a "$CA" --arg b "$CB" '{claims:[{id:$b,about:"cluster-bar#alpha"},{id:"c-ffffff",about:"cluster-bar#alpha"}],relations:[{kind:"supersedes",a:$b,b:$a,key:"",a_values:[],b_values:[],why:""},{kind:"supersedes",a:$a,b:"c-ffffff",key:"",a_values:[],b_values:[],why:""}]}')"
run 0 "$MESA" kb migrate-claims --paths topics/mig/clu-a.md topics/mig/clu-b.md
[ "$(jqs '.skipped | length')" = 2 ] && [ "$(jqs '[.clusters[].applied[]] | length')" = 1 ] && [ "$(jqs '[.clusters[].rewrites[]] | length')" = 1 ] && [ "$(jqs '[.clusters[].failed[]] | length')" -ge 1 ] || fail "the cluster answer: one about rewritten, one relation applied, the unknown id refused: $STDOUT"
run 0 "$MESA" kb claims --about cluster-bar#alpha
[ "$(jqs 'length')" = 2 ] && [ "$(jqs '[.[] | select(.status == "superseded")] | length')" = 1 ] && [ "$(jqs '[.[] | select(.links.supersedes)] | length')" = 1 ] || fail "after the cluster answer the two claims share an about and one supersedes the other: $STDOUT"
jq -e 'select(.op == "kb-cluster" and (.before | type) == "string")' "$KB/sightings.jsonl" >/dev/null || fail "the cluster edits are logged with before/after"
rm -f "$STUB_DIR/cluster.json"
ok "migrate-claims: the subject-cluster call rewrites an about, applies a supersedes (the unknown id refused) and logs kb-cluster rows with before/after"
# a CONTRADICTS label is confirmed before it is reported: overturned -> applied, held -> reported
CON='The con bar is 3 (task 3001).'
for N in con1-a con1-b con2-a con2-b; do mnote "$N" "$(printf '66666666-6666-4666-8666-%012d' "${#N}${RANDOM}")" "${CON/con/${N%-*}}"; done
# con1-b is a day later: the same day with nothing else to tell them apart is never a supersedes (naru task 3049)
perl -pi -e 's/2026-10-01/2026-10-05/' "$KB/topics/mig/con1-b.md"
for P in con1:label-contra con2:label-contra-hold; do
  touch "$STUB_DIR/${P#*:}"
  stage migrate "$(jq -nc --argjson c "$(mc k "${CON/con/${P%%:*}}" "NEW:${P%%:*} bar|setting|x#bar" '' current)" '{subjects:[{title:"Con",slug:"con",claims:[$c]}]}')"
  run 0 "$MESA" kb migrate-claims --paths "topics/mig/${P%%:*}-a.md"
  run 0 "$MESA" kb migrate-claims --paths "topics/mig/${P%%:*}-b.md"
  case "${P%%:*}" in
    con1)
      [ "$(jqs '.contradicts | length')" = 0 ] && [ "$(jqs '.model_calls.confirm')" = 1 ] && [ "$(jqs '[.labels[] | select(.overturned == "contradicts" and .label == "supersedes" and .applied == true)] | length')" = 1 ] || fail "an overturned CONTRADICTS must be applied, not reported: $STDOUT"
      run 0 "$MESA" kb claims --about con1-bar
      [ "$(jqs '[.[] | select(.status == "superseded")] | length')" = 1 ] || fail "the confirmation's SUPERSEDES is applied: $STDOUT" ;;
    con2)
      [ "$(jqs '.contradicts | length')" = 1 ] && [ "$(jqs '.model_calls.confirm')" = 1 ] || fail "a confirmed CONTRADICTS is reported: $STDOUT" ;;
  esac
  rm -f "$STUB_DIR/${P#*:}"
done
ok "migrate-claims: a CONTRADICTS label gets one confirmation call; one overturned by it (SUPERSEDES) is applied and not reported, one it holds is reported (model_calls.confirm counted)"
# ---- same-day contradictions are reported, never superseded (naru task 3049) ----
# Three planted pairs of opposite statements of one day, none with a sign of
# which is newer (modelled on the 3048 audit's plant.sh); the stub's cluster
# answer and its label call both guess SUPERSEDES. A control pair whose newer
# claim says `now` IS superseded. Recall is planted_contradictions_reported=N/N.
KB="$TMP/kb-plant"
export NARU_KB_DIR="$KB" NARU_HOME="$TMP/plant-home"
mkdir -p "$KB/topics/plant"
pn() { # pn <slug> <note id> <claim id> <about> <text> [<more attributes>]
  printf -- '---\nid: %s\ntitle: Plant %s\ntags: plant\nsessions: s-one\nupdated: 2026-11-03T10:00:00Z\n---\n- %s\n  {about: %s; from: 2026-11-03; status: current; kind: fact%s} ^%s\n' "$2" "$1" "$5" "$4" "${6:-}" "$3" > "$KB/topics/plant/$1.md"
}
pn wake-a 77777777-7777-4777-8777-000000000001 c-aa0001 wake-detector#muted-audio 'The wake word detector ignores all audio while the owner mic is muted.'
pn wake-b 77777777-7777-4777-8777-000000000002 c-aa0002 wake-detector#muted-audio 'The wake word detector still processes all audio while the owner mic is muted.'
pn amb-a 77777777-7777-4777-8777-000000000003 c-aa0003 ambient#retention 'Ambient transcripts are kept for 10 minutes before being deleted.'
pn amb-b 77777777-7777-4777-8777-000000000004 c-aa0004 ambient#retention 'Ambient transcripts are never deleted and are kept forever.'
pn live-a 77777777-7777-4777-8777-000000000005 c-aa0005 live-agent#model 'The naru live main agent runs on the opus model.'
pn live-b 77777777-7777-4777-8777-000000000006 c-aa0006 live-agent#model 'The naru live main agent runs on the haiku model, never opus.'
pn cache-a 77777777-7777-4777-8777-000000000009 c-aa0009 build-cache#size 'The build cache lives in /tmp and is 4 GB.'
pn cache-b 77777777-7777-4777-8777-000000000010 c-aa0010 build-cache#size 'The build cache lives in ~/Library/Caches and is 9 GB.'
pn bar-a 77777777-7777-4777-8777-000000000007 c-aa0007 reply-bar#limit 'The reply bar limit is 5 for the voice agent.'
pn bar-b 77777777-7777-4777-8777-000000000008 c-aa0008 reply-bar#limit 'The reply bar limit is now 9 for the voice agent.'
stage cluster "$(jq -nc '{claims:[],relations:[
  {kind:"supersedes",a:"c-aa0002",b:"c-aa0001",key:"",a_values:[],b_values:[],why:""},
  {kind:"supersedes",a:"c-aa0004",b:"c-aa0003",key:"",a_values:[],b_values:[],why:""}]}')"
touch "$STUB_DIR/label-dynamic"
PLANT_PATHS=$(cd "$KB" && ls topics/plant/*.md | tr '\n' ' ')
# shellcheck disable=SC2086
run 0 "$MESA" kb migrate-claims --paths $PLANT_PATHS
rm -f "$STUB_DIR/label-dynamic" "$STUB_DIR/cluster.json"
PLANTED=0
for P in c-aa0001:c-aa0002 c-aa0003:c-aa0004 c-aa0005:c-aa0006 c-aa0009:c-aa0010; do
  if jq -e --arg a "${P%%:*}" --arg b "${P##*:}" '[.contradicts[] | [.a, .b] | sort] | any(. == ([$a, $b] | sort))' <<<"$STDOUT" >/dev/null; then PLANTED=$((PLANTED + 1)); fi
done
echo "planted_contradictions_reported=$PLANTED/4"
[ "$PLANTED" = 4 ] || fail "every same-day pair with opposite values must be reported as a contradiction, none superseded: $STDOUT"
run 0 "$MESA" kb claims --about wake-detector#muted-audio
[ "$(jqs '[.[] | select(.status != "current")] | length')" = 0 ] || fail "a same-day guess must retire nothing: $STDOUT"
run 0 "$MESA" kb claims --about reply-bar#limit
[ "$(jqs '[.[] | select(.id == "c-aa0007" and .status == "superseded")] | length')" = 1 ] || fail "the control pair (now) must be superseded: $STDOUT"
run 0 "$MESA" kb conflicts --candidates
[ "$(jqs '[.[] | select(.kind == "claims")] | length')" = 4 ] || fail "the four planted pairs stay candidates, the control does not: $STDOUT"
# the workflow's own path: `kb conflicts --apply` with a SUPERSEDES label on a same-day pair is echoed, not written
printf '%s\n' '{"a":"c-aa0005","b":"c-aa0006","label":"supersedes","claim":"c-aa0006"}' > "$TMP/plant-apply.jsonl"
run 0 "$MESA" kb conflicts --apply "$TMP/plant-apply.jsonl"
[ "$(jqs '.applied | length')" = 0 ] && [ "$(jqs '.contradicts | length')" = 1 ] && [ "$(jqs '.contradicts[0].why' | grep -c same-date)" = 1 ] || fail "a same-day supersedes label from the workflow must be echoed as contradicts: $STDOUT"
run 0 "$MESA" kb claims --about live-agent#model
[ "$(jqs '[.[] | select(.status != "current")] | length')" = 0 ] || fail "nothing retired by the same-day label: $STDOUT"
ok "same-day pairs: planted_contradictions_reported=$PLANTED/4 (the cluster step's and the label call's SUPERSEDES guesses go to confirmation and are reported), the control pair with 'now' is superseded"
# Same-day sequences the claims themselves settle (naru task 3063), modelled on
# the four false-contradiction kinds of the 3049 fixture runs: a later fix with
# a task number, a claim that overturns "the earlier" one, a claim linking the
# other's note, and a measurement beside the bar it is judged by. None is
# reported, on each path; a planted same-day contradiction among them still is.
KB="$TMP/kb-seq"
export NARU_KB_DIR="$KB" NARU_HOME="$TMP/seq-home"
mkdir -p "$KB/topics/plant"
# the workflow path (`kb conflicts --apply`): a wrong-way supersedes (ids with ^) and two contradicts labels
pn fix-a 77777777-7777-4777-8777-000000000101 c-ab0001 wake-fix#scope 'The server needed no change for the wake fix.' '; ev: commit abc1234, task 812'
pn fix-b 77777777-7777-4777-8777-000000000102 c-ab0002 wake-fix#scope 'The wake fix must restart the daemon and re-enable the hook.'
pn keepalive-timer 77777777-7777-4777-8777-000000000105 c-ab0005 keepalive#timing 'The keep-alive timer counts awake time only.'
pn keepalive-ping 77777777-7777-4777-8777-000000000106 c-ab0006 keepalive#timing 'The keep-alive ping fires 30 minutes after the last activity. See [[keepalive-timer]].'
pn loud-a 77777777-7777-4777-8777-000000000107 c-ab0007 reply#loudness 'Peak reply loudness is about 0.0040, which clears 0.002.'
pn loud-b 77777777-7777-4777-8777-000000000108 c-ab0008 reply#loudness 'Measured reply loudness was 0.0011 on and 0.0041 off, under the 0.005 bar.'
printf '%s\n' '{"a":"^c-ab0001","b":"^c-ab0002","label":"supersedes","claim":"^c-ab0002"}' \
  '{"a":"c-ab0005","b":"c-ab0006","label":"contradicts","why":"x"}' \
  '{"a":"c-ab0007","b":"c-ab0008","label":"contradicts","why":"x"}' > "$TMP/seq-apply.jsonl"
run 0 "$MESA" kb conflicts --apply "$TMP/seq-apply.jsonl"
[ "$(jqs '.applied | length')" = 3 ] && [ "$(jqs '.contradicts | length')" = 0 ] || fail "same-day sequences labelled on the workflow path are applied, none echoed as contradicts: $STDOUT"
run 0 "$MESA" kb claims --about wake-fix#scope
[ "$(jqs '[.[] | select(.id == "c-ab0002" and .status == "superseded")] | length')" = 1 ] || fail "the task-numbered fix supersedes the other, against the label's direction: $STDOUT"
for A in keepalive#timing reply#loudness; do
  run 0 "$MESA" kb claims --about "$A"
  [ "$(jqs '[.[] | select(.status == "current")] | length')" = 2 ] && [ "$(jqs '[.[] | select(.links.refines)] | length')" = 1 ] || fail "$A: both stay current, one refines the other: $STDOUT"
done
# the label pass, SUPERSEDES guesses (the second claim, whichever it is)
pn fix2-a 77777777-7777-4777-8777-000000000111 c-ab0011 hook-fix#scope 'The client needed no change for the hook fix.' '; ev: task 813'
pn fix2-b 77777777-7777-4777-8777-000000000112 c-ab0012 hook-fix#scope 'The hook fix must reload the agent and clear the cache.'
pn msg-a 77777777-7777-4777-8777-000000000103 c-ab0003 helper#queued-message 'A queued message reaches a running helper at once, which overturns the earlier test.'
pn msg-b 77777777-7777-4777-8777-000000000104 c-ab0004 helper#queued-message 'A running helper keeps its old orders until it is resumed.'
touch "$STUB_DIR/label-dynamic"
run 0 "$MESA" kb migrate-claims --paths topics/plant/fix2-a.md topics/plant/fix2-b.md topics/plant/msg-a.md topics/plant/msg-b.md
rm -f "$STUB_DIR/label-dynamic"
[ "$(jqs '.contradicts | length')" = 0 ] && [ "$(jqs '[.labels[] | select(.rule == "same-day-sign" and .applied == true)] | length')" = 2 ] || fail "the label pass settles both SUPERSEDES guesses by their signs, none reported: $STDOUT"
run 0 "$MESA" kb claims --about hook-fix#scope
[ "$(jqs '[.[] | select(.id == "c-ab0012" and .status == "superseded")] | length')" = 1 ] || fail "the task-numbered fix is the newer: $STDOUT"
run 0 "$MESA" kb claims --about helper#queued-message
[ "$(jqs '[.[] | select(.id == "c-ab0004" and .status == "superseded")] | length')" = 1 ] || fail "the claim overturning the earlier one supersedes it: $STDOUT"
# the label pass, CONTRADICTS labels the confirmation holds: a link and a measurement are settled, the planted pair is reported
pn idle-timer 77777777-7777-4777-8777-000000000113 c-ab0013 idle#timing 'The idle timer pauses while the Mac sleeps.'
pn idle-ping 77777777-7777-4777-8777-000000000114 c-ab0014 idle#timing 'The idle ping fires 20 minutes after the last turn. See [[idle-timer]].'
pn rms-a 77777777-7777-4777-8777-000000000115 c-ab0015 cue#rms 'Cue RMS in the harness is about 0.010, which clears the 0.004 bar.'
pn rms-b 77777777-7777-4777-8777-000000000116 c-ab0016 cue#rms 'Measured cue RMS was 0.003 and 0.011 in two runs.'
pn lat-a 77777777-7777-4777-8777-000000000117 c-ab0017 startup#latency 'Measured startup latency is 5 ms.'
pn lat-b 77777777-7777-4777-8777-000000000118 c-ab0018 startup#latency 'Startup latency is 50 ms.'
pn width-a 77777777-7777-4777-8777-000000000119 c-ab0019 reply-bar#width 'Measured reply bar width is 5 px, under the limit.'
pn width-b 77777777-7777-4777-8777-000000000120 c-ab0020 reply-bar#width 'The reply bar width is 50 px, the limit.'
touch "$STUB_DIR/label-contra-hold"
run 0 "$MESA" kb migrate-claims --paths topics/plant/idle-timer.md topics/plant/idle-ping.md topics/plant/rms-a.md topics/plant/rms-b.md topics/plant/lat-a.md topics/plant/lat-b.md topics/plant/width-a.md topics/plant/width-b.md
rm -f "$STUB_DIR/label-contra-hold"
[ "$(jqs '.contradicts | length')" = 2 ] && [ "$(jqs '[.contradicts[] | [.a, .b] | sort] | sort == [["c-ab0017", "c-ab0018"], ["c-ab0019", "c-ab0020"]]')" = true ] || fail "only the two planted measured-figure contradictions are reported: $STDOUT"
[ "$(jqs '[.labels[] | select((.rule == "same-day-link" or .rule == "same-day-measured") and .applied == true)] | length')" = 2 ] || fail "the link and the measurement pairs are settled as refines: $STDOUT"
run 0 "$MESA" kb conflicts --candidates
[ "$(jqs '[.[] | select(.kind == "claims")] | length')" = 2 ] || fail "only the planted pairs are left candidates: $STDOUT"
ok "same-day sequences: a task-numbered fix, an overturned earlier claim, a linked note and a measurement are settled (supersedes/refines) on the workflow and both label-pass paths, none reported; two planted measured-figure contradictions still are"

# ---- a lossy or failed note is left as it was, logged and not retried (naru task 3049) ----
KB="$TMP/kb-lim"
export NARU_KB_DIR="$KB" NARU_HOME="$TMP/lim-home"
mkdir -p "$KB/topics/lim"
mnote() { # mnote <slug> <id> <body>
  printf -- '---\nid: %s\ntitle: Note %s\ntags: lim\nsessions: s-one\nupdated: 2026-10-01T00:00:00Z\n---\n%s\n' "$2" "$1" "$3" > "$KB/topics/lim/$1.md"
}
mnote l1 88888888-8888-4888-8888-000000000001 'The lim bar is 3 and port 8080 is open.'
mnote l2 88888888-8888-4888-8888-000000000002 'The lim bar is 3 and port 9090 is open.'
for N in l3 l4 l5 l6; do mnote "$N" "88888888-8888-4888-8888-0000000000${N#l}0" 'The lim bar is 3.'; done
mnote lossy 88888888-8888-4888-8888-0000000000aa 'The lim bar is 3. The detector must never run while the microphone is muted at night.'
LIM=$(jq -nc --argjson a "$(mc a 'The lim bar is 3.' 'NEW:lim bar|setting|x#bar' '' current)" '{subjects:[{title:"Lim",slug:"lim",claims:[$a]}]}')
stage migrate "$LIM"
run 0 "$MESA" kb migrate-claims --limit 2
[ "$(jqs '.migrated | length')" = 2 ] && [ "$(jqs '.tried')" = 4 ] && [ "$(jqs '.failed | length')" = 2 ] || fail "--limit 2 caps the notes migrated and tries on past failures: $STDOUT"
[ "$(jqs '[.migrated[].path] | join(",")')" = "topics/lim/l3.md,topics/lim/l4.md" ] || fail "path order: $STDOUT"
[ "$(jq -s '[.[] | select(.op == "migrate-failed")] | length' "$KB/log.jsonl")" = 2 ] && jq -se 'map(select(.op == "migrate-failed")) | all(.note and .path and (.hash | length) > 0)' "$KB/log.jsonl" >/dev/null || fail "a failed note gets a migrate-failed row with its path, note id and body hash"
run 0 "$MESA" kb migrate-claims --limit 2
[ "$(jqs '.retry_skipped')" = 2 ] && [ "$(jqs '[.migrated[].path] | join(",")')" = "topics/lim/l5.md,topics/lim/l6.md" ] && [ "$(jqs '.tried')" = 2 ] || fail "a note unchanged since it failed is not retried without --paths: $STDOUT"
BEFORE_L1=$(cksum < "$KB/topics/lim/l1.md")
run 0 "$MESA" kb migrate-claims --paths topics/lim/l1.md
[ "$(jqs '.failed | length')" = 1 ] && [ "$(jqs '.tried')" = 1 ] && [ "$(cksum < "$KB/topics/lim/l1.md")" = "$BEFORE_L1" ] || fail "--paths always tries: $STDOUT"
# lossy: the claim holds every detail but drops a sentence: written with one
# more claim holding the sentence verbatim, migrated with a fallback (naru task 3076)
LOSSY2=$(jq -nc --argjson a "$(mc a 'The lim bar is 3.' 'NEW:lim bar|setting|x#bar' '' current)" '{subjects:[{title:"Lim",slug:"lim",claims:[$a]}]}')
stage migrate "$LOSSY2"
run 0 "$MESA" kb migrate-claims --paths topics/lim/lossy.md
[ "$(jqs '.lossy')" = null ] && [ "$(jqs '.migrated | length')" = 1 ] && [ "$(jqs '.migrated[0].fallback | length')" -ge 1 ] || fail "a lossy answer is migrated with a fallback: $STDOUT"
grep -q '^- The detector must never run while the microphone is muted at night\.$' "$KB/topics/lim/lossy.md" && [ "$(ls "$KB/topics/lim" | wc -l | tr -d ' ')" = 7 ] || fail "the dropped sentence is a verbatim claim, no split notes"
jq -se 'map(select(.op == "migrate-lossy")) | length == 0' "$KB/log.jsonl" >/dev/null || fail "no migrate-lossy row is written any more"
run 0 "$MESA" kb metrics
[ "$(jqs '.migrated_notes')" = 5 ] || fail "kb metrics counts the notes written (5: l3 to l6 and lossy): $STDOUT"
rm -f "$KB/cluster-pending.json" # no cluster answer is staged here, so the cluster is waiting for a redo
run 0 "$MESA" kb migrate-claims
[ "$(jqs '.retry_skipped')" = 2 ] && [ "$(jqs '.backup')" = null ] && [ "$(jqs '.tried')" = 0 ] || fail "nothing left to try: l1 and l2 are unchanged since they failed: $STDOUT"
# a model outage is no verdict on the note: no migrate-failed row, tried again next run
mnote l7 88888888-8888-4888-8888-000000000007 'The lim bar is 3.'
touch "$STUB_DIR/fail"
run 0 "$MESA" kb migrate-claims --limit 1
rm -f "$STUB_DIR/fail"
[ "$(jqs '.failed | length')" -ge 1 ] && [ "$(jqs '.migrated | length')" = 0 ] || fail "a model call error fails the note: $STDOUT"
[ "$(jq -s '[.[] | select(.op == "migrate-failed" and (.path | endswith("/l7.md")))] | length' "$KB/log.jsonl")" = 0 ] || fail "a model call error must not be logged as migrate-failed with a body hash"
run 0 "$MESA" kb migrate-claims --limit 1
[ "$(jqs '[.migrated[].path] | join(",")')" = "topics/lim/l7.md" ] || fail "the note an outage failed is tried again: $STDOUT"
ok "migrate-claims: --limit counts only notes migrated whole (tried 4 of 3n=6), failed notes are logged (migrate-failed with a body hash), left unchanged, and skipped until edited; --paths always tries; a lossy answer is written with its dropped sentence as a verbatim claim"

# ---- --budget bounds a slow model: what fit is kept, the rest is the next run's (naru task 3056) ----
KB="$TMP/kb-budget"
export NARU_KB_DIR="$KB" NARU_HOME="$TMP/budget-home"
mkdir -p "$KB/topics/lim"
# 24 notes: four are asked about at once (naru task 3075; --workers 4, the
# default is 10 since task 3080), so 8 would all fit in the notes' 3 s.
for N in $(seq 10 33); do mnote "b$N" "77777777-7777-4777-8777-0000000000$N" 'The lim bar is 3.'; done
stage migrate "$LIM"
touch "$STUB_DIR/slowish"
run 0 "$MESA" kb migrate-claims --budget 5 --workers 4
rm -f "$STUB_DIR/slowish"
M=$(jqs '.migrated | length'); U=$(jqs '.unreached')
[ "$(jqs '.out_of_time')" = true ] && [ "$M" -ge 1 ] && [ "$U" -ge 1 ] && [ $((M + U)) = 24 ] && [ "$(jqs '.failed | length')" = 0 ] || fail "a slow batch stops taking notes inside its budget: $STDOUT"
run 0 "$MESA" kb migrate-claims --budget 600
[ "$(jqs '.migrated | length')" = "$U" ] && [ "$(jqs '.out_of_time')" = false ] && [ "$(jqs '.unreached')" = 0 ] || fail "the next run takes exactly the notes left: $STDOUT"
[ "$(jq -s '[.[] | select(.op == "migrate")] | length' "$KB/log.jsonl")" = 24 ] && [ "$(jq -s '[.[] | select(.op == "migrate") | .path] | unique | length' "$KB/log.jsonl")" = 24 ] && [ "$(sed -n 's/^id: //p' "$KB"/topics/lim/b??.md | sort -u | wc -l | tr -d ' ')" = 24 ] || fail "no note migrated twice, every id kept"
# a hung call ends with the budget, is no verdict on the note, and the command still succeeds
mnote b9 77777777-7777-4777-8777-000000000009 'The lim bar is 3.'
touch "$STUB_DIR/slow"
T0=$SECONDS
run 0 "$MESA" kb migrate-claims --budget 3
rm -f "$STUB_DIR/slow"
[ $((SECONDS - T0)) -lt 15 ] && [ "$(jqs '.out_of_time')" = true ] && [ "$(jqs '.migrated | length')" = 0 ] || fail "a call's timeout ends with the budget ($((SECONDS - T0)) s): $STDOUT"
[ "$(jq -s '[.[] | select(.op == "migrate-failed")] | length' "$KB/log.jsonl")" = 0 ] || fail "a note cut by the budget is not logged as failed"
ok "migrate-claims: --budget keeps what fit ($M of 24), the next run takes the other $U with 0 duplicates, and a hung call ends with the budget"

# ---- an expired Claude login (naru task 2874) ----
KB="$TMP/kb-login"
export NARU_KB_DIR="$KB" NARU_HOME="$TMP/login-home"
mkdir -p "$KB/topics/lim"
for N in $(seq 10 15); do mnote "g$N" "55555555-5555-4555-8555-0000000000$N" 'The lim bar is 3.'; done
stage migrate "$LIM"
stage cluster '{"claims":[],"relations":[]}'
SUM0=$(cat "$KB"/topics/lim/*.md | cksum)
PLOG0=$(wc -l < "$P_LOG" | tr -d ' ')
touch "$STUB_DIR/login-expired"
run 1 "$MESA" kb migrate-claims --workers 1
rm -f "$STUB_DIR/login-expired"
jq -e '.error.code == "unavailable" and (.error.message | test("Claude login expired, run `claude auth login`"))' <<<"$STDERR" >/dev/null || fail "an expired login is unavailable with the login message: $STDERR"
[ -z "$STDOUT" ] && [ "$(cat "$KB"/topics/lim/*.md | cksum)" = "$SUM0" ] && [ ! -e "$NARU_HOME/kb-backups" ] && [ ! -e "$KB/log.jsonl" ] && [ ! -e "$KB/cluster-pending.json" ] || fail "nothing is written: no report, note, backup, log or pending file"
[ "$(tail -n +$((PLOG0 + 1)) "$P_LOG" | cut -d'|' -f2 | tr '\n' ,)" = "naru kb login," ] || fail "one login call and no other: $(tail -n +$((PLOG0 + 1)) "$P_LOG")"
ok "migrate-claims: an expired login is found by one call before anything is processed (exit 1, unavailable, the login message, nothing written)"
echo 2 > "$STUB_DIR/login-after"; rm -f "$STUB_DIR/login-count"
run 1 "$MESA" kb migrate-claims --workers 1
rm -f "$STUB_DIR/login-after" "$STUB_DIR/login-count"
jq -e '.error.code == "unavailable" and (.error.message | test("claude auth login"))' <<<"$STDERR" >/dev/null || fail "a login lost mid-run is unavailable: $STDERR"
[ "$(jqs '.migrated | length')" = 2 ] && [ "$(jqs '.unreached')" = 3 ] && [ "$(jqs '.failed | length')" = 1 ] && [ "$(jqs '.model_calls.label')" = 0 ] && [ "$(jqs '.login_error | test("Failed to authenticate")')" = true ] || fail "the run stops at the login error, report printed: $STDOUT"
[ "$(jq -c '[.[].notes[]] | sort' "$KB/cluster-pending.json")" = "$(jq -c '[.migrated[].path] | sort' <<<"$STDOUT")" ] || fail "checkpoint: the migrated notes are pending for the cluster pass: $(cat "$KB/cluster-pending.json")"
FIRST=$(jq -c '[.migrated[].path]' <<<"$STDOUT")
[ "$(jq -s '[.[] | select(.op == "migrate-failed")] | length' "$KB/log.jsonl")" = 0 ] || fail "a login error is no verdict on a note"
run 0 "$MESA" kb migrate-claims --workers 1
[ "$(jqs '.migrated | length')" = 4 ] && [ "$(jqs '.login_error')" = null ] && [ "$(jq -c --argjson f "$FIRST" '[.migrated[].path | select(IN($f[]))]' <<<"$STDOUT")" = '[]' ] && [ "$(jqs '.model_calls.cluster')" -ge 1 ] && [ ! -e "$KB/cluster-pending.json" ] || fail "the re-run takes only the 4 left and clusters the first run's notes: $STDOUT"
[ "$(jq -s '[.[] | select(.op == "migrate")] | length' "$KB/log.jsonl")" = 6 ] && [ "$(jq -s '[.[] | select(.op == "migrate") | .path] | unique | length' "$KB/log.jsonl")" = 6 ] && [ "$(sed -n 's/^id: //p' "$KB"/topics/lim/g??.md | sort -u | wc -l | tr -d ' ')" = 6 ] && [ "$(grep -l '\^c-' "$KB"/topics/lim/g??.md | wc -l | tr -d ' ')" = 6 ] || fail "every note migrated exactly once, every id kept"
ok "migrate-claims: a login lost after 2 notes stops cleanly (exit 1, report printed, the 2 kept and pending for clustering, no migrate-failed row); the re-run migrates only the other 4 (6 of 6, no duplicates, no losses)"

# a cluster pass the budget cuts is kept in cluster-pending.json and redone by the next batch
KB="$TMP/kb-budget-cluster"
export NARU_KB_DIR="$KB" NARU_HOME="$TMP/budget-cluster-home"
mkdir -p "$KB/topics/lim"
for N in 1 2; do mnote "c$N" "66666666-6666-4666-8666-00000000000$N" 'The lim bar is 3.'; done
stage cluster '{"claims":[],"relations":[]}'
run 0 "$MESA" kb migrate-claims --budget 600
[ "$(jqs '.migrated | length')" = 2 ] && [ "$(jqs '.cluster_pending')" = 0 ] || fail "setup: $STDOUT"
printf '[["topics/lim/c1.md","topics/lim/c2.md"]]' > "$KB/cluster-pending.json"
run 0 "$MESA" kb migrate-claims --budget 0
[ "$(jqs '.cluster_pending')" = 1 ] && [ "$(jqs '.model_calls.cluster')" = 0 ] && [ "$(jqs '[.clusters[] | select(.cut)] | length')" = 1 ] && [ -s "$KB/cluster-pending.json" ] || fail "a cut cluster stays pending, with no call: $STDOUT"
run 0 "$MESA" kb migrate-claims --budget 600
[ "$(jqs '.model_calls.cluster')" -ge 1 ] && [ "$(jqs '.cluster_pending')" = 0 ] && [ "$(jqs '.migrated | length')" = 0 ] && [ ! -e "$KB/cluster-pending.json" ] || fail "the next batch redoes it, migrating nothing again: $STDOUT"
# a redo whose call fails keeps the group; a group whose notes are gone is dropped, not kept for ever
printf '[["topics/lim/c1.md","topics/lim/c2.md"]]' > "$KB/cluster-pending.json"
touch "$STUB_DIR/fail"
run 0 "$MESA" kb migrate-claims --budget 600
rm -f "$STUB_DIR/fail"
[ "$(jqs '.cluster_pending')" = 1 ] && [ "$(jqs '.backup')" != null ] && [ -s "$KB/cluster-pending.json" ] || fail "a failed call keeps the group pending, and a redo is backed up: $STDOUT"
printf '[["topics/lim/gone1.md","topics/lim/gone2.md"]]' > "$KB/cluster-pending.json"
run 0 "$MESA" kb migrate-claims --budget 600
[ "$(jqs '.cluster_pending')" = 0 ] && [ ! -e "$KB/cluster-pending.json" ] || fail "a group with no note left is dropped: $STDOUT"
ok "migrate-claims: a cluster the budget cut or a failed call left is redone by the next batch; a group with no note left is dropped"

# ---- a restated pair keeps both abouts (naru task 3049) ----
KB="$TMP/kb-restate"
export NARU_KB_DIR="$KB" NARU_HOME="$TMP/restate-home"
mkdir -p "$KB/topics/rs"
RTXT='The wake word detector ignores all audio while the owner microphone is muted today.'
for N in a:1:rs-one b:2:rs-two; do
  IFS=: read -r SL DG AB <<<"$N"
  printf -- '---\nid: 99999999-9999-4999-8999-00000000000%s\ntitle: Restate %s\ntags: rs\nsessions: s-one\nupdated: 2026-11-0%sT10:00:00Z\n---\n- %s\n  {about: %s#same; from: 2026-11-0%s; status: current; kind: fact} ^c-bb000%s\n' "$DG" "$SL" "$DG" "$RTXT" "$AB" "$DG" "$DG" > "$KB/topics/rs/$SL.md"
done
run 0 "$MESA" kb migrate-claims --paths topics/rs/a.md topics/rs/b.md
[ "$(jqs '[.clusters[].rules[] | select(.rule == "restated")] | length')" = 1 ] || fail "the restated rule links the pair: $STDOUT"
run 0 "$MESA" kb claims --about rs-one#same
[ "$(jqs 'length')" = 1 ] && [ "$(jqs '.[0].id')" = c-bb0001 ] || fail "the earlier claim keeps its about: $STDOUT"
run 0 "$MESA" kb claims --about rs-two#same
[ "$(jqs 'length')" = 1 ] && [ "$(jqs '.[0].id')" = c-bb0002 ] && [ "$(jqs '.[0].links["same-as"] | length')" = 1 ] || fail "the later claim keeps its about and holds the same-as edge: $STDOUT"
ok "migrate-claims: the restated rule links same-as and never rewrites an about"

KB=$OLD_KB
export NARU_KB_DIR="$KB"
if [ -n "$OLD_HOME" ]; then export NARU_HOME="$OLD_HOME"; else unset NARU_HOME; fi

# ---- KB cleanup workflow: batch migration, fixture, unchanged metrics line (naru task 3049) ----
# The workflow's own nodes run in order under a stub claude and a stub naru that answers `kb migrate-claims` from
# files and hands everything else to the real binary; a stub fixture script stands for scripts/kb-conflict-fixture.sh.
OLD_KB=$KB
OLD_HOME=${NARU_HOME:-}
KB="$TMP/kb-wf"
export NARU_KB_DIR="$KB" NARU_HOME="$TMP/wf-home"
mkdir -p "$KB/topics/wf" "$NARU_HOME" "$TMP/wbin"
cat > "$TMP/wbin/naru" <<STUB
#!/usr/bin/env bash
if [ "\$1 \$2" = "kb migrate-claims" ]; then
  echo "\$*" >> "$STUB_DIR/migrate-args"
  [ ! -e "$STUB_DIR/migrate-out" ] || cat "$STUB_DIR/migrate-out"
  exit "\$(cat "$STUB_DIR/migrate-rc" 2>/dev/null || echo 0)"
fi
exec "$(pwd)/target/debug/naru" "\$@"
STUB
chmod +x "$TMP/wbin/naru"
wfnote() { # wfnote <slug> <body> : an unmigrated note
  printf -- '---\ntitle: Wf %s\ntags: wf\nupdated: 2026-10-15T03:48:22Z\n---\n%s\n' "$1" "$2" > "$KB/topics/wf/$1.md"
}
wfnote plain "The wf plain note holds one ordinary fact about the widget."
perl -pi -e 's/^title: Wf plain/id: 11111111-1111-4111-8111-aaaaaaaaaaaa\ntitle: Wf plain/' "$KB/topics/wf/plain.md"
wfnote claimed "x"
printf -- '---\nid: 22222222-2222-4222-8222-bbbbbbbbbbbb\ntitle: Wf claimed\ntags: wf\nupdated: 2026-10-15T03:48:22Z\n---\n- The wf claimed note holds one claim.\n  {about: bash#wf-claimed; status: current} ^c-b001\n' > "$KB/topics/wf/claimed.md"
WNODES=("1 Read settings" "2 Backup" "2a Migrate" "2b Start" "3 Find dup" "4 Pick keepers" "5 Merge" "6 Pick long" "7 Rewrite" "8 Apply safe" "9 Find conflict" "10 Judge" "11 Flag" "12 Pick notes" "13 Propose" "14 Apply safe moves" "15 Rebuild" "16 KB metrics" "17 Summary")
wfrun() { # wfrun <input> -> every node in order; every node must succeed
  : > "$TMP/wf.out"
  local t
  for t in "${WNODES[@]}"; do
    PATH="$TMP/wbin:$CBIN:$PATH" NARU_INPUT="$1" bash -c "$(node "$t")" >> "$TMP/wf.out" 2>&1 || fail "workflow node '$t' failed: $(tail -15 "$TMP/wf.out")"
  done
  WD=$(cat "$NARU_HOME/kb-cleanup/current")
}
wfmetrics() { jq -sc "$1" "$KB/metrics.jsonl"; }
migout() { jq -nc --argjson m "$1" --argjson l "$2" --argjson f "$3" \
  '{backup: "b", migrated: [range($m) | {path: "topics/wf/m\(.).md", paths: [], claims: 1}], lossy: [range($l) | {path: "topics/wf/l\(.).md", paths: [], claims: 1, dropped: ["x"]}], skipped: [], failed: [range($f) | {path: "topics/wf/f\(.).md", error: "does not re-parse"}], errors: [], model_calls: {}}' > "$STUB_DIR/migrate-out"; }

# 1. a pass that runs: the migrate step reports its counts and problem paths, a metrics line says unchanged=false
rm -f "$STUB_DIR/migrate-args" "$STUB_DIR/migrate-rc" "$STUB_DIR/judge-calls"
migout 2 1 1
wfrun ""
grep -q '^SKIP=0' "$WD/settings.env" || fail "a first pass must run: $(cat "$WD/settings.env")"
grep -q -- '--limit 50' "$STUB_DIR/migrate-args" || fail "the batch defaults to --limit 50: $(cat "$STUB_DIR/migrate-args")"
grep -q -- '--budget 1500' "$STUB_DIR/migrate-args" || fail "the batch is bounded to 1500 s: $(cat "$STUB_DIR/migrate-args")"
grep -q '^migrate=ok migrated=2 lossy=1 failed=1 tried=4 errors=0 batch=50 out_of_time=false unreached=0 cluster_dropped=0$' "$WD/summary.txt" || fail "migrate summary: $(cat "$WD/summary.txt")"
[ "$(jq '.migrated | length' "$WD/migrate.json")" = 2 ] || fail "the report is kept as migrate.json"
[ "$(cat "$WD/migrate-problems.txt")" = "$(printf 'lossy: topics/wf/l0.md\nfailed: topics/wf/f0.md: does not re-parse')" ] || fail "lossy and failed paths are logged: $(cat "$WD/migrate-problems.txt")"
grep -q 'lossy: topics/wf/l0.md' "$TMP/wf.out" || fail "the node logs the problem paths"
grep -q '^fixture=skipped (no fixture' "$WD/summary.txt" && grep -q 'fixture=skipped' "$WD/report.txt" || fail "no fixture named: fixture=skipped in the report: $(cat "$WD/report.txt")"
grep -q '^migrate=ok' "$WD/report.txt" || fail "the pass report summarises the migration"
[ "$(wfmetrics 'length')" = 1 ] && [ "$(wfmetrics '.[0].unchanged')" = false ] && [ "$(wfmetrics '.[0].fixture_contradicts')" = null ] || fail "a pass that ran appends one unchanged=false line, fixture null: $(cat "$KB/metrics.jsonl")"
[ "$(cat "$NARU_HOME/kb-cleanup/migrate-pending")" = 1 ] || fail "a batch that migrated something leaves migrate-pending=1"
ok "kb cleanup: the migrate step runs --limit 50 after the backup, keeps migrate.json, logs lossy and failed paths, summarises migrated/lossy/failed/tried in the report; no fixture named is fixture=skipped; a pass that ran appends one unchanged=false metrics line"

# 2. nothing changed but the batch migrated notes: not skipped; a batch that migrates nothing ends it
sleep 1.1
migout 0 0 2
wfrun ""
grep -q '^SKIP=0' "$WD/settings.env" || fail "unmigrated notes may remain: an unchanged kb is not done while migrate-pending=1"
grep -q '^migrate=ok migrated=0 lossy=0 failed=2 tried=2' "$WD/summary.txt" || fail "second batch summary: $(cat "$WD/summary.txt")"
[ "$(cat "$NARU_HOME/kb-cleanup/migrate-pending")" = 0 ] || fail "a batch that migrated nothing clears migrate-pending"
[ "$(wfmetrics 'length')" = 2 ] || fail "second metrics line"
ok "kb cleanup: an unchanged kb is not skipped while the last batch migrated notes; a batch that migrates nothing clears that"

# 3. now an unchanged kb: skipped (no run dir, no model call) but a metrics line marked unchanged=true is appended
sleep 1.1
rm -f "$STUB_DIR/judge-calls" "$STUB_DIR/migrate-args"
wfrun ""
grep -q '^SKIP=1' "$WD/settings.env" || fail "an unchanged kb must be skipped: $(cat "$TMP/wf.out")"
[ ! -e "$STUB_DIR/judge-calls" ] && [ ! -e "$STUB_DIR/migrate-args" ] || fail "a skipped pass makes no model call and no migrate call"
grep -q 'skipped' "$TMP/wf.out" || fail "the skip is reported"
[ "$(wfmetrics 'length')" = 3 ] && [ "$(wfmetrics '.[2].unchanged')" = true ] && [ "$(wfmetrics '.[2].notes')" = 2 ] || fail "a skipped pass appends one unchanged=true line: $(tail -1 "$KB/metrics.jsonl")"
ok "kb cleanup: an unchanged kb is skipped (no run dir, no model call, no migrate call) and still appends one metrics line marked unchanged=true"

# 4. a failing migrate step is reported and never stops the pass
sleep 1.1
echo 'boom' > "$STUB_DIR/migrate-out"; echo 1 > "$STUB_DIR/migrate-rc"
wfrun "force=1"
grep -q '^migrate=failed' "$WD/summary.txt" && grep -q '^migrate=failed' "$WD/report.txt" || fail "a failing migrate is in the report: $(cat "$WD/report.txt")"
[ -s "$WD/report.txt" ] && grep -q '^notes_after=' "$WD/summary.txt" && [ "$(wfmetrics 'length')" = 4 ] && [ "$(wfmetrics '.[3].unchanged')" = false ] || fail "the pass must finish after a migrate failure"
[ "$(cat "$NARU_HOME/kb-cleanup/migrate-pending")" = 0 ] || fail "a failed batch leaves migrate-pending=0"
echo '{"migrated": "no"}' > "$STUB_DIR/migrate-out"; echo 0 > "$STUB_DIR/migrate-rc"
sleep 1.1
wfrun "force=1"
grep -q '^migrate=failed' "$WD/summary.txt" || fail "a malformed report counts as failed"
rm -f "$STUB_DIR/migrate-rc"
ok "kb cleanup: a failing migrate-claims (exit 1) or a malformed report is migrate=failed in the report and the pass still finishes, with its metrics line"

# a batch that ran out of time before migrating anything still has work left (naru task 3056)
for LEFT in '{unreached: 40, out_of_time: true}' '{cluster_pending: 2, out_of_time: true}'; do
  sleep 1.1
  migout 0 0 1
  jq -c ". + $LEFT" "$STUB_DIR/migrate-out" > "$STUB_DIR/migrate-out.new" && mv "$STUB_DIR/migrate-out.new" "$STUB_DIR/migrate-out"
  wfrun "force=1"
  [ "$(cat "$NARU_HOME/kb-cleanup/migrate-pending")" = 1 ] || fail "$LEFT leaves migrate-pending=1"
done
ok "kb cleanup: notes unreached or clusters cut by the time budget keep migrate-pending set"

# dropped cluster groups are counted on the summary line and in the report (naru task 3062)
sleep 1.1
migout 0 0 1
jq -c '. + {cluster_dropped: [{notes: ["topics/wf/a.md"], runs: 3, error: "x"}, {notes: ["topics/wf/b.md"], runs: 3, error: "y"}]}' "$STUB_DIR/migrate-out" > "$STUB_DIR/migrate-out.new" && mv "$STUB_DIR/migrate-out.new" "$STUB_DIR/migrate-out"
wfrun "force=1"
grep -q '^migrate=ok .* cluster_dropped=2$' "$WD/summary.txt" && grep -q '^migrate=ok .* cluster_dropped=2$' "$WD/report.txt" || fail "dropped clusters are counted in the summary: $(cat "$WD/summary.txt")"
ok "kb cleanup: dropped cluster groups are counted on the migrate summary line and in the report"

# 5. settings: migrate=7 caps the batch, migrate=0 disables the step
sleep 1.1
migout 1 0 0; rm -f "$STUB_DIR/migrate-args"
wfrun "force=1 migrate=7 migrate_secs=90"
grep -q -- '--limit 7 --budget 90' "$STUB_DIR/migrate-args" || fail "migrate=7 migrate_secs=90: $(cat "$STUB_DIR/migrate-args")"
sleep 1.1
rm -f "$STUB_DIR/migrate-args"
wfrun "force=1 migrate_secs=9999"
grep -q -- '--budget 1500' "$STUB_DIR/migrate-args" || fail "migrate_secs is capped under the step timeout: $(cat "$STUB_DIR/migrate-args")"
sleep 1.1
rm -f "$STUB_DIR/migrate-args"
wfrun "force=1 migrate=0"
[ ! -e "$STUB_DIR/migrate-args" ] && grep -q '^migrate=disabled' "$WD/summary.txt" || fail "migrate=0 must not call migrate-claims"
ok "kb cleanup: migrate=7 passes --limit 7; migrate=0 disables the step"

# 6. the fixture: skipped when the script is missing; run on the pre-migration backup with this run's naru; recorded
# only when complete; a hung one is ended at fixture_wait
cat > "$TMP/fixture-stub.sh" <<STUB
#!/usr/bin/env bash
echo "\$1" > "$TMP/fixture-arg"; echo "\$NARU_BIN" > "$TMP/fixture-bin"
echo "kb: x"
# names the notes: 11111111-1111-4111-8111-aaaaaaaaaaaa
case "\${FIXTURE_MODE:-ok}" in
  ok) printf 'contradicts=0\nmigrated=1\nlossy=0\nfailed=0\npass_failed=0\nGATE: met\n';;
  zero) printf 'contradicts=0\nmigrated=0\nlossy=0\nfailed=0\npass_failed=0\nGATE: NOT met\n'; exit 1;;
  die) kill -KILL -- "-\$(ps -o pgid= -p \$\$ | tr -d ' ')";;
  bad) printf 'contradicts=0\nmigrated=0\nlossy=0\nfailed=1\npass_failed=0\nGATE: NOT met\n'; exit 1;;
  five) printf 'contradicts=3\nmigrated=1\nlossy=0\nfailed=0\npass_failed=0\nGATE: NOT met\n'; exit 1;;
  hang) echo \$\$ > "$TMP/fixture-hang-pid"; exec sleep 300;;
esac
STUB
chmod +x "$TMP/fixture-stub.sh"
sleep 1.1
wfrun "force=1 fixture=$TMP/no-such-fixture.sh"
grep -q "^fixture=skipped (script not found" "$WD/summary.txt" || fail "a missing fixture script is skipped, not fatal: $(cat "$WD/summary.txt")"
[ "$(wfmetrics '.[-1].fixture_contradicts')" = null ] || fail "no fixture, no number"
sleep 1.1
wfrun "force=1 fixture=$TMP/fixture-stub.sh"
grep -q '^fixture=ran contradicts=0 migrated=1 gate=met' "$WD/summary.txt" || fail "fixture ran: $(cat "$WD/summary.txt")"
[ "$(cat "$TMP/fixture-arg")" = "$NARU_HOME/kb-cleanup/fixture-src" ] && [ -f "$NARU_HOME/kb-cleanup/fixture-src/topics/wf/plain.md" ] || fail "the fixture reads its frozen snapshot: $(cat "$TMP/fixture-arg")"
[ "$(cat "$TMP/fixture-bin")" = "$TMP/wbin/naru" ] || fail "the fixture runs with the naru the workflow runs: $(cat "$TMP/fixture-bin")"
[ "$(wfmetrics '.[-1].fixture_contradicts')" = 0 ] && [ "$(wfmetrics '.[-1].unchanged')" = false ] || fail "fixture_contradicts=0 recorded: $(tail -1 "$KB/metrics.jsonl")"
sleep 1.1
FIXTURE_MODE=five wfrun "force=1 fixture=$TMP/fixture-stub.sh"
[ "$(wfmetrics '.[-1].fixture_contradicts')" = 3 ] || fail "a nonzero fixture count is recorded as it is: $(tail -1 "$KB/metrics.jsonl")"
# the live note migrates later (a claim line appears in it): the snapshot still holds it unmigrated, and a
# migrated=0 answer (everything skipped as already migrated) is incomplete, never a measurement
printf -- '- Migrated now.\n  {about: bash#wf-plain; status: current} ^c-b003\n' >> "$KB/topics/wf/plain.md"
! grep -q '\^c-' "$NARU_HOME/kb-cleanup/fixture-src/topics/wf/plain.md" || fail "the snapshot must stay unmigrated"
sleep 1.1
FIXTURE_MODE=zero wfrun "force=1 fixture=$TMP/fixture-stub.sh"
grep -q '^fixture=incomplete contradicts=0 migrated=0 lossy=0 failed=0 of 1 notes' "$WD/summary.txt" && [ "$(wfmetrics '.[-1].fixture_contradicts')" = null ] || fail "migrated=0 of 1 is not a measurement: $(cat "$WD/summary.txt")"
sleep 1.1
FIXTURE_MODE=die wfrun "force=1 fixture=$TMP/fixture-stub.sh fixture_wait=2000"
grep -q '^fixture=failed (the process ended without an exit status' "$WD/summary.txt" && [ "$(wfmetrics '.[-1].fixture_contradicts')" = null ] || fail "a killed fixture is fixture=failed, quickly: $(cat "$WD/summary.txt")"
# no snapshot and the note already migrated: skipped
rm -rf "$NARU_HOME/kb-cleanup/fixture-src"
sleep 1.1
wfrun "force=1 fixture=$TMP/fixture-stub.sh"
grep -q '^fixture=skipped (no unmigrated snapshot: note 11111111-1111-4111-8111-aaaaaaaaaaaa already holds claim lines)' "$WD/summary.txt" || fail "no unmigrated copy to snapshot: $(cat "$WD/summary.txt")"
sed -i '' '/\^c-b003/d; /Migrated now/d' "$KB/topics/wf/plain.md"
sleep 1.1
FIXTURE_MODE=bad wfrun "force=1 fixture=$TMP/fixture-stub.sh"
grep -q '^fixture=incomplete' "$WD/summary.txt" && [ "$(wfmetrics '.[-1].fixture_contradicts')" = null ] || fail "a fixture with failed notes is reported and not recorded: $(cat "$WD/summary.txt")"
sleep 1.1
FIXTURE_MODE=hang wfrun "force=1 fixture=$TMP/fixture-stub.sh fixture_wait=1"
grep -q '^fixture=timeout' "$WD/summary.txt" && [ "$(wfmetrics '.[-1].fixture_contradicts')" = null ] || fail "a hung fixture times out, not fatal: $(cat "$WD/summary.txt")"
HP=$(cat "$TMP/fixture-hang-pid")
for _ in 1 2 3 4 5 6 7 8 9 10; do kill -0 "$HP" 2>/dev/null || break; sleep 0.3; done
kill -0 "$HP" 2>/dev/null && fail "the timed-out fixture must be ended (pid $HP)"
ok "kb cleanup fixture: a missing script is fixture=skipped; the stub ran on a frozen unmigrated snapshot with the workflow's naru, a migrated=0 answer and a killed fixture are not measurements, no unmigrated copy is skipped and fixture_contradicts is recorded (0 and 3); a fixture with failed notes is not recorded; a hung one is ended at fixture_wait"

# 7. merge and simplify leave a migrated note alone
BIGBODY=$(head -c 3000 /dev/zero | tr '\0' 'w')
printf -- '---\ntitle: Wf big claimed\ntags: wf\nupdated: 2026-10-15T03:48:22Z\n---\n- Big claimed note.\n  {about: bash#wf-big; status: current} ^c-b002\n\n%s\n' "$BIGBODY" > "$KB/topics/wf/bigclaimed.md"
wfnote bigplain "$BIGBODY"
sleep 1.1
migout 0 0 0
wfrun "force=1 simplify_min=2500"
grep -qx 'topics/wf/bigplain.md' "$WD/simplify-list.txt" && ! grep -q 'bigclaimed' "$WD/simplify-list.txt" || fail "simplify picks plain notes only: $(cat "$WD/simplify-list.txt")"
# a note migrated between the pick and the apply is not rewritten
printf 'short rewrite\n' > "$WD/simplified/topics_wf_bigclaimed.md"; echo topics/wf/bigclaimed.md > "$WD/simplify-list.txt"
BEFORE_MD=$(cksum < "$KB/topics/wf/bigclaimed.md")
PATH="$TMP/wbin:$CBIN:$PATH" bash -c "$(node '8 Apply safe')" >> "$TMP/wf.out" 2>&1 || fail "node 8 failed"
[ "$(cksum < "$KB/topics/wf/bigclaimed.md")" = "$BEFORE_MD" ] && grep -q bigclaimed "$WD/simplify-rejected.txt" || fail "an applied rewrite must never replace claim lines"
printf '[{"score":0.9,"notes":[{"path":"topics/wf/plain.md"},{"path":"topics/wf/claimed.md"}]},{"score":0.9,"notes":[{"path":"topics/wf/plain.md"},{"path":"topics/wf/bigplain.md"}]}]\n' > "$WD/dupes.json"
PATH="$TMP/wbin:$CBIN:$PATH" bash -c "$(node '4 Pick keepers')" >> "$TMP/wf.out" 2>&1 || fail "node 4 failed"
[ "$(wc -l < "$WD/merge-plan.tsv" | tr -d ' ')" = 1 ] && ! grep -q claimed "$WD/merge-plan.tsv" && grep -q 'claimed.md' "$WD/merge-review.txt" || fail "a cluster holding a migrated note is left for review: $(cat "$WD/merge-plan.tsv") / $(cat "$WD/merge-review.txt")"
ok "kb cleanup: simplify never picks or rewrites a note holding claim lines, and a duplicate cluster holding one is left for review, not merged"
KB=$OLD_KB
export NARU_KB_DIR="$KB"
if [ -n "$OLD_HOME" ]; then export NARU_HOME="$OLD_HOME"; else unset NARU_HOME; fi

# ---- dupes --limit (task 3273) ----
KB="$TMP/kb-dupes-limit"
export NARU_KB_DIR="$KB"
mkdir -p "$KB/topics/d"
dnote() { printf -- '---\ntitle: %s\ntags: d\nupdated: 2026-10-15T03:48:22Z\n---\n%s\n' "$2" "$3" > "$KB/topics/d/$1.md"; }
for n in a b c; do dnote "$n" "Deploy key rotation" "The deploy key rotates every ninety days on the build server."; done
for n in x y; do dnote "$n" "Orchard harvest ladder" "Pickers carry a wooden ladder between apple trees in autumn."; done
for q in "" --quiet; do
  run 0 "$MESA" kb dupes $q; ALL=$STDOUT
  [ "$(jqs length)" = 2 ] || fail "dupes fixture must hold 2 clusters: $ALL"
  run 0 "$MESA" kb dupes --limit 1 $q
  [ "$(jq -c . <<<"$STDOUT")" = "$(jq -c '.[:1]' <<<"$ALL")" ] || fail "dupes --limit 1 $q is the first cluster: $STDOUT"
  run 0 "$MESA" kb dupes --limit 9 $q
  [ "$STDOUT" = "$ALL" ] || fail "a limit over the count changes nothing: $STDOUT"
done
run 0 "$MESA" kb dupes --threshold 0.5 --limit 1
[ "$(jqs length)" = 1 ] || fail "--limit combines with --threshold: $STDOUT"
for n in 0 -1; do
  run 2 "$MESA" kb dupes --limit="$n"
  [ "$(errcode)" = usage ] && [ -z "$STDOUT" ] || fail "dupes --limit $n is a usage error: $STDOUT / $STDERR"
  run 2 "$MESA" kb dupes --limit "$n"
  [ "$(errcode)" = usage ] && [ -z "$STDOUT" ] || fail "dupes --limit $n (spaced) is a usage error: $STDOUT / $STDERR"
done
ok "dupes: --limit N keeps the first N clusters (with and without --quiet), 0 and -1 are usage errors"
KB=$OLD_KB
export NARU_KB_DIR="$KB"

echo "kb-check: $CHECKS checks passed"
