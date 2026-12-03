#!/usr/bin/env bash
# API gate: exercises the HTTP task surface end to end against a live
# `mesa serve` on a throwaway MESA_DB — the API-side counterpart to
# `scripts/cli-check.sh`, which is CLI-only and never speaks HTTP.
#
# Covers, in order:
#   1. the security boundary in default mode — the Host-header allowlist and
#      the Content-Type gate (`guard` in src/api.rs), including the
#      `application/json; charset=utf-8` parameter case and the GET carve-out;
#   2. the task routes' JSON contract and status codes — create/list/show/
#      update/delete, the TaskSummary-vs-Task shape split, derived `blocked`,
#      block/unblock/dependencies/dependents and the cycle rejection;
#   3. the claim routes added by task 563 — POST /api/tasks/{id}/claim and
#      /release: 200 shapes, renewal, the 409 on a rival owner, --force, the
#      status-leaves-in_progress clear, and the `claimed_at` asymmetry that
#      makes the pair useful (it must NOT move on an ordinary field write),
#      plus the read-side `?stale_claim_minutes=N` filter added by task 1017;
#   4. archived-project scoping over HTTP (unscoped hides, scoped does not);
#   5. the project `sort_order` round-trip added by task 666 — the field the
#      sidebar's drag-reorder writes, and the list order it drives, plus the
#      `parent_id` surface added by task 668 (nesting, detach, cycle/unknown
#      rejection, the archive cascade and the subtree delete echo);
#   5a3. POST /api/inbox/{id}/archive (task 845) — the archive toggle: stamped
#      once, cleared by the other direction, independent of the read mark, and
#      inside the Content-Type gate;
#   5a4. PATCH /api/inbox/{id} (task 1269) — assign: the created task back, the
#      item left ARCHIVED as `converted-to-task` with `converted_task_id`
#      naming it rather than deleted, and a second PATCH a 409 `conflict`;
#   5b. GET /api/inbox/{id}/speak (task 815) — with no naru-audio daemon a
#      permitted request is 503 `unavailable` (not a 500), an unknown id is
#      404, and the `require_agent_access` gate holds;
#   5c. GET /api/config/speech/preview (task 824) — the Settings page's voice
#      test button: the same gate and `unavailable` shape, and a name shaped
#      like an option refused (422) before anything is attempted;
#   6. LAN mode — the Host allowlist is skipped while the Content-Type gate
#      still applies, the two halves of one posture (CLAUDE.md), the speak
#      route keeps its stronger gate through the flip, and `--allow-host`
#      (task 1294) serves exactly the DNS name it was given while every other
#      name, near miss and foreign port stays 403.
#
# Attachment routes have their own gate (scripts/attachments-check.sh); the
# agents/terminal/hook routes have theirs (agents-check.sh, hooks-check.sh).
set -euo pipefail
# Drop inherited NARU_* vars: Naru reads them before MESA_*, so one would escape this script's isolation.
unset $(env | sed -n 's/^\(NARU_[A-Za-z0-9_]*\)=.*/\1/p')

cd "$(dirname "$0")/.."
command -v jq >/dev/null || { echo "jq is required" >&2; exit 1; }
command -v sqlite3 >/dev/null || { echo "sqlite3 is required" >&2; exit 1; }

cargo build --quiet
MESA=target/debug/mesa

TMP=$(mktemp -d)
trap 'rm -rf "$TMP";
      [ -n "${SERVER_PID:-}" ] && kill "$SERVER_PID" 2>/dev/null;
      [ -n "${LAN_PID:-}" ] && kill "$LAN_PID" 2>/dev/null;
      [ -n "${CC_PID:-}" ] && kill "$CC_PID" 2>/dev/null; true' EXIT
export MESA_DB="$TMP/mesa.db"

CHECKS=0
fail() { echo "FAIL: $*" >&2; exit 1; }
ok() { CHECKS=$((CHECKS + 1)); echo "ok: $*"; }

# ---- fixtures ----
#
# Built with the CLI (which opens the same db directly) so the API section
# starts from known ids. `--no-git` is deliberate: a scripted fixture repo
# would produce a root commit that collides with other gates' fixtures under
# the DB-unique root_commit binding (see scripts/cli-check.sh).

PROJ=$("$MESA" project create "API gate project" --no-git | jq -r .id)
OTHER=$("$MESA" project create "API gate archived project" --no-git | jq -r .id)

# No speech engine is stubbed: the only one is the naru-audio daemon, and this
# gate starts none, so a permitted speak/preview request is 503 `unavailable`.
# The config file is pinned to an empty one so this gate reads the developer's
# own `~/.mesa/config.json` as little as it reads their db.
echo '{}' > "$TMP/empty-config.json"
export MESA_CONFIG_FILE="$TMP/empty-config.json"
# …and the daemon URL points at a closed port, so a naru-audio daemon on the
# developer's machine cannot answer a speak request.
export NARU_AUDIO_URL="http://127.0.0.1:9"

# kb fixture for the /api/kb routes (naru task 1928)
mkdir -p "$TMP/kb/topics/demo"
printf -- '---\ntitle: Demo note\ntags: a, b\nupdated: 2026-01-01\n---\nhello kb\n' > "$TMP/kb/topics/demo/note.md"
# …and two near-duplicates for /api/kb/dupes and /api/kb/merge (naru task 2552)
mkdir -p "$TMP/kb/topics/dup"
printf -- '---\ntitle: Gate port clash\ntags: gate, port\nupdated: 2026-01-02\n---\nThe check scripts hardcode port 7791 so a stray server hijacks the gate.\n' > "$TMP/kb/topics/dup/one.md"
printf -- '---\ntitle: Gate port clash again\ntags: gate, port\nupdated: 2026-01-03\n---\nThe check scripts hardcode port 7791 so a stray server hijacks the gate.\nCheck lsof first.\n' > "$TMP/kb/topics/dup/two.md"
export MESA_KB_DIR="$TMP/kb"

# ---- server ----

PORT=17775
BASE="http://127.0.0.1:$PORT"
"$MESA" serve --port "$PORT" >"$TMP/serve.log" 2>&1 &
SERVER_PID=$!
for _ in $(seq 1 50); do
  curl -sf "$BASE/api/projects" >/dev/null 2>&1 && break
  sleep 0.1
done
curl -sf "$BASE/api/projects" >/dev/null ||
  fail "server did not start (log: $(cat "$TMP/serve.log"))"

# raw <method> <path> [curl args...] — no implied headers, for the gate checks.
# Sets STATUS and BODY.
raw() {
  local method=$1 path=$2
  shift 2
  STATUS=$(curl -s -o "$TMP/body" -w '%{http_code}' -X "$method" "$@" "$BASE$path")
  BODY=$(cat "$TMP/body")
}

# api <expected-status> <method> <path> [json-body] — the well-formed client:
# JSON Content-Type on every mutating method.
api() {
  local expected=$1 method=$2 path=$3 body=${4:-}
  # Seeded non-empty: `"${args[@]}"` on an empty array is an unbound-variable
  # error under `set -u` in macOS's bash 3.2.
  local args=(-H 'Accept: application/json')
  case "$method" in
    POST | PUT | PATCH | DELETE)
      args+=(-H 'Content-Type: application/json' -d "${body:-{\}}")
      ;;
  esac
  raw "$method" "$path" "${args[@]}"
  [ "$STATUS" = "$expected" ] ||
    fail "expected HTTP $expected, got $STATUS: $method $path ($BODY)"
}

jqb() { jq -r "$1" <<<"$BODY"; }

# =====================================================================
# 1. Security boundary (default mode)
# =====================================================================

# ---- Host-header allowlist (DNS-rebinding defense) ----

raw GET "/api/projects" -H "Host: evil.example"
[ "$STATUS" = "403" ] || fail "bogus Host: expected 403, got $STATUS ($BODY)"
[ "$(jqb .error.code)" = "validation" ] || fail "bogus Host: error.code"
ok "Host allowlist: a foreign Host is 403 validation, even on a GET"

# A mutating request with a bogus Host must die on the Host check, not reach
# the handler — assert with an otherwise-valid create.
raw POST "/api/tasks" -H "Host: evil.example" -H 'Content-Type: application/json' \
  -d "{\"project_id\":$PROJ,\"description\":\"must not exist\"}"
[ "$STATUS" = "403" ] || fail "bogus Host on POST: expected 403, got $STATUS ($BODY)"
ok "Host allowlist: rejects a well-formed mutating request before the handler"

# Both allowlisted spellings pass. `localhost:PORT` is only reachable by
# setting the header explicitly, since curl is dialing 127.0.0.1.
raw GET "/api/projects" -H "Host: localhost:$PORT"
[ "$STATUS" = "200" ] || fail "Host localhost:$PORT: expected 200, got $STATUS"
ok "Host allowlist: localhost:<port> is accepted"

raw GET "/api/projects" -H "Host: 127.0.0.1:$PORT"
[ "$STATUS" = "200" ] || fail "Host 127.0.0.1:$PORT: expected 200, got $STATUS"
ok "Host allowlist: 127.0.0.1:<port> is accepted"

# The port is part of the allowlisted value — a right-host/wrong-port Host is
# still rejected, which is what makes the check a rebinding defense rather
# than a hostname spellcheck.
raw GET "/api/projects" -H "Host: localhost:1"
[ "$STATUS" = "403" ] || fail "Host with wrong port: expected 403, got $STATUS"
ok "Host allowlist: an allowlisted hostname on the wrong port is 403"

# ---- Knowledge base routes (naru task 1928) ----
# Thin reads/ask over core::kb, all behind require_agent_access: a foreign
# Host is 403 (global guard), a foreign Origin is 403 (the route's own gate).
raw GET "/api/kb/notes"
[ "$STATUS" = "200" ] || fail "kb list: expected 200, got $STATUS ($BODY)"
[ "$(jqb '.[0].path')" = "topics/demo/note.md" ] || fail "kb list: path ($BODY)"
raw GET "/api/kb/note?path=topics/demo/note.md"
[ "$STATUS" = "200" ] || fail "kb show: expected 200, got $STATUS ($BODY)"
raw GET "/api/kb/note?path=../../etc/passwd"
[ "$STATUS" = "404" ] || fail "kb show of a traversal path: expected 404, got $STATUS"
raw GET "/api/kb/notes" -H "Host: evil.example"
[ "$STATUS" = "403" ] || fail "kb list with a foreign Host: expected 403, got $STATUS"
raw GET "/api/kb/note?path=topics/demo/note.md" -H "Host: evil.example"
[ "$STATUS" = "403" ] || fail "kb show with a foreign Host: expected 403, got $STATUS"
raw POST "/api/kb/ask" -H "Host: evil.example" -H 'Content-Type: application/json' -d '{"question":"x"}'
[ "$STATUS" = "403" ] || fail "kb ask with a foreign Host: expected 403, got $STATUS"
raw GET "/api/kb/notes" -H "Origin: http://evil.example"
[ "$STATUS" = "403" ] || fail "kb list with a foreign Origin: expected 403, got $STATUS"
raw POST "/api/kb/ask" -d 'question=x'
[ "$STATUS" = "415" ] || fail "kb ask without JSON Content-Type: expected 415, got $STATUS"
ok "kb routes: list/show served; traversal 404; foreign Host and Origin 403; ask needs JSON"

