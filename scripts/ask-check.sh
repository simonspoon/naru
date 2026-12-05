#!/usr/bin/env bash
# ask gate (naru task 2014): `naru ask` queue over the CLI, throwaway MESA_DB.
#
#   * ask <text> -> open question with task/session; list/show/answer; a second
#     answer is `conflict`; unknown id `not_found`; empty text `validation`;
#   * --quiet drops body (and answer on show/answer/list);
#   * with no live session a bare `ask` exits 0 and writes no notice; with a
#     live session it writes exactly one `question` notice turn (deduped);
#   * closing a task expires its open questions (naru task 2661);
#   * a notice is closed (`expired`) once read or superseded by a newer notice
#     on the same task (naru task 3113);
#   * `ask sweep` re-sends only open questions older than N days whose last
#     phone prompt is absent or over 7 days old; --dry-run writes and sends
#     nothing; an immediate second sweep sends nothing (naru task 3114).
set -euo pipefail
unset $(env | sed -n 's/^\(NARU_[A-Za-z0-9_]*\)=.*/\1/p')
unset CLAUDE_CODE_SESSION_ID MESA_VOX_BIN

cd "$(dirname "$0")/.."
command -v jq >/dev/null || { echo "jq is required" >&2; exit 1; }
command -v sqlite3 >/dev/null || { echo "sqlite3 is required" >&2; exit 1; }
cargo build --quiet
NARU="$PWD/target/debug/naru"

TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT
export MESA_DB="$TMP/mesa.db"
export HOME="$TMP/home"
mkdir -p "$HOME"

fail() { echo "FAIL: $*" >&2; exit 1; }
ok() { echo "ok: $*"; }
# run <code> cmd… : output in $OUT (stdout) and $ERR (stderr)
run() {
  local want=$1; shift
  set +e; OUT=$("$@" 2>"$TMP/err"); local rc=$?; set -e
  ERR=$(cat "$TMP/err")
  [ "$rc" = "$want" ] || fail "'$*' exited $rc, wanted $want ($ERR)"
}

PROJ=$("$NARU" project create askgate --no-git | jq -r .id)
TASK=$("$NARU" task create "$PROJ" "asker task" | jq -r .id)

run 0 "$NARU" ask --task "$TASK" --session s-1 "keep the old flag?"
Q=$(echo "$OUT" | jq -r .id)
[ "$(echo "$OUT" | jq -r .status)" = open ] || fail "new question must be open"
[ "$(echo "$OUT" | jq -r .task_id)" = "$TASK" ] || fail "task_id"
[ "$(echo "$OUT" | jq -r .session)" = s-1 ] || fail "session"
ok "ask with no live session exits 0 and queues an open question"

run 1 "$NARU" live turns
echo "$ERR" | grep -q not_found || fail "no live session expected"
ok "no live session existed, so no notice was written"

run 0 "$NARU" ask list --status open
[ "$(echo "$OUT" | jq length)" = 1 ] || fail "list --status open"

BEFORE=$("$NARU" ask list --all | jq length)
for bad in "--task 5" "--choise a" "--quiet" "--task=5"; do
  # shellcheck disable=SC2086
  run 1 "$NARU" ask "which port?" $bad
  echo "$ERR" | jq -e --arg f "${bad%% *}" '.error.code == "validation" and (.error.message | contains($f) and contains("nothing was queued"))' >/dev/null ||
    fail "trailing '$bad' error shape: $ERR"
done
[ "$("$NARU" ask list --all | jq length)" = "$BEFORE" ] || fail "a refused ask still queued a row"
run 0 "$NARU" ask --notice --task "$TASK" "re-run the check"
[ "$(echo "$OUT" | jq -r .body)" = "re-run the check" ] || fail "hyphenated body"
[ "$(echo "$OUT" | jq -r .task_id)" = "$TASK" ] || fail "flags before the text"
run 0 "$NARU" ask --notice -- --force or not
[ "$(echo "$OUT" | jq -r .body)" = "--force or not" ] || fail "leading -- body"
run 0 "$NARU" ask --notice drop -- --force
[ "$(echo "$OUT" | jq -r .body)" = "drop -- --force" ] || fail "mid-text -- body"
# those notices must not count in the notice checks below
run 0 "$NARU" ask list --kind notice --unread --mark-read
run 0 "$NARU" ask list --kind notice --all
echo "$OUT" | jq -e 'length == 3 and all(.[]; .status == "expired" and .answer == "closed: notice read")' >/dev/null ||
  fail "read notices not closed"