# The kb front page's routes (naru task 2552): usage, dupes, merge.
raw GET "/api/kb/usage"
[ "$STATUS" = "200" ] || fail "kb usage: expected 200, got $STATUS ($BODY)"
[ "$(jqb '.lookups')" = "0" ] || fail "kb usage: lookups ($BODY)"
raw GET "/api/kb/dupes"
[ "$STATUS" = "200" ] || fail "kb dupes: expected 200, got $STATUS ($BODY)"
[ "$(jqb '.[0].notes | length')" = "2" ] || fail "kb dupes: one 2-note cluster ($BODY)"
raw GET "/api/kb/dupes?threshold=2"
[ "$STATUS" = "422" ] || fail "kb dupes with threshold 2: expected 422, got $STATUS"
raw GET "/api/kb/dupes" -H "Origin: http://evil.example"
[ "$STATUS" = "403" ] || fail "kb dupes with a foreign Origin: expected 403, got $STATUS"
raw POST "/api/kb/merge" -H "Host: evil.example" -H 'Content-Type: application/json' -d '{"keep":"topics/dup/one.md","drop":["topics/dup/two.md"]}'
[ "$STATUS" = "403" ] || fail "kb merge with a foreign Host: expected 403, got $STATUS"
raw POST "/api/kb/merge" -d 'keep=x'
[ "$STATUS" = "415" ] || fail "kb merge without JSON Content-Type: expected 415, got $STATUS"
[ -f "$TMP/kb/topics/dup/two.md" ] || fail "kb merge: a refused merge removed a note"
raw POST "/api/kb/merge" -H 'Content-Type: application/json' -d '{"keep":"topics/dup/one.md","drop":["topics/dup/nope.md"]}'
[ "$STATUS" = "404" ] || fail "kb merge of an unknown drop: expected 404, got $STATUS"
raw POST "/api/kb/merge" -H 'Content-Type: application/json' -d '{"keep":"topics/dup/one.md","drop":["topics/dup/two.md"]}'
[ "$STATUS" = "200" ] || fail "kb merge: expected 200, got $STATUS ($BODY)"
[ "$(jqb '.kept')" = "topics/dup/one.md" ] || fail "kb merge: kept ($BODY)"
[ ! -e "$TMP/kb/topics/dup/two.md" ] || fail "kb merge: the drop is still on disk"
grep -q 'Check lsof first.' "$TMP/kb/topics/dup/one.md" || fail "kb merge: the drop's new line was not folded in"
ok "kb usage/dupes/merge: served; bad threshold 422; foreign Host and Origin 403; merge needs JSON, checks first, folds and deletes"

# ---- Git write routes (naru task 2738): agent-grade gate, JSON, validation ----
for op in stage unstage discard; do
  raw POST "/api/projects/$PROJ/git/$op" -H 'Origin: http://evil.example' -H 'Content-Type: application/json' \
    -d '{"worktree":"/x","paths":["a"]}'
  [ "$STATUS" = "403" ] || fail "git $op with a foreign Origin: expected 403, got $STATUS ($BODY)"
  raw POST "/api/projects/$PROJ/git/$op" -H 'Host: evil.example' -H 'Content-Type: application/json' \
    -d '{"worktree":"/x","paths":["a"]}'
  [ "$STATUS" = "403" ] || fail "git $op with a foreign Host: expected 403, got $STATUS"
  raw POST "/api/projects/$PROJ/git/$op" -d 'worktree=/x'
  [ "$STATUS" = "415" ] || fail "git $op without JSON Content-Type: expected 415, got $STATUS"
  api 422 POST "/api/projects/$PROJ/git/$op" '{"paths":["a"]}'
  [ "$(jqb .error.code)" = "validation" ] || fail "git $op without a worktree: error.code ($BODY)"
  api 404 POST "/api/projects/$PROJ/git/$op" '{"worktree":"/x","paths":["a"]}'
done
raw GET "/api/projects/$PROJ/git/stage"
[ "$STATUS" = "405" ] || fail "git stage must not answer a GET, got $STATUS"
ok "git write routes: foreign Origin/Host 403, JSON required, worktree required 422, no folder 404, never a GET"

# ---- Git hunk routes (naru task 2739): the same gate and ladder ----
for op in stage-hunks unstage-hunks discard-hunks; do
  raw POST "/api/projects/$PROJ/git/$op" -H 'Origin: http://evil.example' -H 'Content-Type: application/json' \
    -d '{"worktree":"/x","path":"a","digest":"d","hunks":[{"index":0}]}'
  [ "$STATUS" = "403" ] || fail "git $op with a foreign Origin: expected 403, got $STATUS ($BODY)"
  raw POST "/api/projects/$PROJ/git/$op" -H 'Host: evil.example' -H 'Content-Type: application/json' \
    -d '{"worktree":"/x","path":"a","digest":"d","hunks":[{"index":0}]}'
  [ "$STATUS" = "403" ] || fail "git $op with a foreign Host: expected 403, got $STATUS"
  raw POST "/api/projects/$PROJ/git/$op" -d 'worktree=/x'
  [ "$STATUS" = "415" ] || fail "git $op without JSON Content-Type: expected 415, got $STATUS"
  api 422 POST "/api/projects/$PROJ/git/$op" '{"path":"a","digest":"d","hunks":[{"index":0}]}'
  [ "$(jqb .error.code)" = "validation" ] || fail "git $op without a worktree: error.code ($BODY)"
  api 404 POST "/api/projects/$PROJ/git/$op" '{"worktree":"/x","path":"a","digest":"d","hunks":[{"index":0}]}'
done
raw GET "/api/projects/$PROJ/git/stage-hunks"
[ "$STATUS" = "405" ] || fail "git stage-hunks must not answer a GET, got $STATUS"
ok "git hunk routes: foreign Origin/Host 403, JSON required, worktree required 422, no folder 404, never a GET"

# ---- Plugin state routes (naru task 3023): agent-grade, JSON, mutations only ----
for route in plugins/demo/approve plugins/demo/revoke plugins/demo/disable plugins/demo/enable plugins/rescan; do
  raw POST "/api/$route" -H 'Origin: http://evil.example' -H 'Content-Type: application/json' -d '{}'
  [ "$STATUS" = "403" ] || fail "$route with a foreign Origin: expected 403, got $STATUS ($BODY)"
  raw POST "/api/$route" -H 'Host: evil.example' -H 'Content-Type: application/json' -d '{}'
  [ "$STATUS" = "403" ] || fail "$route with a foreign Host: expected 403, got $STATUS"
  raw POST "/api/$route" -d 'x=1'
  [ "$STATUS" = "415" ] || fail "$route without JSON Content-Type: expected 415, got $STATUS"
  raw GET "/api/$route"
  [ "$STATUS" = "405" ] || fail "$route must not answer a GET, got $STATUS"
done
ok "plugin state routes: foreign Origin/Host 403, JSON required, never a GET"

# ---- Plugin UI routes (naru task 3024): sdk.js public, rpc JSON-gated, log agent-grade ----
raw GET "/plugins/sdk.js"
[ "$STATUS" = "200" ] || fail "/plugins/sdk.js: expected 200, got $STATUS"
curl -s -D "$TMP/hdr" -o /dev/null "$BASE/plugins/sdk.js"
grep -qi '^access-control-allow-origin: \*' "$TMP/hdr" || fail "/plugins/sdk.js: no Access-Control-Allow-Origin: *"
raw GET "/plugins/sdk.js" -H 'Host: evil.example'
[ "$STATUS" = "403" ] || fail "/plugins/sdk.js with a foreign Host: expected 403, got $STATUS"
raw GET "/plugins/nobody/ui/index.html"
[ "$STATUS" = "404" ] || fail "an unknown plugin's file: expected 404, got $STATUS"
raw POST "/api/plugins/demo/rpc" -d 'x=1'
[ "$STATUS" = "415" ] || fail "plugin rpc without JSON Content-Type: expected 415, got $STATUS"
raw POST "/api/plugins/demo/rpc" -H 'Content-Type: application/json' -d '{"method":"m","surface":"page"}'
[ "$STATUS" = "404" ] || fail "plugin rpc is not agent-grade: an unknown plugin should reach the handler (404), got $STATUS ($BODY)"
[ "$(jqb .error.code)" = "not_found" ] || fail "plugin rpc unknown id: error.code ($BODY)"
raw GET "/api/plugins/demo/rpc"
[ "$STATUS" = "405" ] || fail "plugin rpc must not answer a GET, got $STATUS"
raw GET "/api/plugins/demo/log" -H 'Origin: http://evil.example'
[ "$STATUS" = "403" ] || fail "plugin log with a foreign Origin: expected 403, got $STATUS ($BODY)"
raw GET "/api/plugins/demo/log" -H 'Host: evil.example'
[ "$STATUS" = "403" ] || fail "plugin log with a foreign Host: expected 403, got $STATUS"
api 404 GET "/api/plugins/demo/log?tail=5"
ok "plugin UI routes: sdk.js 200 + CORS, rpc JSON required and not agent-grade, log agent-grade, unknown plugin 404"

# ---- Git commit route (naru task 2740): the same gate and ladder ----
raw POST "/api/projects/$PROJ/git/commit" -H 'Origin: http://evil.example' -H 'Content-Type: application/json' \
  -d '{"worktree":"/x","message":"m"}'
[ "$STATUS" = "403" ] || fail "git commit with a foreign Origin: expected 403, got $STATUS ($BODY)"
raw POST "/api/projects/$PROJ/git/commit" -H 'Host: evil.example' -H 'Content-Type: application/json' \
  -d '{"worktree":"/x","message":"m"}'
[ "$STATUS" = "403" ] || fail "git commit with a foreign Host: expected 403, got $STATUS"
raw POST "/api/projects/$PROJ/git/commit" -d 'worktree=/x'
[ "$STATUS" = "415" ] || fail "git commit without JSON Content-Type: expected 415, got $STATUS"
api 422 POST "/api/projects/$PROJ/git/commit" '{"message":"m"}'
[ "$(jqb .error.code)" = "validation" ] || fail "git commit without a worktree: error.code ($BODY)"
api 422 POST "/api/projects/$PROJ/git/commit" '{"worktree":"/x","message":"m"}'
[ "$(jqb .error.message)" = "staged_digest is required" ] || fail "git commit without a staged_digest: message ($BODY)"
api 404 POST "/api/projects/$PROJ/git/commit" '{"worktree":"/x","message":"m","staged_digest":"0-0"}'
raw GET "/api/projects/$PROJ/git/commit"
[ "$STATUS" = "405" ] || fail "git commit must not answer a GET, got $STATUS"
api 200 GET "/api/projects/$PROJ/git/commit-info"
ok "git commit route: foreign Origin/Host 403, JSON required, worktree and staged_digest required 422, no folder 404, never a GET; commit-info 200"

# ---- Git branch and stash routes (naru task 2741): the same gate and ladder ----
# One body per route, WITHOUT the worktree (422) and WITH a worktree no project
# lists (404, and nothing reaches git).
for op in branch-create branch-switch branch-rename branch-delete stash-push stash-apply stash-pop stash-drop; do
  case "$op" in
    branch-create|branch-switch|branch-delete) rest='"name":"b"' ;;
    branch-rename) rest='"name":"b","new_name":"c"' ;;
    stash-push) rest='"message":"m"' ;;
    *) rest='"index":0,"hash":"h"' ;;
  esac
  raw POST "/api/projects/$PROJ/git/$op" -H 'Origin: http://evil.example' -H 'Content-Type: application/json' \
    -d "{\"worktree\":\"/x\",$rest}"
  [ "$STATUS" = "403" ] || fail "git $op with a foreign Origin: expected 403, got $STATUS ($BODY)"
  raw POST "/api/projects/$PROJ/git/$op" -H 'Host: evil.example' -H 'Content-Type: application/json' \
    -d "{\"worktree\":\"/x\",$rest}"
  [ "$STATUS" = "403" ] || fail "git $op with a foreign Host: expected 403, got $STATUS"
  raw POST "/api/projects/$PROJ/git/$op" -d 'worktree=/x'
  [ "$STATUS" = "415" ] || fail "git $op without JSON Content-Type: expected 415, got $STATUS"
  api 422 POST "/api/projects/$PROJ/git/$op" "{$rest}"
  [ "$(jqb .error.code)" = "validation" ] || fail "git $op without a worktree: error.code ($BODY)"
  api 404 POST "/api/projects/$PROJ/git/$op" "{\"worktree\":\"/x\",$rest}"
  raw GET "/api/projects/$PROJ/git/$op"
  [ "$STATUS" = "405" ] || fail "git $op must not answer a GET, got $STATUS"