ok "flags inside the text are refused and queue nothing; -- keeps them as words"
run 0 "$NARU" ask show "$Q" --quiet
echo "$OUT" | jq -e 'has("body")|not' >/dev/null || fail "show --quiet kept body"
echo "$OUT" | jq -e 'has("answer")|not' >/dev/null || fail "show --quiet kept answer"
run 0 "$NARU" ask --quiet --task "$TASK" "second"
echo "$OUT" | jq -e 'has("body")|not' >/dev/null || fail "ask --quiet kept body"
run 0 "$NARU" ask list --all --quiet
echo "$OUT" | jq -e 'length > 0 and (map(has("body") or has("answer")) | any | not)' >/dev/null ||
  fail "list --quiet kept body/answer"
ok "list, show, --quiet key sets"

run 0 "$NARU" ask answer "$Q" drop it
[ "$(echo "$OUT" | jq -r .answer)" = "drop it" ] || fail "answer text"
[ "$(echo "$OUT" | jq -r .status)" = answered ] || fail "status after answer"
run 1 "$NARU" ask answer "$Q" again
echo "$ERR" | grep -q conflict || fail "second answer must be conflict"
run 1 "$NARU" ask show 9999
echo "$ERR" | grep -q not_found || fail "unknown id must be not_found"
run 1 "$NARU" ask "   "
echo "$ERR" | grep -q validation || fail "empty question must be validation"
run 0 "$NARU" ask list --status open
OPEN=$(echo "$OUT" | jq length)
[ "$OPEN" = 1 ] || fail "one question (the second) should still be open"
ok "answer once, conflict/not_found/validation shapes"

run 0 "$NARU" live start --no-agent
run 0 "$NARU" ask "needs a human"
run 0 "$NARU" ask "and another"
run 0 "$NARU" live turns
N=$(echo "$OUT" | jq '[.[]|select(.notice=="question")]|length')
[ "$N" = 1 ] || fail "wanted exactly one question notice turn, got $N"
ok "live session: one deduped question notice"
run 0 "$NARU" ask --notice --task "$TASK" "Task loop notice (no answer needed) - done"
[ "$(echo "$OUT" | jq -r .kind)" = notice ] || fail "notice kind"
[ "$(echo "$OUT" | jq -r .read_at)" = null ] || fail "new notice must be unread"
run 0 "$NARU" ask --notice "another update"
run 0 "$NARU" live turns
N2=$(echo "$OUT" | jq '[.[]|select(.notice=="question")]|length')
[ "$N2" = "$N" ] || fail "notice rows raised a question notice turn ($N -> $N2)"
run 0 "$NARU" ask list --status open
echo "$OUT" | jq -e 'all(.[]; .kind=="question")' >/dev/null || fail "list --status open listed a notice"
run 0 "$NARU" ask list --status open --kind notice
[ "$(echo "$OUT" | jq length)" = 2 ] || fail "list --status open --kind notice"
run 0 "$NARU" ask list --kind notice --unread --mark-read
[ "$(echo "$OUT" | jq length)" = 2 ] || fail "wanted 2 unread notices"
run 0 "$NARU" ask list --kind notice --unread
[ "$(echo "$OUT" | jq length)" = 0 ] || fail "notices still unread after --mark-read"
run 0 "$NARU" ask list --kind notice --all
echo "$OUT" | jq -e 'all(.[]; .read_at != null)' >/dev/null || fail "read_at not stamped"
echo "$OUT" | jq -e 'length == 5 and all(.[]; .status == "expired" and .answer == "closed: notice read")' >/dev/null ||
  fail "read notices not closed"