done
ok "git branch/stash routes: foreign Origin/Host 403, JSON required, worktree required 422, no folder 404, never a GET"

# ---- Content-Type gate (cross-site form posts) ----

# No Content-Type at all.
raw POST "/api/tasks/1/release"
[ "$STATUS" = "415" ] || fail "POST without Content-Type: expected 415, got $STATUS"
[ "$(jqb .error.code)" = "validation" ] || fail "no Content-Type: error.code"
ok "Content-Type gate: a mutating request with no Content-Type is 415 validation"

# curl's default for -d is application/x-www-form-urlencoded: the exact
# cross-site form post the gate exists to reject.
raw POST "/api/tasks" -d "project_id=$PROJ&description=form+post"
[ "$STATUS" = "415" ] || fail "form-encoded POST: expected 415, got $STATUS"
ok "Content-Type gate: a form-encoded POST is 415 (the CSRF shape)"

raw POST "/api/tasks" -H 'Content-Type: text/plain' \
  -d "{\"project_id\":$PROJ,\"description\":\"text/plain\"}"
[ "$STATUS" = "415" ] || fail "text/plain POST: expected 415, got $STATUS"
ok "Content-Type gate: text/plain is 415"

# The gate compares the media type only, so a charset parameter is accepted —
# browsers and fetch() both send one.
raw POST "/api/tasks" -H 'Content-Type: application/json; charset=utf-8' \
  -d "{\"project_id\":$PROJ,\"description\":\"charset param\"}"
[ "$STATUS" = "201" ] || fail "application/json; charset=utf-8: expected 201, got $STATUS ($BODY)"
CHARSET_TASK=$(jqb .id)
ok "Content-Type gate: application/json; charset=utf-8 is accepted (param ignored)"

# Case-insensitive media type.
raw POST "/api/tasks" -H 'Content-Type: APPLICATION/JSON' \
  -d "{\"project_id\":$PROJ,\"description\":\"uppercase ct\"}"
[ "$STATUS" = "201" ] || fail "APPLICATION/JSON: expected 201, got $STATUS ($BODY)"
UPPER_TASK=$(jqb .id)
ok "Content-Type gate: the media type is matched case-insensitively"

# GETs carry no body and are exempt.
raw GET "/api/tasks"
[ "$STATUS" = "200" ] || fail "GET without Content-Type: expected 200, got $STATUS"
ok "Content-Type gate: GET is exempt"

# Every mutating verb is gated, not just POST.
for m in PATCH DELETE; do
  raw "$m" "/api/tasks/$CHARSET_TASK" -d 'x=1'
  [ "$STATUS" = "415" ] || fail "$m without JSON Content-Type: expected 415, got $STATUS"
done
ok "Content-Type gate: PATCH and DELETE are gated too"

# Clean up the two gate-probe tasks.
api 200 DELETE "/api/tasks/$CHARSET_TASK"
api 200 DELETE "/api/tasks/$UPPER_TASK"

# =====================================================================
# 2. Task routes: JSON contract + status codes
# =====================================================================

api 201 POST "/api/tasks" \
  "{\"project_id\":$PROJ,\"description\":\"Root task\\nbody text\",\"priority\":\"high\",\"tags\":[\"api\"]}"
T1=$(jqb .id)
[ "$(jqb .project_id)" = "$PROJ" ] || fail "POST /api/tasks: project_id"
[ "$(jqb .description)" = "Root task
body text" ] || fail "POST /api/tasks: description"
[ "$(jqb .name)" = "Root task" ] || fail "POST /api/tasks: name derived from the first line"
[ "$(jqb .status)" = "backlog" ] || fail "POST /api/tasks: default status is backlog, not todo"
[ "$(jqb .priority)" = "high" ] || fail "POST /api/tasks: priority"
[ "$(jqb '.tags | join(",")')" = "api" ] || fail "POST /api/tasks: tags"
[ "$(jqb .blocked)" = "false" ] || fail "POST /api/tasks: blocked derived false"
[ "$(jqb .owner)" = "null" ] || fail "POST /api/tasks: owner starts null"
[ "$(jqb .claimed_at)" = "null" ] || fail "POST /api/tasks: claimed_at starts null"
ok "POST /api/tasks: 201 + full Task JSON"

# A missing required field is a contract-shaped 422, not axum's plain-text 400.
api 422 POST "/api/tasks" "{\"project_id\":$PROJ}"
[ "$(jqb .error.code)" = "validation" ] || fail "POST missing description: error.code"
ok "POST /api/tasks missing a required field: 422 validation in the error shape"

api 422 POST "/api/tasks" "not json at all"
[ "$(jqb .error.code)" = "validation" ] || fail "POST malformed body: error.code"
ok "POST /api/tasks with a malformed body: 422 validation, not a plain-text 400"

# Note the asymmetry, pinned deliberately: an unknown *project* on create is
# `Error::Validation` (422) in `Store::create_task`, while an unknown *task* on
# show/update/delete/claim is `not_found` (404). Both shapes are load-bearing
# for callers; this asserts the one that actually ships.
api 422 POST "/api/tasks" '{"project_id":999999,"description":"orphan"}'
[ "$(jqb .error.code)" = "validation" ] || fail "POST unknown project: error.code"
ok "POST /api/tasks unknown project: 422 validation (not 404 — see Store::create_task)"

# ---- show ----
api 200 GET "/api/tasks/$T1"
[ "$(jqb .id)" = "$T1" ] || fail "GET /api/tasks/{id}: id"
[ "$(jqb .description)" = "Root task
body text" ] || fail "GET /api/tasks/{id}: carries description"
ok "GET /api/tasks/{id}: full Task JSON including description"

api 404 GET "/api/tasks/999999"
[ "$(jqb .error.code)" = "not_found" ] || fail "GET unknown task: error.code"
ok "GET /api/tasks/{id} unknown id: 404 not_found"

api 404 GET "/api/no-such-route"
[ "$(jqb .error.code)" = "not_found" ] || fail "GET unknown /api path: error.code"
ok "GET unknown /api path: 404 not_found JSON, not the SPA (task 3193)"

api 405 DELETE "/api/projects"
[ "$(jqb .error.code)" = "validation" ] || fail "DELETE wrong method: error.code ($BODY)"
[[ "$(jqb .error.message)" == *"method DELETE is not allowed on /api/projects"* ]] ||
  fail "DELETE wrong method: error.message ($BODY)"
ok "DELETE /api/projects wrong method: 405 validation JSON naming the method (task 3200)"

api 400 GET "/api/tasks/abc"
[ "$(jqb .error.code)" = "validation" ] || fail "GET non-numeric task id: error.code"
ok "GET /api/tasks/abc: 400 validation JSON, not plain text (task 3194)"

api 400 GET "/api/tasks?status=bogus"
[ "$(jqb .error.code)" = "validation" ] || fail "GET bad query string: error.code"
ok "GET /api/tasks?status=bogus: 400 validation JSON, not plain text (task 3197)"

# Every JSON-body handler maps a malformed body into the envelope, including
# the ones that once took a bare Json<T> (task 3198).
for route in "PUT /api/config" "POST /api/themes" "POST /api/tasks/$T1/notes"; do
  api 422 ${route% *} "${route#* }" '{bad'
  [ "$(jqb .error.code)" = "validation" ] || fail "$route malformed body: error.code ($BODY)"
done
ok "malformed JSON body on config/themes/notes: 422 validation JSON, not plain text (task 3198)"

# ---- list ---- (TaskSummary, not Task: no description)
api 200 GET "/api/tasks?project=$PROJ"
[ "$(jqb type)" = "array" ] || fail "GET /api/tasks: bare array"
[ "$(jqb 'map(select(.id == '"$T1"')) | length')" = "1" ] || fail "GET /api/tasks: contains T1"
[ "$(jqb 'map(has("description")) | any')" = "false" ] ||
  fail "GET /api/tasks: summaries must not carry description"
[ "$(jqb 'map(has("owner") and has("claimed_at") and has("blocked")) | all')" = "true" ] ||
  fail "GET /api/tasks: summaries must carry owner/claimed_at/blocked"
ok "GET /api/tasks: bare array of TaskSummary (no description; owner/claimed_at/blocked present)"

# ---- update ----
api 200 PATCH "/api/tasks/$T1" '{"acceptance":"ships","priority":"low"}'
[ "$(jqb .acceptance)" = "ships" ] || fail "PATCH: acceptance"
[ "$(jqb .priority)" = "low" ] || fail "PATCH: priority"
[ "$(jqb .description)" = "Root task
body text" ] || fail "PATCH: untouched fields survive"
ok "PATCH /api/tasks/{id}: 200 + full Task, partial update leaves other fields"

# `null` clears an optional long-text field; an absent key leaves it alone.
api 200 PATCH "/api/tasks/$T1" '{"acceptance":null}'
[ "$(jqb .acceptance)" = "null" ] || fail "PATCH acceptance:null: must clear"
ok "PATCH /api/tasks/{id}: explicit null clears an optional field"

# ...but the description is the task's identity, so it is the one body that
# cannot be cleared — `null` is a 422, not an erasure (task 660). The CLI's
# `--description ""` fails the same way; that pairing is the contract.
api 422 PATCH "/api/tasks/$T1" '{"description":null}'
[ "$(jqb .error.code)" = "validation" ] || fail "PATCH description:null: error.code"
api 200 GET "/api/tasks/$T1"
[ "$(jqb .description)" = "Root task
body text" ] || fail "PATCH description:null: body must survive the rejection"
# A replacement moves the derived name with it.
api 200 PATCH "/api/tasks/$T1" '{"description":"Root task renamed\nbody text"}'
[ "$(jqb .name)" = "Root task renamed" ] || fail "PATCH description: name follows the body"
ok "PATCH /api/tasks/{id}: description cannot be cleared (422), only replaced"

api 404 PATCH "/api/tasks/999999" '{"priority":"low"}'
[ "$(jqb .error.code)" = "not_found" ] || fail "PATCH unknown task: error.code"
ok "PATCH /api/tasks/{id} unknown id: 404 not_found"

# A task's project is immutable after creation, and the API must not offer a
# side door around that Store invariant.
api 200 PATCH "/api/tasks/$T1" "{\"project_id\":$OTHER}"
[ "$(jqb .project_id)" = "$PROJ" ] || fail "PATCH project_id: must be ignored, not applied"
ok "PATCH /api/tasks/{id}: an unknown project_id key cannot move the task"

# ---- dependencies / derived blocked ----
api 201 POST "/api/tasks" "{\"project_id\":$PROJ,\"description\":\"Blocker\"}"
T2=$(jqb .id)

api 200 POST "/api/tasks/$T1/block" "{\"on\":$T2}"
[ "$(jqb .blocked)" = "true" ] || fail "block: blocked must derive true"
ok "POST /api/tasks/{id}/block: 200 + the task with blocked derived true"

api 200 GET "/api/tasks/$T1/dependencies"
[ "$(jqb 'map(.id) | join(",")')" = "$T2" ] || fail "dependencies: expected [$T2]"
ok "GET /api/tasks/{id}/dependencies: the blockers, as full tasks"

api 200 GET "/api/tasks/$T2/dependents"
[ "$(jqb 'map(.id) | join(",")')" = "$T1" ] || fail "dependents: expected [$T1]"
ok "GET /api/tasks/{id}/dependents: the reverse edge"

# `blocked` is derived on every read, never stored: finishing the blocker
# clears it with no write to the blocked task.
api 200 PATCH "/api/tasks/$T2" '{"status":"done"}'
api 200 GET "/api/tasks/$T1"
[ "$(jqb .blocked)" = "false" ] || fail "blocked must clear when the blocker is done"
ok "blocked is derived: a done blocker unblocks with no write to the blocked task"

api 200 PATCH "/api/tasks/$T2" '{"status":"todo"}'
api 200 GET "/api/tasks?project=$PROJ&unblocked=true"
[ "$(jqb 'map(select(.id == '"$T1"')) | length')" = "0" ] ||
  fail "?unblocked=true must exclude the blocked task"
ok "GET /api/tasks?unblocked=true: excludes tasks with an open blocker"

# self-edge and cycle are both 409 cycle
api 409 POST "/api/tasks/$T1/block" "{\"on\":$T1}"
[ "$(jqb .error.code)" = "cycle" ] || fail "self-edge: error.code"
ok "POST .../block on itself: 409 cycle"

api 409 POST "/api/tasks/$T2/block" "{\"on\":$T1}"
[ "$(jqb .error.code)" = "cycle" ] || fail "cycle: error.code"
ok "POST .../block forming a cycle: 409 cycle"

api 200 POST "/api/tasks/$T1/unblock" "{\"on\":$T2}"
[ "$(jqb .blocked)" = "false" ] || fail "unblock: blocked must derive false"
ok "POST /api/tasks/{id}/unblock: 200, edge removed"

api 404 POST "/api/tasks/$T1/unblock" "{\"on\":$T2}"
[ "$(jqb .error.code)" = "not_found" ] || fail "unblock a missing edge: error.code"
ok "POST .../unblock with no such edge: 404 not_found"

# =====================================================================
# 3. Claim routes (task 563)
# =====================================================================

api 200 POST "/api/tasks/$T1/claim" '{"owner":"session-aaa"}'
[ "$(jqb .status)" = "in_progress" ] || fail "claim: must move the task to in_progress"
[ "$(jqb .owner)" = "session-aaa" ] || fail "claim: owner"
[ "$(jqb .claimed_at)" != "null" ] || fail "claim: claimed_at set"
CLAIMED_AT=$(jqb .claimed_at)
ok "POST /api/tasks/{id}/claim: 200 + full Task, in_progress with owner + claimed_at"

# The claim rides on TaskSummary too, so one list call answers live-vs-abandoned.
api 200 GET "/api/tasks?project=$PROJ"
[ "$(jqb 'map(select(.id == '"$T1"')) | .[0].owner')" = "session-aaa" ] ||
  fail "list: TaskSummary must carry the owner"
[ "$(jqb 'map(select(.id == '"$T1"')) | .[0].claimed_at')" = "$CLAIMED_AT" ] ||
  fail "list: TaskSummary must carry claimed_at"
ok "GET /api/tasks: the claim is visible in the list payload, not only on show"

# A rival owner is a conflict — the only guard against two agents in one repo.
api 409 POST "/api/tasks/$T1/claim" '{"owner":"session-bbb"}'
[ "$(jqb .error.code)" = "conflict" ] || fail "rival claim: error.code"
grep -q "session-aaa" <<<"$BODY" || fail "rival claim: message must name the holder"
ok "POST .../claim by a rival owner: 409 conflict naming the current holder"

# The asymmetry the pair exists for: `updated_at` moves on any field write,
# `claimed_at` must move ONLY on claim/renew. Timestamps are second-grained
# SQLite `datetime('now')`, so a real sleep is required to tell them apart.
sleep 2
api 200 PATCH "/api/tasks/$T1" '{"description":"Root task touched\nbody text"}'
[ "$(jqb .claimed_at)" = "$CLAIMED_AT" ] ||
  fail "an ordinary update must not restamp claimed_at (was $CLAIMED_AT, now $(jqb .claimed_at))"
[ "$(jqb .updated_at)" != "$CLAIMED_AT" ] ||
  fail "updated_at did not move — the claimed_at assert above is vacuous"
[ "$(jqb .owner)" = "session-aaa" ] || fail "an ordinary update must not drop the claim"
ok "PATCH on a claimed task: updated_at moves, claimed_at does not (the liveness asymmetry)"

# Re-claiming with the SAME owner is a renewal, not a conflict.
api 200 POST "/api/tasks/$T1/claim" '{"owner":"session-aaa"}'
[ "$(jqb .owner)" = "session-aaa" ] || fail "renew: owner unchanged"
[ "$(jqb .claimed_at)" != "$CLAIMED_AT" ] || fail "renew: claimed_at must move"
ok "POST .../claim by the same owner: 200 renewal, claimed_at moves"

# --force breaks a live claim.
api 200 POST "/api/tasks/$T1/claim" '{"owner":"session-bbb","force":true}'
[ "$(jqb .owner)" = "session-bbb" ] || fail "force: owner must be replaced"
ok "POST .../claim with force:true: 200, the rival claim is broken"

# An empty/whitespace owner is a validation error, not a null claim.
api 422 POST "/api/tasks/$T1/claim" '{"owner":"   "}'
[ "$(jqb .error.code)" = "validation" ] || fail "blank owner: error.code"
ok "POST .../claim with a blank owner: 422 validation"

api 422 POST "/api/tasks/$T1/claim" '{}'
[ "$(jqb .error.code)" = "validation" ] || fail "missing owner field: error.code"
ok "POST .../claim with no owner field: 422 validation"

api 404 POST "/api/tasks/999999/claim" '{"owner":"session-aaa"}'
[ "$(jqb .error.code)" = "not_found" ] || fail "claim unknown task: error.code"
ok "POST .../claim on an unknown task: 404 not_found"

# ---- release ----
api 200 POST "/api/tasks/$T1/release"
[ "$(jqb .owner)" = "null" ] || fail "release: owner cleared"
[ "$(jqb .claimed_at)" = "null" ] || fail "release: claimed_at cleared"
[ "$(jqb .status)" = "in_progress" ] || fail "release: status must be left alone"
ok "POST /api/tasks/{id}/release: 200, claim cleared, status untouched"

# Unguarded and idempotent by design — it is the stale-claim breaker.
api 200 POST "/api/tasks/$T1/release"
[ "$(jqb .owner)" = "null" ] || fail "second release: still null"
ok "POST .../release twice: idempotent, no conflict"

api 404 POST "/api/tasks/999999/release"
[ "$(jqb .error.code)" = "not_found" ] || fail "release unknown task: error.code"
ok "POST .../release on an unknown task: 404 not_found"

# ---- move (naru task 2729) ----
api 201 POST "/api/projects" '{"name":"Move dest"}'
MDST=$(jqb .id)
api 201 POST "/api/tasks" "{\"project_id\":$PROJ,\"description\":\"Movable\"}"
TMV=$(jqb .id)
api 200 POST "/api/tasks/$TMV/move" "{\"project_id\":$MDST}"
[ "$(jqb .project_id)" = "$MDST" ] || fail "move: project_id"
api 409 POST "/api/tasks/$T1/move" "{\"project_id\":$MDST}"
[ "$(jqb .error.code)" = "conflict" ] || fail "move an in_progress task: conflict"
api 404 POST "/api/tasks/$TMV/move" '{"project_id":999999}'
[ "$(jqb .error.code)" = "not_found" ] || fail "move to an unknown project: not_found"
ok "POST /api/tasks/{id}/move: 200 moved, 409 while in_progress, 404 unknown project"

# An in_progress task with a null owner is not a live hold, so it is claimable
# without --force (a plain status flip, or a pre-claims row).
api 200 POST "/api/tasks/$T1/claim" '{"owner":"session-ccc"}'
[ "$(jqb .owner)" = "session-ccc" ] || fail "claim over a null owner: owner"
ok "POST .../claim on an in_progress task with a null owner: 200 without force"

# ---- stale claims (task 1017): ?stale_claim_minutes, a read-side filter ----
#
# T1 is claimed as of a moment ago; TSTALE gets a claim aged in the db
# directly (nothing in mesa moves `claimed_at` backwards — that asymmetry is
# the whole feature), and TFREE is never claimed at all. The task is deleted
# again at the end so the sections below see the fixtures they expect.
api 201 POST "/api/tasks" "{\"project_id\":$PROJ,\"description\":\"Abandoned run\"}"
TSTALE=$(jqb .id)
api 201 POST "/api/tasks" "{\"project_id\":$PROJ,\"description\":\"Never claimed\"}"
TFREE=$(jqb .id)
api 200 POST "/api/tasks/$TSTALE/claim" '{"owner":"session-gone"}'
sqlite3 "$MESA_DB" \
  "UPDATE tasks SET claimed_at = datetime('now', '-90 minutes') WHERE id = $TSTALE;"

api 200 GET "/api/tasks?project=$PROJ&stale_claim_minutes=30"
[ "$(jqb "any(.[]; .id == $TSTALE)")" = "true" ] ||
  fail "stale_claim_minutes: a 90-minute-old claim must be listed"
[ "$(jqb "any(.[]; .id == $T1)")" = "false" ] ||
  fail "stale_claim_minutes: a claim taken moments ago must not be listed"
[ "$(jqb "any(.[]; .id == $TFREE)")" = "false" ] ||
  fail "stale_claim_minutes: an unclaimed task must never be listed"
[ "$(jqb 'map(.claimed_at != null) | all')" = "true" ] ||
  fail "stale_claim_minutes: every listed task must carry a claim"
ok "GET /api/tasks?stale_claim_minutes=30: the aged claim only"

# 0 is legal and means "every claimed task" — no validation on it.
api 200 GET "/api/tasks?project=$PROJ&stale_claim_minutes=0"
[ "$(jqb "any(.[]; .id == $TSTALE)")" = "true" ] &&
  [ "$(jqb "any(.[]; .id == $T1)")" = "true" ] ||
  fail "stale_claim_minutes=0: every claimed task"
[ "$(jqb "any(.[]; .id == $TFREE)")" = "false" ] ||
  fail "stale_claim_minutes=0: an unclaimed task is still never listed"
ok "GET /api/tasks?stale_claim_minutes=0: every claimed task, unclaimed still excluded"

# ANDs with the existing filters, and the unfiltered read is unchanged.
api 200 GET "/api/tasks?project=$PROJ&status=todo&stale_claim_minutes=0"
[ "$(jqb length)" = "0" ] || fail "stale_claim_minutes: must AND with status"
api 200 GET "/api/tasks?project=$PROJ"
[ "$(jqb "any(.[]; .id == $TFREE)")" = "true" ] ||
  fail "the param is opt-in: an unflagged read must still list everything"
ok "GET /api/tasks?stale_claim_minutes: ANDs with status, absent means unfiltered"

# A read never releases — that stays the explicit act.
api 200 GET "/api/tasks/$TSTALE"
[ "$(jqb .owner)" = "session-gone" ] || fail "stale filter: a read must not release the claim"
ok "GET /api/tasks?stale_claim_minutes: a read never releases the claim"

api 200 DELETE "/api/tasks/$TSTALE"
api 200 DELETE "/api/tasks/$TFREE"

# Leaving in_progress clears the claim, so no done/cancelled row stays owned.
api 200 PATCH "/api/tasks/$T1" '{"status":"done"}'
[ "$(jqb .owner)" = "null" ] || fail "status leaving in_progress must clear owner"
[ "$(jqb .claimed_at)" = "null" ] || fail "status leaving in_progress must clear claimed_at"
ok "PATCH status out of in_progress: the claim is cleared"

# =====================================================================
# 4. Archived-project scoping over HTTP
# =====================================================================

api 201 POST "/api/tasks" "{\"project_id\":$OTHER,\"description\":\"Task in a soon-archived project\"}"
T3=$(jqb .id)

api 200 POST "/api/projects/$OTHER/archive"
[ "$(jqb .archived)" = "true" ] || fail "archive: archived flag"
ok "POST /api/projects/{id}/archive: 200 + the project with archived true"

api 200 GET "/api/tasks"
[ "$(jqb 'map(select(.id == '"$T3"')) | length')" = "0" ] ||
  fail "unscoped GET /api/tasks must exclude an archived project's tasks"
ok "GET /api/tasks unscoped: excludes tasks of archived projects"

api 200 GET "/api/tasks?project=$OTHER"
[ "$(jqb 'map(select(.id == '"$T3"')) | length')" = "1" ] ||
  fail "scoped GET /api/tasks?project= must still return an archived project's tasks"
ok "GET /api/tasks?project=<archived>: a scoped read is unaffected by the flag"

api 200 GET "/api/projects"
[ "$(jqb 'map(select(.id == '"$OTHER"')) | length')" = "0" ] ||
  fail "GET /api/projects must exclude archived projects by default"
api 200 GET "/api/projects?include_archived=true"
[ "$(jqb 'map(select(.id == '"$OTHER"')) | length')" = "1" ] ||
  fail "GET /api/projects?include_archived=true must widen to archived projects"
ok "GET /api/projects: hides archived by default, ?include_archived=true widens"

api 200 POST "/api/projects/$OTHER/unarchive"
[ "$(jqb .archived)" = "false" ] || fail "unarchive: archived flag"
api 200 GET "/api/tasks"
[ "$(jqb 'map(select(.id == '"$T3"')) | length')" = "1" ] ||
  fail "unarchive must restore the project's tasks to unscoped reads"
ok "POST /api/projects/{id}/unarchive: 200, tasks return to unscoped reads"

# ---- delete echoes the destroyed records, subtasks included ----
api 201 POST "/api/tasks" "{\"project_id\":$PROJ,\"description\":\"Cascade parent\"}"
CP=$(jqb .id)
api 201 POST "/api/tasks" "{\"project_id\":$PROJ,\"description\":\"Cascade child\",\"parent_id\":$CP}"
CC=$(jqb .id)

api 200 DELETE "/api/tasks/$CP"
[ "$(jqb type)" = "array" ] || fail "DELETE: must echo an array of destroyed records"
[ "$(jqb '.[0].id')" = "$CP" ] || fail "DELETE: the task itself comes first"
[ "$(jqb 'map(.id) | sort | join(",")')" = "$CP,$CC" ] ||
  fail "DELETE: must echo the task and its subtask"
ok "DELETE /api/tasks/{id}: 200, echoes the destroyed task and its subtasks"

api 404 GET "/api/tasks/$CC"
ok "DELETE /api/tasks/{id}: the subtask is really gone (cascade)"

api 404 DELETE "/api/tasks/999999"
[ "$(jqb .error.code)" = "not_found" ] || fail "DELETE unknown task: error.code"
ok "DELETE /api/tasks/{id} unknown id: 404 not_found"

# =====================================================================
# 5. Project sort_order: the drag-reorder round-trip (task 666)
# =====================================================================

# Baseline: creation order, one sort_order apart, and PROJ was created first.
api 200 GET "/api/projects"
[ "$(jqb 'map(select(.id == '"$PROJ"' or .id == '"$OTHER"')) | map(.id) | join(",")')" \
  = "$PROJ,$OTHER" ] ||
  fail "GET /api/projects: new projects must list in creation order"
ok "GET /api/projects: sort_order backfill/next-value keeps creation order"

api 200 GET "/api/projects/$PROJ"
FIRST_ORDER=$(jqb .sort_order)
[ "$FIRST_ORDER" != "null" ] || fail "GET /api/projects/{id}: sort_order must be serialized"
# `sort_order` is a REAL, so it comes back as `1.0` — do the arithmetic and the
# comparisons in jq, never in bash's integer-only $(( )).
NEW_ORDER=$(jq -n --argjson f "$FIRST_ORDER" '$f - 1')

# The drag: one PATCH of the moved project alone, with the value the sidebar
# computes for an insert above the head (`first - 1`).
api 200 PATCH "/api/projects/$OTHER" "{\"sort_order\": $NEW_ORDER}"
[ "$(jqb ".sort_order == $NEW_ORDER")" = "true" ] ||
  fail "PATCH /api/projects/{id}: sort_order must round-trip"
ok "PATCH /api/projects/{id} {sort_order}: 200 + the new value"

api 200 GET "/api/projects"
[ "$(jqb 'map(select(.id == '"$PROJ"' or .id == '"$OTHER"')) | map(.id) | join(",")')" \
  = "$OTHER,$PROJ" ] ||
  fail "GET /api/projects must reflect the new sort_order"
ok "GET /api/projects: the reordered project moved, the other one did not"

# The un-dragged project keeps the value it had — one drag is one write.
api 200 GET "/api/projects/$PROJ"
[ "$(jqb ".sort_order == $FIRST_ORDER")" = "true" ] ||
  fail "PATCH of one project must not rewrite another's sort_order"
ok "PATCH sort_order: neighbours are untouched"

# Omitting the field leaves it alone; a non-numeric value is a 422, never a
# silent no-op.
api 200 PATCH "/api/projects/$OTHER" '{"name":"API gate archived project"}'
[ "$(jqb ".sort_order == $NEW_ORDER")" = "true" ] ||
  fail "a PATCH without sort_order must leave it unchanged"
ok "PATCH without sort_order: value unchanged"

api 422 PATCH "/api/projects/$OTHER" '{"sort_order":"first"}'
ok "PATCH /api/projects/{id} non-numeric sort_order: 422"

# =====================================================================
# 5b. Subprojects: parent_id over HTTP (task 668)
# =====================================================================

api 201 POST "/api/projects" '{"name":"Subproject parent"}'
SP=$(jqb .id)
[ "$(jqb .parent_id)" = "null" ] || fail "POST /api/projects: default parent_id must be null"

api 201 POST "/api/projects" "{\"name\":\"Subproject child\",\"parent_id\":$SP}"
SC=$(jqb .id)
[ "$(jqb .parent_id)" = "$SP" ] || fail "POST /api/projects {parent_id}: must nest"
api 201 POST "/api/projects" "{\"name\":\"Subproject grandchild\",\"parent_id\":$SC}"
SG=$(jqb .id)
ok "POST /api/projects {parent_id}: 201, nests arbitrarily deep"

# The list keeps its shape: one flat array, each row carrying parent_id.
api 200 GET "/api/projects"
[ "$(jqb 'map(select(.id == '"$SG"')) | .[0].parent_id')" = "$SC" ] ||
  fail "GET /api/projects: each row must carry parent_id"
[ "$(jqb 'map(select(.id == '"$SP"' or .id == '"$SC"' or .id == '"$SG"')) | map(.id) | join(",")')" \
  = "$SP,$SC,$SG" ] ||
  fail "GET /api/projects: a new child must sort last among its siblings"
ok "GET /api/projects: flat array, parent_id present, child sorts last"

# Reparent, then detach with an explicit null.
api 200 PATCH "/api/projects/$SG" "{\"parent_id\":$SP}"
[ "$(jqb .parent_id)" = "$SP" ] || fail "PATCH parent_id: must reparent"
api 200 PATCH "/api/projects/$SG" '{"parent_id":null}'
[ "$(jqb .parent_id)" = "null" ] || fail "PATCH parent_id null: must detach to top level"
# Omitting the field leaves it alone (the double-option contract).
api 200 PATCH "/api/projects/$SG" "{\"parent_id\":$SC}"
api 200 PATCH "/api/projects/$SG" '{"name":"Subproject grandchild"}'
[ "$(jqb .parent_id)" = "$SC" ] || fail "a PATCH without parent_id must leave it unchanged"
ok "PATCH /api/projects/{id} {parent_id}: reparents, null detaches, absent is a no-op"

# No new error codes: a cycle is the existing 409, an unknown parent the 422.
api 409 PATCH "/api/projects/$SP" "{\"parent_id\":$SP}"
[ "$(jqb .error.code)" = "cycle" ] || fail "self-parent over HTTP: error.code"
api 409 PATCH "/api/projects/$SP" "{\"parent_id\":$SG}"
[ "$(jqb .error.code)" = "cycle" ] || fail "deep cycle over HTTP: error.code"
api 422 PATCH "/api/projects/$SP" '{"parent_id":999999}'
[ "$(jqb .error.code)" = "validation" ] || fail "unknown parent over HTTP: error.code"
api 422 POST "/api/projects" '{"name":"orphan","parent_id":999999}'
ok "parent_id: 409 cycle / 422 validation, no new error codes"

# Archiving the parent hides the subtree from unscoped reads only.
api 201 POST "/api/tasks" "{\"project_id\":$SG,\"description\":\"grandchild work\"}"
SGT=$(jqb .id)
api 200 POST "/api/projects/$SP/archive"
api 200 GET "/api/projects"
[ "$(jqb 'map(select(.id == '"$SC"' or .id == '"$SG"')) | length')" = "0" ] ||
  fail "archive cascade over HTTP: descendants must leave GET /api/projects"
api 200 GET "/api/tasks"
[ "$(jqb 'map(select(.id == '"$SGT"')) | length')" = "0" ] ||
  fail "archive cascade over HTTP: a descendant's tasks must leave unscoped GET /api/tasks"
api 200 GET "/api/projects/$SG"
[ "$(jqb .archived)" = "false" ] ||
  fail "archive cascade: a descendant's own archived flag must stay false"
api 200 GET "/api/tasks?project=$SG"
[ "$(jqb 'map(select(.id == '"$SGT"')) | length')" = "1" ] ||
  fail "archive cascade: a scoped read of a live child must be unaffected"
api 200 GET "/api/projects?include_archived=true"
[ "$(jqb 'map(select(.id == '"$SG"')) | length')" = "1" ] ||
  fail "?include_archived=true must still return the whole tree"
api 200 POST "/api/projects/$SP/unarchive"
api 200 GET "/api/projects"
[ "$(jqb 'map(select(.id == '"$SG"')) | length')" = "1" ] ||
  fail "unarchive of the root must restore the subtree in one call"
ok "archive/unarchive cascade over HTTP: unscoped only, one write, scoped reads unaffected"

# Deleting the root destroys the subtree; the echo carries every row.
api 200 DELETE "/api/projects/$SP"
[ "$(jqb .project.id)" = "$SP" ] || fail "DELETE project: root echoed"
[ "$(jqb '.subprojects | map(.id) | join(",")')" = "$SC,$SG" ] ||
  fail "DELETE project: subprojects echoed depth-first"
[ "$(jqb "any(.tasks[]; .id == $SGT)")" = "true" ] ||
  fail "DELETE project: a descendant's tasks must be echoed"
api 404 GET "/api/projects/$SG"
ok "DELETE /api/projects/{id}: cascades the subtree, echoes every destroyed row"

api 201 POST "/api/projects" '{"name":"Subproject leaf"}'
SL=$(jqb .id)
api 200 DELETE "/api/projects/$SL"
[ "$(jqb '.subprojects | length')" = "0" ] ||
  fail "DELETE a leaf project: subprojects must be []"
ok "DELETE /api/projects/{id} on a leaf: unchanged apart from an empty subprojects"

# =====================================================================
# 5a2. POST /api/inbox/{id}/read — read/unread (mesa task 831)
# =====================================================================
#
# The web Inbox stamps an item read once it has been held open or heard. The
# stamp is *when it was first read*, so the route has to be idempotent — the
# page fires it without knowing whether it already has — and it must never move
# a stamp that is already there.

# Every item names the task it came from (mesa task 847), so the inbox section
# needs a real task of its own to point at. Created through the CLI (same db)
# so the id is known before the first POST.
INBOX_TASK=$("$MESA" task create "$PROJ" "wire the inbox to its origin task" | jq -r .id)

api 201 POST "/api/inbox" "{\"body\":\"unread on arrival\",\"author\":\"api-check\",\"task_id\":$INBOX_TASK}"
READ_ID=$(jqb .id)
[ "$(jqb .read_at)" = "null" ] || fail "inbox create: a new item must be unread"
# Naru task 3118: a create body that names no kind is a change request.
[ "$(jqb .kind)" = "change-request" ] ||
  fail "inbox create: an omitted kind must default to change-request"
api 201 POST "/api/inbox" "{\"body\":\"please tint the rows\",\"kind\":\"change-request\",\"task_id\":$INBOX_TASK}"
KIND_ID=$(jqb .id)
[ "$(jqb .kind)" = "change-request" ] || fail "inbox create: kind must round-trip"
api 422 POST "/api/inbox" "{\"body\":\"nope\",\"kind\":\"bug-report\",\"task_id\":$INBOX_TASK}"
api 422 POST "/api/inbox" "{\"body\":\"nope\",\"kind\":\"task-summary\",\"task_id\":$INBOX_TASK}"
api 201 POST "/api/inbox" '{"body":"ship tonight?","kind":"question"}'
[ "$(jqb .question_status)" = "open" ] && [ "$(jqb .question_id)" != "null" ] ||
  fail "inbox create: a question must queue an ask"
api 200 DELETE "/api/inbox/$(jqb .id)"
api 200 DELETE "/api/inbox/$KIND_ID"
ok "POST /api/inbox: kind round-trips, defaults to change-request, question queues an ask, unknown kind is 422"

# task_id (mesa task 847) is optional since naru task 3118, and so is
# project_id (a pre-route); an unknown project_id is 422.
api 201 POST "/api/inbox" '{"body":"from an outside system","kind":"external"}'
[ "$(jqb .task_id)" = "null" ] && [ "$(jqb .project_name)" = "null" ] ||
  fail "inbox create without task_id: no origin"
api 200 DELETE "/api/inbox/$(jqb .id)"
api 201 POST "/api/inbox" "{\"body\":\"routed\",\"project_id\":$PROJ}"
[ "$(jqb .project_id)" = "$PROJ" ] || fail "inbox create: project_id pre-routes"
api 200 DELETE "/api/inbox/$(jqb .id)"
api 422 POST "/api/inbox" '{"body":"nowhere","project_id":999999}'
ok "POST /api/inbox: task_id and project_id optional, unknown project_id is 422"

api 422 POST "/api/inbox" '{"body":"from nowhere","task_id":999999}'
[ "$(jqb .error.code)" = "validation" ] ||
  fail "inbox create: an unknown task_id must be validation"
ok "POST /api/inbox: an unknown task_id is 422 validation"

api 201 POST "/api/inbox" "{\"body\":\"reporting back\",\"task_id\":$INBOX_TASK}"
ORIGIN_ID=$(jqb .id)
[ "$(jqb .task_id)" = "$INBOX_TASK" ] || fail "inbox create: task_id must round-trip"
[ "$(jqb .task_name)" = "wire the inbox to its origin task" ] ||
  fail "inbox create: task_name must be the origin task's derived name"
[ "$(jqb .project_name)" = "API gate project" ] ||
  fail "inbox create: project_name must be the origin task's project"
# It is the item's ORIGIN, not its assignment: triage is still untouched.
[ "$(jqb .project_id)" = "null" ] ||
  fail "inbox create: naming a task must not assign the item"
api 200 DELETE "/api/inbox/$ORIGIN_ID"
ok "POST /api/inbox: task_id round-trips with the derived task_name/project_name"

api 200 POST "/api/inbox/$READ_ID/read"
FIRST_READ=$(jqb .read_at)
[ "$FIRST_READ" != "null" ] || fail "inbox read: read_at must be stamped"
ok "POST /api/inbox/{id}/read: stamps read_at on an unread item"

api 200 POST "/api/inbox/$READ_ID/read"
[ "$(jqb .read_at)" = "$FIRST_READ" ] ||
  fail "inbox read: a second mark must not move the stamp"
api 200 GET "/api/inbox/$READ_ID"
[ "$(jqb .read_at)" = "$FIRST_READ" ] || fail "inbox read: the stamp must persist"
ok "POST /api/inbox/{id}/read: idempotent — the stamp is when it was FIRST read"

api 404 POST "/api/inbox/999999/read"
[ "$(jqb .error.code)" = "not_found" ] || fail "inbox read: unknown id must be not_found"
# It mutates, so it sits behind the Content-Type gate like every other write.
raw POST "/api/inbox/$READ_ID/read"
[ "$STATUS" = "415" ] ||
  fail "inbox read: a form-shaped POST must be refused, got $STATUS ($BODY)"
ok "POST /api/inbox/{id}/read: 404 on an unknown id, and inside the Content-Type gate"

# =====================================================================
# 5a3. POST /api/inbox/{id}/archive — the third triage answer (mesa task 845)
# =====================================================================
#
# Archiving sets an item aside without triaging or destroying it. Unlike the
# read mark it TOGGLES, so the direction rides in the body — and both
# directions are idempotent, so a second press cannot move the first's stamp.

api 201 POST "/api/inbox" "{\"body\":\"nothing to do here\",\"author\":\"api-check\",\"task_id\":$INBOX_TASK}"
ARCH_ID=$(jqb .id)
[ "$(jqb .archived_at)" = "null" ] || fail "inbox create: a new item must be live"

api 200 POST "/api/inbox/$ARCH_ID/archive" '{"archived":true}'
FIRST_ARCH=$(jqb .archived_at)
[ "$FIRST_ARCH" != "null" ] || fail "inbox archive: archived_at must be stamped"
[ "$(jqb .read_at)" = "null" ] ||
  fail "inbox archive: archiving must not mark the item read"
api 200 POST "/api/inbox/$ARCH_ID/archive" '{"archived":true}'
[ "$(jqb .archived_at)" = "$FIRST_ARCH" ] ||
  fail "inbox archive: re-archiving must not move the stamp"
ok "POST /api/inbox/{id}/archive: stamps archived_at once, independent of read"

api 200 POST "/api/inbox/$ARCH_ID/archive" '{"archived":false}'
[ "$(jqb .archived_at)" = "null" ] ||
  fail "inbox archive: --undo must clear the stamp"
api 200 GET "/api/inbox/$ARCH_ID"
[ "$(jqb .archived_at)" = "null" ] || fail "inbox archive: the clear must persist"
ok "POST /api/inbox/{id}/archive: toggles back, unlike the read mark"

# The archive may say why (mesa task 1168): `reason` is stored as
# `archive_reason`, rides with the stamp (re-archiving moves neither), is
# cleared by the un-archive, and is refused past 1000 chars writing nothing.
# The old `{archived: <bool>}` body still works — the key is optional.
api 200 POST "/api/inbox/$ARCH_ID/archive" '{"archived":true,"reason":"duplicate of task 12"}'
[ "$(jqb .archive_reason)" = "duplicate of task 12" ] ||
  fail "inbox archive: reason must be stored as archive_reason"
api 200 POST "/api/inbox/$ARCH_ID/archive" '{"archived":true,"reason":"a second verdict"}'
[ "$(jqb .archive_reason)" = "duplicate of task 12" ] ||
  fail "inbox archive: re-archiving must not move the reason"
api 200 GET "/api/inbox/$ARCH_ID"
[ "$(jqb .archive_reason)" = "duplicate of task 12" ] || fail "inbox archive: the reason must persist"
api 200 POST "/api/inbox/$ARCH_ID/archive" '{"archived":false}'
[ "$(jqb .archive_reason)" = "null" ] ||
  fail "inbox archive: the un-archive must clear the reason with the stamp"
LONG_REASON=$(printf 'x%.0s' $(seq 1 1001))
api 422 POST "/api/inbox/$ARCH_ID/archive" "{\"archived\":true,\"reason\":\"$LONG_REASON\"}"
[ "$(jqb .error.code)" = "validation" ] ||
  fail "inbox archive: a reason over 1000 chars must be validation"
api 200 GET "/api/inbox/$ARCH_ID"
[ "$(jqb .archived_at)" = "null" ] || fail "inbox archive: an over-length reason must write nothing"
ok "POST /api/inbox/{id}/archive: reason stored as archive_reason, kept on re-archive, cleared by undo, 422 past 1000 chars writing nothing"

# `outcome` (mesa task 1248) is the enumerated twin and rides the same way; a
# value outside the fixed four is a 422 from serde, writing nothing.
api 200 POST "/api/inbox/$ARCH_ID/archive" '{"archived":true,"outcome":"converted-to-task"}'
[ "$(jqb .archive_outcome)" = "converted-to-task" ] ||
  fail "inbox archive: outcome must be stored as archive_outcome"
api 200 POST "/api/inbox/$ARCH_ID/archive" '{"archived":true,"outcome":"duplicate"}'
[ "$(jqb .archive_outcome)" = "converted-to-task" ] ||
  fail "inbox archive: re-archiving must not move the outcome"
api 200 GET "/api/inbox/$ARCH_ID"
[ "$(jqb .archive_outcome)" = "converted-to-task" ] || fail "inbox archive: the outcome must persist"
api 200 POST "/api/inbox/$ARCH_ID/archive" '{"archived":false}'
[ "$(jqb .archive_outcome)" = "null" ] ||
  fail "inbox archive: the un-archive must clear the outcome with the stamp"
api 422 POST "/api/inbox/$ARCH_ID/archive" '{"archived":true,"outcome":"bogus"}'
api 200 GET "/api/inbox/$ARCH_ID"
[ "$(jqb .archived_at)" = "null" ] || fail "inbox archive: an unknown outcome must write nothing"
ok "POST /api/inbox/{id}/archive: outcome stored as archive_outcome, kept on re-archive, cleared by undo, 422 for an unknown value writing nothing"

api 404 POST "/api/inbox/999999/archive" '{"archived":true}'
[ "$(jqb .error.code)" = "not_found" ] ||
  fail "inbox archive: unknown id must be not_found"
# It mutates, so it sits behind the Content-Type gate like every other write.
raw POST "/api/inbox/$ARCH_ID/archive" -d 'archived=true'
[ "$STATUS" = "415" ] ||
  fail "inbox archive: a form-shaped POST must be refused, got $STATUS ($BODY)"
ok "POST /api/inbox/{id}/archive: 404 on an unknown id, and inside the Content-Type gate"

# =====================================================================
# 5a4. PATCH /api/inbox/{id} — assign (mesa task 1269)
# =====================================================================
#
# Assigning converts the item into a backlog task and answers with that task,
# not the item. Until mesa task 1269 it also DELETED the item, which made
# `ArchiveOutcome::ConvertedToTask` a value nothing could write and destroyed the
# request the moment it was triaged; it now archives the item with that outcome
# and a `converted_task_id` pointer, and the claim on that pointer is what makes
# a second assign a `conflict` rather than a second task.

api 201 POST "/api/inbox" "{\"body\":\"please tint the rows\",\"kind\":\"change-request\",\"task_id\":$INBOX_TASK}"
CONV_ID=$(jqb .id)
api 200 PATCH "/api/inbox/$CONV_ID" "{\"project_id\":$PROJ}"
CONV_TASK=$(jqb .id)
[ "$(jqb .status)" = "backlog" ] || fail "inbox assign: the created task must land in the backlog"
[ "$(jqb .project_id)" = "$PROJ" ] || fail "inbox assign: the created task's project"
[ "$(jqb .description)" = "please tint the rows" ] ||
  fail "inbox assign: the task's description must be the item's body verbatim"

api 200 GET "/api/inbox/$CONV_ID"
[ "$(jqb .archived_at)" != "null" ] || fail "inbox assign: the item must be archived, not deleted"
[ "$(jqb .archive_outcome)" = "converted-to-task" ] ||
  fail "inbox assign: archive_outcome must be converted-to-task"
[ "$(jqb .converted_task_id)" = "$CONV_TASK" ] ||
  fail "inbox assign: converted_task_id must name the created task"
# Assign has no prose verdict of its own, and reading is a fact about the past.
[ "$(jqb .archive_reason)" = "null" ] || fail "inbox assign: must write no archive_reason"
ok "PATCH /api/inbox/{id}: returns the created task, archives the item as converted-to-task"

# The claim is `converted_task_id IS NULL`, so a second assign can never make a
# second task: 409 `conflict`, naming the task the item already became.
api 409 PATCH "/api/inbox/$CONV_ID" "{\"project_id\":$PROJ}"
[ "$(jqb .error.code)" = "conflict" ] || fail "inbox assign: a second PATCH must be conflict"
jqb .error.message | grep -q "$CONV_TASK" ||
  fail "inbox assign: the conflict must name the task it already became"
api 200 GET "/api/inbox/$CONV_ID"
[ "$(jqb .converted_task_id)" = "$CONV_TASK" ] ||
  fail "inbox assign: the refused second PATCH must write nothing"
ok "PATCH /api/inbox/{id}: a second assign is 409 conflict naming the task, writing nothing"

# =====================================================================
# 5b. GET /api/inbox/{id}/speak — reading an item aloud (mesa task 815)
# =====================================================================
#
# The route asks the naru-audio daemon for speech and answers audio bytes. With
# no daemon running (this gate starts none) a permitted request is 503
# `unavailable`, which is what proves it reached the handler; what is asserted
# here is the outside-mesa failure being `unavailable` rather than a 500, the
# unknown-id 404, and the gate — this is `require_agent_access`, stricter than
# the task routes beside it.

HOSTILE='$(touch '"$TMP"'/pwned); rm -rf / # spoken'
SPEAK_ID=$("$MESA" inbox add --task "$INBOX_TASK" "$HOSTILE" | jq -r .id)

speak() { # speak <path> [curl args...] -> STATUS, $TMP/audio, $TMP/headers
  local path=$1
  shift
  STATUS=$(curl -s -o "$TMP/audio" -D "$TMP/headers" -w '%{http_code}' "$@" "$BASE$path")
}

speak "/api/inbox/$SPEAK_ID/speak"
[ "$STATUS" = "503" ] || fail "speak: with no daemon expected 503, got $STATUS ($(cat "$TMP/audio"))"
[ "$(jq -r .error.code <"$TMP/audio")" = "unavailable" ] ||
  fail "speak: no daemon must be code unavailable"
ok "GET /api/inbox/{id}/speak: a permitted request reaches the handler (503 unavailable, no daemon)"
api 404 GET "/api/inbox/999999/speak"
[ "$(jqb .error.code)" = "not_found" ] || fail "speak: unknown id must be not_found"
ok "speak: an unknown item is 404 not_found"

# Gate, half one: require_agent_access refuses a cross-site Origin, while the
# same item's JSON — on the plain guard — is served with that same Origin. The
# contrast is the point, so BOTH calls must carry the header.
speak "/api/inbox/$SPEAK_ID/speak" -H 'Origin: http://evil.example'
[ "$STATUS" = "403" ] || fail "speak: a foreign Origin must be 403, got $STATUS"
raw GET "/api/inbox/$SPEAK_ID" -H 'Origin: http://evil.example'
[ "$STATUS" = "200" ] ||
  fail "the item's JSON must stay on the plain guard (foreign Origin), got $STATUS"
ok "speak: a foreign Origin is 403 while the item's JSON, on the plain guard, is not"

# Gate, half two: a cross-site <img>/<audio> subresource sends NO Origin, so
# the Origin checks would wave it through — `Sec-Fetch-Site` is what refuses
# it. Absent (curl, an old browser) stays allowed; our own page is same-origin.
speak "/api/inbox/$SPEAK_ID/speak" -H 'Sec-Fetch-Site: cross-site' -H 'Sec-Fetch-Dest: audio'
[ "$STATUS" = "403" ] || fail "speak: a cross-site subresource must be 403, got $STATUS"
[ "$(jq -r .error.code <"$TMP/audio")" = "validation" ] ||
  fail "speak: the cross-site refusal must be code validation"
speak "/api/inbox/$SPEAK_ID/speak" -H 'Sec-Fetch-Site: same-origin' -H 'Sec-Fetch-Dest: audio'
[ "$STATUS" = "503" ] || fail "speak: our own page's <audio> must reach the handler, got $STATUS"
speak "/api/inbox/$SPEAK_ID/speak" -H 'Sec-Fetch-Site: none'
[ "$STATUS" = "503" ] || fail "speak: a typed-in URL must reach the handler, got $STATUS"
ok "speak: Sec-Fetch-Site closes the no-Origin subresource hole (cross-site 403, same-origin/none reach the handler)"

# =====================================================================
# 5c. GET /api/config/speech/preview — hearing a voice before saving it (824)
# =====================================================================
#
# The Settings page's test button. Same synthesis and same gates as 5b, but two
# things are its own: the spoken text is a mesa constant (nothing the caller
# sent), and the voice comes off the *query string* rather than the config file
# — which is what makes it a preview of an unsaved choice. So the assertions
# are about where each of those two values comes from.

speak "/api/config/speech/preview?voice=af_heart"
[ "$STATUS" = "503" ] || fail "preview: with no daemon expected 503, got $STATUS ($(cat "$TMP/audio"))"
[ "$(jq -r .error.code <"$TMP/audio")" = "unavailable" ] ||
  fail "preview: no daemon must be code unavailable"
ok "GET /api/config/speech/preview: a valid request reaches the handler (503 unavailable, no daemon)"

# A name that isn't a voice name is refused *before* any synthesis is attempted:
# 422 validation, not the 503 a permitted request gets.
speak "/api/config/speech/preview?voice=-o%20%2Ftmp%2Fpwned.wav"
[ "$STATUS" = "422" ] || fail "preview: a non-voice name must be 422, got $STATUS"
[ "$(jq -r .error.code <"$TMP/audio")" = "validation" ] ||
  fail "preview: the refusal must be code validation"
ok "preview: a name shaped like an option is 422 validation"

# The gate is the speak route's, both halves: a foreign Origin and a cross-site
# subresource are refused, our own page's <audio> is not.
speak "/api/config/speech/preview?voice=af_heart" -H 'Origin: http://evil.example'
[ "$STATUS" = "403" ] || fail "preview: a foreign Origin must be 403, got $STATUS"
speak "/api/config/speech/preview?voice=af_heart" \
  -H 'Sec-Fetch-Site: cross-site' -H 'Sec-Fetch-Dest: audio'
[ "$STATUS" = "403" ] || fail "preview: a cross-site subresource must be 403, got $STATUS"
speak "/api/config/speech/preview?voice=af_heart" \
  -H 'Sec-Fetch-Site: same-origin' -H 'Sec-Fetch-Dest: audio'
[ "$STATUS" = "503" ] || fail "preview: our own page's <audio> must reach the handler, got $STATUS"
ok "preview: require_agent_access + the no-Origin subresource half, exactly as speak"

kill "$SERVER_PID" 2>/dev/null || true
wait "$SERVER_PID" 2>/dev/null || true
SERVER_PID=

# =====================================================================
# 6. LAN mode: Host allowlist off, Content-Type gate still on
# =====================================================================
#
# `--lan` flips the bind address and the Host policy together — two halves of
# one opt-in posture (CLAUDE.md). What it must NOT do is relax the
# Content-Type gate, which is the cross-site form-post defense and applies in
# both modes.

LAN_PORT=17776
LAN_BASE="http://127.0.0.1:$LAN_PORT"
"$MESA" serve --lan --port "$LAN_PORT" >"$TMP/lan.log" 2>&1 &
LAN_PID=$!
for _ in $(seq 1 50); do
  curl -sf "$LAN_BASE/api/projects" >/dev/null 2>&1 && break
  sleep 0.1
done
curl -sf "$LAN_BASE/api/projects" >/dev/null ||
  fail "LAN server did not start (log: $(cat "$TMP/lan.log"))"

BASE=$LAN_BASE

raw GET "/api/projects" -H "Host: evil.example"
[ "$STATUS" = "200" ] || fail "LAN mode: a foreign Host must be allowed, got $STATUS"
ok "--lan: the Host allowlist is skipped (opt-in LAN trust)"

raw POST "/api/tasks" -H "Host: evil.example" -d "project_id=$PROJ&description=form+post"
[ "$STATUS" = "415" ] || fail "LAN mode: form-encoded POST must still be 415, got $STATUS"
[ "$(jqb .error.code)" = "validation" ] || fail "LAN mode 415: error.code"
ok "--lan: the Content-Type gate still rejects a form-encoded POST (415)"

raw POST "/api/tasks" -H "Host: evil.example" -H 'Content-Type: application/json' \
  -d "{\"project_id\":$PROJ,\"description\":\"lan create\"}"
[ "$STATUS" = "201" ] || fail "LAN mode: a JSON POST from any Host must work, got $STATUS ($BODY)"
ok "--lan: a JSON mutating request from any Host is accepted"

raw GET "/plugins/sdk.js" -H "Host: evil.example"
[ "$STATUS" = "200" ] || fail "--lan: /plugins/sdk.js from any Host: expected 200, got $STATUS"
raw POST "/api/plugins/demo/rpc" -H "Host: evil.example" -d 'x=1'
[ "$STATUS" = "415" ] || fail "--lan: plugin rpc without JSON Content-Type: expected 415, got $STATUS"
raw POST "/api/plugins/demo/rpc" -H "Host: evil.example" -H 'Content-Type: application/json' -d '{"method":"m","surface":"page"}'
[ "$STATUS" = "404" ] || fail "--lan: plugin rpc from any Host reaches the handler (404), got $STATUS"
raw GET "/api/plugins/demo/log" -H "Host: evil.example"
[ "$STATUS" = "403" ] || fail "--lan: plugin log keeps the agent gate (DNS Host 403), got $STATUS"
ok "--lan: sdk.js and rpc open to any Host, JSON gate still on, log keeps the agent gate"

# The speak route does NOT follow the Host allowlist off: it carries the
# stronger agent gate, so under --lan a DNS-name Host is still refused while
# the IP-literal Host a real LAN browser sends is served (the pairing that
# must not drift apart).
speak "/api/inbox/$SPEAK_ID/speak" -H "Host: evil.example"
[ "$STATUS" = "403" ] || fail "--lan speak: a DNS-name Host must still be 403, got $STATUS"
speak "/api/inbox/$SPEAK_ID/speak" -H "Host: 127.0.0.1:$LAN_PORT"
[ "$STATUS" = "503" ] || fail "--lan speak: an IP-literal Host must reach the handler (503 unavailable), got $STATUS"
ok "--lan: speak keeps the agent gate (DNS Host 403, IP-literal Host reaches the handler)"

# The voice preview carries the same gate for the same reason — it is the same
# synthesis, reached from the Settings page.
speak "/api/config/speech/preview?voice=af_heart" -H "Host: evil.example"
[ "$STATUS" = "403" ] || fail "--lan preview: a DNS-name Host must still be 403, got $STATUS"
speak "/api/config/speech/preview?voice=af_heart" -H "Host: 127.0.0.1:$LAN_PORT"
[ "$STATUS" = "503" ] || fail "--lan preview: an IP-literal Host must reach the handler, got $STATUS"
ok "--lan: the voice preview keeps the agent gate too"

kill "$LAN_PID" 2>/dev/null || true
wait "$LAN_PID" 2>/dev/null || true
LAN_PID=

# ---- --lan --allow-host <name> (mesa task 1294) ----
#
# The rebinding defense above refuses every DNS-name Host, which is why the
# person whose router keeps reassigning the machine's IP cannot browse by
# name. `--allow-host` widens it by *exact name* and nothing else: the name
# the person named is served, every other name is refused exactly as before.

ALLOW_PORT=17777
ALLOW_BASE="http://127.0.0.1:$ALLOW_PORT"
"$MESA" serve --lan --allow-host naru.local --port "$ALLOW_PORT" \
  >"$TMP/allow.log" 2>&1 &
LAN_PID=$!
for _ in $(seq 1 50); do
  curl -sf "$ALLOW_BASE/api/projects" >/dev/null 2>&1 && break
  sleep 0.1
done
curl -sf "$ALLOW_BASE/api/projects" >/dev/null ||
  fail "allow-host server did not start (log: $(cat "$TMP/allow.log"))"

BASE=$ALLOW_BASE

speak "/api/inbox/$SPEAK_ID/speak" -H "Host: naru.local:$ALLOW_PORT"
[ "$STATUS" = "503" ] || fail "--allow-host: the named host must reach the handler (503 unavailable), got $STATUS"
speak "/api/inbox/$SPEAK_ID/speak" -H "Host: NARU.local:$ALLOW_PORT"
[ "$STATUS" = "503" ] || fail "--allow-host: DNS is case-insensitive, got $STATUS"
speak "/api/inbox/$SPEAK_ID/speak" -H "Host: evil.example:$ALLOW_PORT"
[ "$STATUS" = "403" ] || fail "--allow-host: an unlisted name must still be 403, got $STATUS"
speak "/api/inbox/$SPEAK_ID/speak" -H "Host: evil-naru.local:$ALLOW_PORT"
[ "$STATUS" = "403" ] || fail "--allow-host: a near-miss prefix must be 403, got $STATUS"
speak "/api/inbox/$SPEAK_ID/speak" -H "Host: naru.local.evil.com:$ALLOW_PORT"
[ "$STATUS" = "403" ] || fail "--allow-host: a near-miss suffix must be 403, got $STATUS"
speak "/api/inbox/$SPEAK_ID/speak" -H "Host: naru.local:999"
[ "$STATUS" = "403" ] || fail "--allow-host: the named host on a foreign port must be 403, got $STATUS"
speak "/api/inbox/$SPEAK_ID/speak" -H "Host: 127.0.0.1:$ALLOW_PORT"
[ "$STATUS" = "503" ] || fail "--allow-host: an IP-literal Host must still reach the handler, got $STATUS"
ok "--lan --allow-host: the named host is served; every other name, near miss and foreign port is 403"

kill "$LAN_PID" 2>/dev/null || true
wait "$LAN_PID" 2>/dev/null || true
LAN_PID=

# ---- 7. The CC Dashboard moved to the bundled plugin (naru task 3025) ----
#
# A serve with a throwaway NARU_HOME starts the plugin host and, with it, the
# bundled `cc-dashboard` plugin (a separate `plugin-run cc-dashboard` process).
# The eight dashboard routes are gone from core; `usage`, `reset` and the two
# chat routes stay; the dashboard reads go through `POST /api/plugins/
# cc-dashboard/rpc`, which keeps the JSON Content-Type gate and refuses a
# method outside the plugin's allowlist.
mkdir -p "$TMP/ccproj"
cat > "$TMP/cc-usage.json" <<'JSON'
{"five_hour":{"utilization":12.5,"resets_at":"2026-06-15T06:05:30+00:00"},"seven_day":{"utilization":30.0,"resets_at":"2026-06-22T01:30:00+00:00"}}
JSON
CC_PORT=17778
CC_BASE="http://127.0.0.1:$CC_PORT"
MESA_HOME="$TMP/cc-home" MESA_CC_PROJECTS_DIR="$TMP/ccproj" MESA_CC_TOKEN=t \
  MESA_CC_USAGE_URL="file://$TMP/cc-usage.json" \
  "$MESA" serve --port "$CC_PORT" >"$TMP/ccserve.log" 2>&1 &
CC_PID=$!
for _ in $(seq 1 50); do
  curl -sf "$CC_BASE/api/projects" >/dev/null 2>&1 && break
  sleep 0.1
done
curl -sf "$CC_BASE/api/projects" >/dev/null ||
  fail "plugin-host server did not start (log: $(cat "$TMP/ccserve.log"))"
BASE=$CC_BASE
# The plugin is `running` before the first rpc.
CC_UP=""
for _ in $(seq 1 150); do
  CC_UP=$(curl -sf "$CC_BASE/api/plugins" | jq -r '[.[] | select(.id=="cc-dashboard" and .status=="running")] | length' 2>/dev/null || true)
  [ "$CC_UP" = "1" ] && break
  sleep 0.2
done
[ "$CC_UP" = "1" ] || fail "the cc-dashboard plugin did not reach running (log: $(cat "$TMP/ccserve.log"))"
ok "a serve with its own home starts the bundled cc-dashboard plugin (running)"

# The removed routes answer what an unknown /api path answers: the same status
# and error code (a 404 not_found since task 3193; its message names the path).
raw GET "/api/definitely-not-a-route"
UNK_STATUS=$STATUS
UNK_CODE=$(jq -r .error.code <<<"$BODY")
for route in /api/cc /api/cc/scorecard /api/cc/live /api/cc/sessions/s \
  /api/cc/sessions/s/graph /api/cc/sessions/s/nodes/n/text /api/cc/assignments \
  /api/projects/1/cc; do
  raw GET "$route"
  { [ "$STATUS" = "$UNK_STATUS" ] && [ "$(jq -r .error.code <<<"$BODY")" = "$UNK_CODE" ]; } ||
    fail "GET $route should be gone (answer like an unknown api path, $UNK_STATUS), got $STATUS"
done
raw PUT "/api/definitely-not-a-route" -H 'Content-Type: application/json' -d '{}'
UNK_PUT=$STATUS
raw PUT "/api/cc/assignments" -H 'Content-Type: application/json' -d '{"session_id":"s","project_id":null}'
[ "$STATUS" = "$UNK_PUT" ] || fail "PUT /api/cc/assignments should be gone (like an unknown path, $UNK_PUT), got $STATUS ($BODY)"
ok "the eight moved cc routes are gone (GET x7 and PUT /api/cc/assignments answer like an unknown /api path)"

# The kept routes still answer.
api 200 GET "/api/cc/usage"
[ "$(jqb .five_hour.utilization)" = "12.5" ] || fail "/api/cc/usage: five_hour.utilization ($BODY)"
[ "$(jqb ".seven_day.utilization | floor")" = "30" ] || fail "/api/cc/usage: seven_day.utilization ($BODY)"
api 503 GET "/api/cc/sessions/no-such-session/chat"
[ "$(jqb .error.code)" = "unavailable" ] || fail "cc chat of an unknown session: error.code ($BODY)"
api 422 GET "/api/cc/sessions/not%20a%20session/chat"
[ "$(jqb .error.code)" = "validation" ] || fail "cc chat of a malformed id: error.code ($BODY)"
api 503 GET "/api/cc/sessions/no-such-session/subagents/a/chat"
raw POST "/api/cc/reset" -d 'x=1'
[ "$STATUS" = "415" ] || fail "/api/cc/reset without JSON Content-Type: expected 415, got $STATUS"
api 200 POST "/api/cc/reset"
ok "kept cc routes: usage shape, session and subagent chat 503/422, reset 415 without JSON and 200 with"

# rpc: a round trip through the plugin.
api 200 POST "/api/plugins/cc-dashboard/rpc" '{"method":"cc.dashboard","params":{"window":"all"},"surface":"page"}'
[ "$(jqb .result.window)" = "all" ] || fail "rpc cc.dashboard: result.window ($BODY)"
[ "$(jqb .result.overview.sessions)" = "0" ] || fail "rpc cc.dashboard: result.overview.sessions ($BODY)"
api 200 POST "/api/plugins/cc-dashboard/rpc" '{"method":"cc.usage","surface":"embed"}'
[ "$(jqb .result.five_hour.utilization)" = "12.5" ] || fail "rpc cc.usage: result ($BODY)"
ok "rpc: cc.dashboard and cc.usage round-trip through the running plugin"

# A core method the plugin's allowlist does not carry never reaches core.
api 400 POST "/api/plugins/cc-dashboard/rpc" '{"method":"tasks.list","params":{},"surface":"page"}'
[ "$(jqb .error.code)" = "usage" ] || fail "rpc tasks.list: error.code ($BODY)"
# Errors of the relayed methods keep their codes.
api 404 POST "/api/plugins/cc-dashboard/rpc" '{"method":"cc.session","params":{"id":"nope"},"surface":"page"}'
[ "$(jqb .error.code)" = "not_found" ] || fail "rpc cc.session unknown: error.code ($BODY)"
ok "rpc: a method outside the plugin's allowlist is refused with usage, a relayed not_found keeps its code"

# The rpc route keeps the Content-Type gate.
raw POST "/api/plugins/cc-dashboard/rpc" -d '{"method":"cc.dashboard","params":{},"surface":"page"}'
[ "$STATUS" = "415" ] || fail "rpc without a JSON Content-Type: expected 415, got $STATUS"
raw POST "/api/plugins/cc-dashboard/rpc" -H 'Content-Type: text/plain' -d '{"method":"cc.dashboard","params":{},"surface":"page"}'
[ "$STATUS" = "415" ] || fail "rpc with a text/plain Content-Type: expected 415, got $STATUS"
ok "rpc: the JSON Content-Type gate holds"

kill "$CC_PID" 2>/dev/null || true
wait "$CC_PID" 2>/dev/null || true
CC_PID=

echo "all $CHECKS checks passed"