run 0 "$NARU" ask list --kind question --all
echo "$OUT" | jq -e 'length > 0 and all(.[]; .kind=="question")' >/dev/null || fail "kind filter"
NID=$("$NARU" ask list --kind notice --all | jq -r '.[0].id')
run 1 "$NARU" ask answer "$NID" nope
echo "$ERR" | grep -q conflict || fail "answering a notice must be conflict"
run 2 "$NARU" ask list --kind bogus
echo "$ERR" | grep -q usage || fail "bad kind must be usage"
run 2 "$NARU" ask list --status bogus
echo "$ERR" | grep -q usage || fail "bad status must be usage"
ok "notice rows: no question notice turn, batched read, kind filter"
# naru task 3202: no --status and no --all lists open rows only, and stderr
# counts the answered/expired rows hidden; --all conflicts with --status.
ALL_N=$("$NARU" ask list --all | jq length)
CLOSED_N=$("$NARU" ask list --all | jq '[.[] | select(.status != "open")] | length')
[ "$CLOSED_N" -gt 0 ] || fail "fixture: wanted closed rows by now"
run 0 "$NARU" ask list
echo "$OUT" | jq -e --argjson n "$((ALL_N - CLOSED_N))" 'length == $n and all(.[]; .status == "open")' >/dev/null ||
  fail "bare ask list must list exactly the open rows: $OUT"
[ "$ERR" = "note: $CLOSED_N answered/expired rows hidden; pass --status answered|expired or --all to include them" ] ||
  fail "bare ask list hint: $ERR"
run 0 "$NARU" ask list --all
[ -z "$ERR" ] || fail "ask list --all printed a note: $ERR"
run 2 "$NARU" ask list --all --status open
echo "$ERR" | jq -e '.error.code == "usage"' >/dev/null || fail "--all with --status: $ERR"
ok "bare ask list: open rows only with a stderr hint; --all every row; --all conflicts with --status"
run 0 "$NARU" ask --notice --task "$TASK" "first report"
OLD=$(echo "$OUT" | jq -r .id)
run 0 "$NARU" ask --notice --task "$TASK" "second report"
NEW=$(echo "$OUT" | jq -r .id)
run 0 "$NARU" ask list --status open --kind notice
echo "$OUT" | jq -e --argjson t "$TASK" --argjson n "$NEW" '[.[] | select(.task_id == $t) | .id] == [$n]' >/dev/null ||
  fail "wanted exactly one open notice for task $TASK"
run 0 "$NARU" ask show "$OLD"
[ "$(echo "$OUT" | jq -r .status)" = expired ] || fail "superseded notice must be expired"
[ "$(echo "$OUT" | jq -r .answer)" = "closed: superseded by notice $NEW" ] || fail "supersede reason"
[ "$(echo "$OUT" | jq -r .read_at)" != null ] || fail "superseded notice must not stay unread"
run 1 "$NARU" ask answer "$NEW" nope
echo "$ERR" | grep -q conflict || fail "answering an open notice must be conflict"
ok "a second notice on a task supersedes the first (naru task 3113)"
T2=$("$NARU" task create "$PROJ" "closing task" | jq -r .id)
run 0 "$NARU" ask --task "$T2" "still needed?"
EQ=$(echo "$OUT" | jq -r .id)
run 0 "$NARU" task update "$T2" --status done --no-artifact "gate"
run 0 "$NARU" ask list --status open
echo "$OUT" | jq -e --argjson q "$EQ" 'all(.[]; .id != $q)' >/dev/null || fail "closed task's question still open"
run 0 "$NARU" ask show "$EQ"
[ "$(echo "$OUT" | jq -r .status)" = expired ] || fail "show must report expired"
echo "$OUT" | jq -r .answer | grep -q "task $T2 closed (done)" || fail "expiry reason"
run 1 "$NARU" ask answer "$EQ" late
echo "$ERR" | grep -q conflict || fail "answering an expired question must be conflict"
ok "closing a task expires its open questions (naru task 2661)"
# ---- ask sweep (naru task 3114) ----
# Every question so far is answered/expired; a fresh set, backdated.
age() { sqlite3 "$MESA_DB" "update agent_questions set created_at = datetime('now', '-$2 days') where id = $1"; }
run 0 "$NARU" ask "old one?"; SA=$(echo "$OUT" | jq -r .id); age "$SA" 10
run 0 "$NARU" ask "old two?"; SB=$(echo "$OUT" | jq -r .id); age "$SB" 9
run 0 "$NARU" ask "young one?"; SC=$(echo "$OUT" | jq -r .id); age "$SC" 2
run 0 "$NARU" ask --notice "old notice"; SN=$(echo "$OUT" | jq -r .id); age "$SN" 10
run 0 "$NARU" ask list --status open
OPEN_BEFORE=$(echo "$OUT" | jq -c '[.[].id]')
DUMP_BEFORE=$(sqlite3 "$MESA_DB" .dump)
run 0 "$NARU" ask sweep --dry-run
echo "$OUT" | jq -e --argjson a "$SA" --argjson b "$SB" '[.[].id] == [$a, $b]' >/dev/null || fail "dry-run must list exactly the two old questions: $OUT"
[ "$(sqlite3 "$MESA_DB" .dump)" = "$DUMP_BEFORE" ] || fail "--dry-run changed the database"
run 0 "$NARU" ask sweep --dry-run --older-than 30
[ "$OUT" = "[]" ] || fail "--older-than 30 must select nothing: $OUT"
run 0 "$NARU" ask sweep --dry-run --quiet
echo "$OUT" | jq -e 'all(.[]; has("body") | not)' >/dev/null || fail "--quiet keeps body"
ok "ask sweep --dry-run lists exactly the two old questions and writes nothing"
# A throwaway db cannot reach the phone: a real sweep with work is unavailable.
run 1 "$NARU" ask sweep
echo "$ERR" | grep -q unavailable || fail "sweep with no phone must be unavailable: $ERR"
# A stub vox that counts sends.
mkdir -p "$TMP/vox"
cat > "$TMP/vox/vox" <<'STUB_EOF'
#!/usr/bin/env bash
[ "$1" = notify ] || exit 1
d=$(dirname "$0"); n=$(( $(cat "$d/n" 2>/dev/null || echo 500) + 1 )); echo "$n" > "$d/n"
printf '{"message_id":%s,"chat_id":7}\n' "$n"
STUB_EOF
chmod +x "$TMP/vox/vox"
sends() { cat "$TMP/vox/n" 2>/dev/null || echo 500; }
run 0 env MESA_VOX_BIN="$TMP/vox/vox" "$NARU" ask sweep
echo "$OUT" | jq -e --argjson a "$SA" --argjson b "$SB" '[.[].id] == [$a, $b]' >/dev/null || fail "sweep must send the two old questions: $OUT"
[ "$(sends)" = 502 ] || fail "sweep must call vox notify twice, got $(( $(sends) - 500 ))"
[ "$(sqlite3 "$MESA_DB" "select count(*) from phone_prompts where kind='question' and ref_id in ($SA,$SB)")" = 2 ] || fail "sweep must record a phone prompt per send"
run 0 env MESA_VOX_BIN="$TMP/vox/vox" "$NARU" ask sweep
[ "$OUT" = "[]" ] && [ "$(sends)" = 502 ] || fail "an immediate second sweep must send nothing: $OUT"
# A prompt over 7 days old is due again.
sqlite3 "$MESA_DB" "update phone_prompts set created_at = datetime('now', '-8 days') where ref_id = $SA"
run 0 env MESA_VOX_BIN="$TMP/vox/vox" "$NARU" ask sweep
echo "$OUT" | jq -e --argjson a "$SA" '[.[].id] == [$a]' >/dev/null || fail "a question last sent 8 days ago must be re-sent: $OUT"
run 0 "$NARU" ask list --status open
[ "$(echo "$OUT" | jq -c '[.[].id]')" = "$OPEN_BEFORE" ] || fail "sweep changed which questions are open"
ok "ask sweep sends each old question once per 7 days; notices and young ones never"
echo "open_questions_after_answer=$OPEN live_notice_turns_with_session=$N question_notice_turns_from_notice_rows=$((N2-N))"
