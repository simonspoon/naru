#!/usr/bin/env bash
# Milestone 3 gate: exercises the mesa CLI JSON contract end to end —
# create -> list(filtered) -> update -> block -> cycle-rejection -> unblock
# -> delete -> backup — against a throwaway MESA_DB. Asserts JSON fields
# (including error.code and the always-present `blocked`) and exit codes 0/1/2.
set -euo pipefail
# Drop inherited NARU_* vars: Naru reads them before MESA_*, so one would escape this script's isolation.
unset $(env | sed -n 's/^\(NARU_[A-Za-z0-9_]*\)=.*/\1/p')
unset CLAUDE_CODE_SESSION_ID

cd "$(dirname "$0")/.."
command -v jq >/dev/null || { echo "jq is required" >&2; exit 1; }
command -v sqlite3 >/dev/null || { echo "sqlite3 is required" >&2; exit 1; }

cargo build --quiet
MESA=target/debug/mesa

TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT
export MESA_DB="$TMP/mesa.db"

CHECKS=0
fail() { echo "FAIL: $*" >&2; exit 1; }
ok() { CHECKS=$((CHECKS + 1)); echo "ok: $*"; }

# run <expected-exit> <cmd...> — captures STDOUT, STDERR, CODE.
run() {
  local expected=$1; shift
  set +e
  STDOUT=$("$@" 2>"$TMP/stderr")
  CODE=$?
  set -e
  STDERR=$(cat "$TMP/stderr")
  [ "$CODE" -eq "$expected" ] ||
    fail "expected exit $expected, got $CODE: $* (stderr: $STDERR)"
}

jqs() { jq -r "$1" <<<"$STDOUT"; } # query last stdout
jqe() { jq -r "$1" <<<"$STDERR"; } # query last stderr

# ---- create ----
run 0 "$MESA" project create "Website" --description "marketing site" --no-git
[ "$(jqs .name)" = "Website" ] || fail "project create: name"
[ "$(jqs .description)" = "marketing site" ] || fail "project create: description"
P=$(jqs .id)
ok "project create returns full object, exit 0"

# positional form: project create <NAME> ≡ --name, like every other create
run 0 "$MESA" project create --name "Flag form" --no-git
[ "$(jqs .name)" = "Flag form" ] || fail "project create --name: name"
run 0 "$MESA" project delete "$(jqs .id)"
run 2 "$MESA" project create "A" --name "B" --no-git
[ "$(jqe .error.code)" = "usage" ] || fail "positional+flag name: code=usage"
run 2 "$MESA" project create --no-git
[ "$(jqe .error.code)" = "usage" ] || fail "missing name: code=usage"
ok "project create: positional/flag name forms; both or neither is usage"

run 0 "$MESA" project create "Other" --no-git
P2=$(jqs .id)

# ---- project show/get take an id or a name (task 3247) ----
run 0 "$MESA" project show "$P"
SHOW_BY_ID=$STDOUT
run 0 "$MESA" project show "Website"
[ "$STDOUT" = "$SHOW_BY_ID" ] || fail "project show <name> must print the same project as <id>"
run 0 "$MESA" project show "wEBSITE"
[ "$STDOUT" = "$SHOW_BY_ID" ] || fail "project show <name>: name match is case-insensitive"
run 0 "$MESA" project get "website"
[ "$STDOUT" = "$SHOW_BY_ID" ] || fail "project get <name> must print the same project as <id>"
run 1 "$MESA" project show "no-such-name"
[ "$(jqe .error.code)" = "not_found" ] || fail "project show unknown name: code=not_found"
run 2 "$MESA" project delete "Website"
[ "$(jqe .error.code)" = "usage" ] || fail "project delete stays id-only: a name is usage"
ok "project show/get resolve a name (case-insensitive); unknown is not_found; delete stays id-only"

# ---- sort_order: the field the sidebar's drag-reorder writes (task 666) ----
# Creation order first, then the head-insert value a drag computes. jq does the
# arithmetic: `sort_order` is a REAL, so it serializes as `1.0` and bash's
# integer-only $(( )) cannot touch it.
run 0 "$MESA" project list
[ "$(jqs 'map(select(.id == '"$P"' or .id == '"$P2"')) | map(.id) | join(",")')" = "$P,$P2" ] ||
  fail "project list: new projects must list in creation order"
run 0 "$MESA" project show "$P"
P_ORDER=$(jqs .sort_order)
[ "$P_ORDER" != "null" ] || fail "project show: sort_order must be present"
P_ORDER_UP=$(jq -n --argjson f "$P_ORDER" '$f - 1')
run 0 "$MESA" project update "$P2" --sort-order "$P_ORDER_UP"
[ "$(jqs ".sort_order == $P_ORDER_UP")" = "true" ] || fail "project update --sort-order: value"
run 0 "$MESA" project list
[ "$(jqs 'map(select(.id == '"$P"' or .id == '"$P2"')) | map(.id) | join(",")')" = "$P2,$P" ] ||
  fail "project list must reflect the new sort_order"
run 0 "$MESA" project show "$P"
[ "$(jqs ".sort_order == $P_ORDER")" = "true" ] ||
  fail "updating one project's sort_order must not rewrite another's"
# A non-numeric value is a usage error, not a silent no-op.
run 2 "$MESA" project update "$P2" --sort-order not-a-number
# Put it back so the rest of the gate sees creation order.
run 0 "$MESA" project update "$P2" --sort-order "$(jq -n --argjson f "$P_ORDER" '$f + 1')"
ok "project sort_order: listed order, one-row update, non-numeric is usage"

# ---- previous_paths: the folders a project used to live in (task 1262) ----
# The CC dashboard matches a session's cwd against the current local_path AND
# these, so a moved folder does not silently drop its own history. Moving
# local_path appends the old folder by itself; `project path add|remove` is
# the by-hand half, CLI-only.
mkdir -p "$TMP/old-home" "$TMP/new-home"
run 0 "$MESA" project update "$P2" --path "$TMP/old-home"
OLD_HOME=$(jqs .local_path)
[ "$(jqs '.previous_paths | length')" = "0" ] ||
  fail "project update --path: the first path is not a previous one"
run 0 "$MESA" project update "$P2" --path "$TMP/new-home"
NEW_HOME=$(jqs .local_path)
[ "$(jqs '.previous_paths | join(",")')" = "$OLD_HOME" ] ||
  fail "project update --path: moving must remember the folder it left"
# Adding the current local_path is validation; adding a path it already holds
# is a no-op; removing one it does not hold is not_found.
run 1 "$MESA" project path add "$P2" "$NEW_HOME"
[ "$(jqe .error.code)" = "validation" ] || fail "path add current local_path: error.code"
run 1 "$MESA" project path remove "$P2" "$TMP/never-here"
[ "$(jqe .error.code)" = "not_found" ] || fail "path remove unknown path: error.code"
run 0 "$MESA" project path add "$P2" "$TMP/long-gone"
[ "$(jqs '.previous_paths | join(",")')" = "$OLD_HOME,$TMP/long-gone" ] ||
  fail "project path add: appends oldest-first, verbatim (no canonicalization)"
run 0 "$MESA" project path add "$P2" "$TMP/long-gone"
[ "$(jqs '.previous_paths | length')" = "2" ] || fail "project path add: must be idempotent"
# --quiet keeps previous_paths (bounded, and the field this call just wrote)
# and drops only the description.
run 0 "$MESA" project path remove "$P2" "$TMP/long-gone" --quiet
[ "$(jqs '.previous_paths | join(",")')" = "$OLD_HOME" ] ||
  fail "project path remove --quiet: previous_paths must survive"
[ "$(jqs 'has("description")')" = "false" ] || fail "project path remove --quiet: description"
# Moving back takes the folder out of the set again.
run 0 "$MESA" project update "$P2" --path "$TMP/old-home"
[ "$(jqs '.previous_paths | join(",")')" = "$NEW_HOME" ] ||
  fail "project update --path: moving back must drop that folder from the set"
run 0 "$MESA" project path remove "$P2" "$NEW_HOME"
run 0 "$MESA" project update "$P2" --path ""
ok "project previous_paths: auto-append on move, add/remove by hand, error shapes"

run 0 "$MESA" task create --project "$P" --description "Design layout" --priority high --tags design,web
T1=$(jqs .id)
[ "$(jqs .blocked)" = "false" ] || fail "task create: blocked must be present and false"
[ "$(jqs .status)" = "todo" ] || fail "task create: default status"
[ "$(jqs .priority)" = "high" ] || fail "task create: priority"
[ "$(jqs '.tags == ["design","web"]')" = "true" ] || fail "task create: tags"
ok "task create returns full object with blocked present"

run 0 "$MESA" task create --project "$P" --description "Write copy" --tag draft
[ "$(jqs '.tags == ["draft"]')" = "true" ] || fail "task create --tag is an alias for --tags"
T2=$(jqs .id)
run 0 "$MESA" task create --project "$P" --description "Ship it"
T3=$(jqs .id)
run 0 "$MESA" task create --project "$P" --description "Ship subtask" --parent "$T3"
T4=$(jqs .id)
[ "$(jqs .parent_id)" = "$T3" ] || fail "task create: parent_id"
run 0 "$MESA" task create --project "$P2" --description "Unrelated"
T5=$(jqs .id)
ok "task create: subtask and second project"

# positional form: task create <PROJECT> <DESCRIPTION> ≡ --project/--description
run 0 "$MESA" task create "$P" "Positional form" --priority low
[ "$(jqs .description)" = "Positional form" ] || fail "task create positional: description"
[ "$(jqs .name)" = "Positional form" ] || fail "task create positional: derived name"
[ "$(jqs .project_id)" = "$P" ] || fail "task create positional: project_id"
run 0 "$MESA" task delete "$(jqs .id)"
run 0 "$MESA" task create "$P" --description "Mixed form"
[ "$(jqs .description)" = "Mixed form" ] || fail "task create mixed: description"
run 0 "$MESA" task delete "$(jqs .id)"
# a positional beside --description is the name, the flag its body (task 1513)
run 0 "$MESA" task create "$P" "twice" --description "conflict"
[ "$(jqs .name)" = "twice" ] || fail "positional+flag description: name"
run 0 "$MESA" task delete "$(jqs .id)"
run 2 "$MESA" task create "$P" --description "a" --description-file -
[ "$(jqe .error.code)" = "usage" ] || fail "--description + --description-file: code=usage"
run 2 "$MESA" task create "$P"
[ "$(jqe .error.code)" = "usage" ] || fail "missing description: code=usage"
# the third form: a body from a file (or stdin) satisfies the same requirement
run 0 bash -c "printf 'From a file\n\nwith a body' | $MESA task create '$P' --description-file -"
[ "$(jqs .name)" = "From a file" ] || fail "task create --description-file: derived name"
run 0 "$MESA" task delete "$(jqs .id)"
run 0 bash -c "printf 'the body' | $MESA task create '$P' 'named' --description-file -"
[ "$(jqs .name)" = "named" ] || fail "positional+--description-file: name"
run 0 "$MESA" task delete "$(jqs .id)"
ok "task create: positional/flag/file forms; name+body accepted, two bodies are usage"

# the no-acceptance warning (task 3189): missing or blank acceptance warns on
# stderr naming the new task; stdout stays the created task JSON, exit 0.
for ACC_CASE in missing blank; do
  if [ "$ACC_CASE" = missing ]; then
    run 0 "$MESA" task create "$P" "No acceptance"
  else
    run 0 "$MESA" task create "$P" "No acceptance" --acceptance "   "
  fi
  TW=$(jqs .id)
  [ "$(jqs .description)" = "No acceptance" ] || fail "task create ($ACC_CASE acceptance): stdout is the task JSON"
  [[ "$STDERR" == *"warning: task $TW has no acceptance;"* ]] ||
    fail "task create ($ACC_CASE acceptance): stderr must warn naming task $TW (got: $STDERR)"
  run 0 "$MESA" task delete "$TW"
done
run 0 "$MESA" task create "$P" "With acceptance" --acceptance "- check"
TW=$(jqs .id)
[ "$(jqs .description)" = "With acceptance" ] || fail "task create (acceptance): stdout is the task JSON"
[ "$(jqs .acceptance)" = "- check" ] || fail "task create (acceptance): acceptance stored"
[ -z "$STDERR" ] || fail "task create (acceptance): stderr must be empty (got: $STDERR)"
run 0 "$MESA" task delete "$TW"
ok "task create: missing/blank acceptance warns on stderr, filled is silent"

# the derived name: first line only, cut to 50 chars with an ellipsis marking
# the cut. Never stored — it always follows the body it was cut from.
LONGLINE=$(printf 'y%.0s' $(seq 1 60))
run 0 "$MESA" task create "$P" "$LONGLINE"
TLONG=$(jqs .id)
[ "$(jqs .name)" = "$(printf 'y%.0s' $(seq 1 50))…" ] || fail "task create: name cut at 50 chars"
[ "$(jqs .description)" = "$LONGLINE" ] || fail "task create: description kept in full"
run 0 "$MESA" task update "$TLONG" --description "renamed by the body"
[ "$(jqs .name)" = "renamed by the body" ] || fail "task update: name follows the description"
run 0 "$MESA" task update "$TLONG" --append --description "a later note"
[ "$(jqs .name)" = "renamed by the body" ] || fail "append must not move the name"
run 1 "$MESA" task update "$TLONG" --description ""
[ "$(jqe .error.code)" = "validation" ] || fail "empty description: code=validation"
run 0 "$MESA" task delete "$TLONG"
ok "task name: first line cut to 50 chars, derived on read, never emptiable"

# not_found: unknown project id (the shared resolver, task 3192)
run 1 "$MESA" task create --project 9999 --description "orphan"
[ "$(jqe .error.code)" = "not_found" ] || fail "unknown project: error.code"
jqe .error.message | grep -q 9999 || fail "unknown project: message names the id"
ok "create with unknown project: exit 1, code=not_found"

# ---- list (filtered) ----
run 0 "$MESA" task list --project "$P"
[ "$(jqs type)" = "array" ] || fail "list: must be a bare array"
[ "$(jqs length)" = "4" ] || fail "list --project: expected 4 tasks"
[ "$(jqs 'all(.[]; has("blocked"))')" = "true" ] || fail "list: blocked always present"
[ "$(jqs 'any(.[]; has("description"))')" = "false" ] || fail "list: compact objects must omit description"
ok "task list --project: bare array, compact, blocked present"

run 0 "$MESA" task list --project "$P" --tag design
[ "$(jqs length)" = "1" ] || fail "list --tag: expected 1"
[ "$(jqs '.[0].id')" = "$T1" ] || fail "list --tag: wrong task"
ok "task list --tag filter"

run 0 "$MESA" task list --project "$P" --tags design
[ "$(jqs length)" = "1" ] || fail "list --tags alias: expected 1"
[ "$(jqs '.[0].id')" = "$T1" ] || fail "list --tags alias: wrong task"
ok "task list --tags is an alias for --tag"

run 0 "$MESA" task list --project "$P" --limit 2
[ "$(jqs length)" = "2" ] || fail "list --limit 2: expected 2"
LIM_EXPECT=$("$MESA" task list --project "$P" | jq -c '[.[].id] | sort | .[-2:]')
[ "$(jq -c '[.[].id] | sort' <<<"$STDOUT")" = "$LIM_EXPECT" ] || fail "list --limit: must keep the highest ids"
run 2 "$MESA" task list --limit 0
[ "$(jqe .error.code)" = "usage" ] || fail "list --limit 0: usage error"
ok "task list --limit: newest N by id, 0 is a usage error"

run 0 "$MESA" task search DESIGN LAYOUT --project "$P"
[ "$(jqs type)" = "array" ] || fail "search: must be a bare array"
[ "$(jqs length)" = "1" ] || fail "search: expected 1 match for DESIGN LAYOUT"
[ "$(jqs '.[0].id')" = "$T1" ] || fail "search: wrong task"
[ "$(jqs 'any(.[]; has("description"))')" = "false" ] || fail "search: compact objects must omit description"
run 0 "$MESA" task search design nonexistentword --project "$P"
[ "$(jqs length)" = "0" ] || fail "search: every word must match"
run 0 "$MESA" task search design --project "$P" --status done
[ "$(jqs length)" = "0" ] || fail "search --status: expected 0 done"
run 0 "$MESA" task search '%' --project "$P"
[ "$(jqs length)" = "0" ] || fail "search: % must be literal"
ok "task search: AND words, case-insensitive, --status/--project, literal %"

[ "$("$MESA" task search ship --project "$P" | jq length)" -ge 2 ] || fail "search ship: fixture needs 2+ hits"
run 0 "$MESA" task search ship --project "$P" --limit 1
[ "$(jqs length)" = "1" ] || fail "search --limit 1: expected 1"
SRCH_MAX=$("$MESA" task search ship --project "$P" | jq '[.[].id] | max')
[ "$(jqs '.[0].id')" = "$SRCH_MAX" ] || fail "search --limit: must keep the highest id"
run 2 "$MESA" task search design --limit 0
[ "$(jqe .error.code)" = "usage" ] || fail "search --limit 0: usage error"
ok "task search --limit: newest N by id, 0 is a usage error"

run 0 "$MESA" task create "$P" "commaword one" --status todo --acceptance "- x"
TC1=$(jqs .id)
run 0 "$MESA" task create "$P" "commaword two" --status in_progress --acceptance "- x"
TC2=$(jqs .id)
run 0 "$MESA" task search commaword --project "$P" --status todo --status in_progress
SRCH_REPEATED=$STDOUT
[ "$(jqs length)" = "2" ] || fail "search repeated --status: expected 2"
run 0 "$MESA" task search commaword --project "$P" --status todo,in_progress
[ "$STDOUT" = "$SRCH_REPEATED" ] || fail "search --status comma form: must equal the repeated form"
run 2 "$MESA" task search commaword --status todo,bogus
[ "$(jqe .error.code)" = "usage" ] || fail "search --status todo,bogus: usage error"
run 0 "$MESA" task delete "$TC1"
run 0 "$MESA" task delete "$TC2"
ok "task search --status: comma form equals repeated, unknown value is a usage error"

run 0 "$MESA" task create "$P" "allword open" --status todo --acceptance "- x"
TA1=$(jqs .id)
run 0 "$MESA" task create "$P" "allword finished" --status done --acceptance "- x"
TA2=$(jqs .id)
run 0 "$MESA" task search allword --project "$P"
SRCH_PLAIN=$STDOUT
[ "$(jqs length)" = "2" ] || fail "search: every status by default, done included"
run 0 "$MESA" task search allword --project "$P" --all
[ "$STDOUT" = "$SRCH_PLAIN" ] || fail "search --all: must equal the search without it"
run 0 "$MESA" task search allword --project "$P" --status done
SRCH_DONE=$STDOUT
[ "$(jqs length)" = "1" ] || fail "search --status done: expected 1"
run 0 "$MESA" task search allword --project "$P" --all --status done
[ "$STDOUT" = "$SRCH_DONE" ] || fail "search --all --status done: must equal --status done"
run 0 "$MESA" task delete "$TA1"
run 0 "$MESA" task delete "$TA2"
ok "task search --all: accepted and ignored, --status still filters"

for blank in "" "   "; do
  run 2 "$MESA" task search "$blank"
  [ "$(jqe .error.code)" = "usage" ] || fail "search '$blank': usage error"
  [ -z "$STDOUT" ] || fail "search '$blank': stdout must be empty"
done
run 2 "$MESA" task search "" design
[ "$(jqe .error.code)" = "usage" ] || fail "search '' design: usage error"
[ -z "$STDOUT" ] || fail "search '' design: stdout must be empty"
ok "task search: a blank word is a usage error"

run 0 "$MESA" task list --parent "$T3"
[ "$(jqs length)" = "1" ] || fail "list --parent: expected 1"
[ "$(jqs '.[0].parent_id')" = "$T3" ] || fail "list --parent: wrong task"
ok "task list --parent filter"

run 0 "$MESA" task list --parent "$T1"
[ "$(jqs length)" = "0" ] || fail "list --parent childless: expected []"
run 1 "$MESA" task list --parent 999999
[ "$(jqe .error.code)" = "not_found" ] || fail "list --parent missing: error.code"
jqe .error.message | grep -q "not found" || fail "list --parent missing: message"
ok "task list --parent: childless is [], missing parent is not_found"

run 1 "$MESA" task list --project 99999999
[ "$(jqe .error.code)" = "not_found" ] || fail "list --project missing: error.code"
jqe .error.message | grep -q "project 99999999 not found" || fail "list --project missing: message"
run 1 "$MESA" task next --project 99999999
[ "$(jqe .error.code)" = "not_found" ] || fail "next --project missing: error.code"
jqe .error.message | grep -q "project 99999999 not found" || fail "next --project missing: message"
ok "task list/next --project <missing numeric id> is not_found"

run 0 "$MESA" task list --status todo
[ "$(jqs length)" = "5" ] || fail "list --status todo: expected 5"
ok "task list --status filter"

# ---- update ----
run 0 "$MESA" task update "$T2" --status in_progress --description "Rewrite copy" --tags copy
[ "$(jqs .status)" = "in_progress" ] || fail "update: status"
[ "$(jqs .description)" = "Rewrite copy" ] || fail "update: --description must replace the body"
[ "$(jqs .name)" = "Rewrite copy" ] || fail "update: name follows the new body"
[ "$(jqs '.tags == ["copy"]')" = "true" ] || fail "update: --tags must replace the full set"
[ "$(jqs .blocked)" = "false" ] || fail "update: blocked present"
ok "task update: full object, description replaced, tags replaced"

# --tag is an alias for --tags on update (and --tags for --tag on list, above)
run 0 "$MESA" task update "$T2" --tag copy,urgent
[ "$(jqs '.tags == ["copy","urgent"]')" = "true" ] || fail "update --tag alias: tag set"
run 0 "$MESA" task update "$T2" --tags copy
[ "$(jqs '.tags == ["copy"]')" = "true" ] || fail "update: restore tags"
ok "task update --tag is an alias for --tags"

run 0 "$MESA" task list --project "$P" --status in_progress
[ "$(jqs length)" = "1" ] && [ "$(jqs '.[0].id')" = "$T2" ] || fail "list --status after update"
ok "task list --status reflects update"

# poka-yoke: update with no fields is a usage error
run 2 "$MESA" task update "$T1"
[ "$(jqe .error.code)" = "usage" ] || fail "empty update: error.code"
ok "task update with no fields: exit 2, code=usage"

# ---- claim / release (task 563) ----
run 0 "$MESA" task show "$T2"
[ "$(jqs .owner)" = "null" ] || fail "claim: a fresh task must be unowned"
[ "$(jqs .claimed_at)" = "null" ] || fail "claim: a fresh task has no claimed_at"
ok "task show: owner/claimed_at present and null when unclaimed"

run 0 "$MESA" task claim "$T2" --owner sess-a
[ "$(jqs .status)" = "in_progress" ] || fail "claim: moves the task to in_progress"
[ "$(jqs .owner)" = "sess-a" ] || fail "claim: records the owner"
[ "$(jqs .claimed_at)" != "null" ] || fail "claim: must stamp claimed_at"
ok "task claim: in_progress + owner + claimed_at"

# the guard against two agents in one repo
run 1 "$MESA" task claim "$T2" --owner sess-b
[ "$(jqe .error.code)" = "conflict" ] || fail "claim by another owner: error.code"
ok "task claim held by another owner: exit 1, code=conflict"

# same owner = renewal, not conflict
run 0 "$MESA" task claim "$T2" --owner sess-a
[ "$(jqs .owner)" = "sess-a" ] || fail "claim: re-claiming with the same owner renews"
ok "task claim by the same owner: renews the lease"

run 0 "$MESA" task claim "$T2" --owner sess-b --force
[ "$(jqs .owner)" = "sess-b" ] || fail "claim --force: breaks the stale claim"
ok "task claim --force: breaks another owner's claim"

# claims travel in `list` too, so a project can be scanned in one call
run 0 "$MESA" task list --project "$P"
[ "$(jqs "any(.[]; .id == $T2 and .owner == \"sess-b\")")" = "true" ] ||
  fail "list: owner must be carried on compact objects"
[ "$(jqs 'all(.[]; has("claimed_at"))')" = "true" ] || fail "list: claimed_at always present"
ok "task list: owner/claimed_at on compact objects"

run 0 "$MESA" task release "$T2"
[ "$(jqs .owner)" = "null" ] || fail "release: clears owner"
[ "$(jqs .claimed_at)" = "null" ] || fail "release: clears claimed_at"
[ "$(jqs .status)" = "in_progress" ] || fail "release: leaves status untouched"
ok "task release: clears the claim, status untouched"

run 0 "$MESA" task release "$T2"
[ "$(jqs .owner)" = "null" ] || fail "release: idempotent"
ok "task release on an unclaimed task: idempotent"

# leaving in_progress drops the claim rather than leaving a done task owned
run 0 "$MESA" task claim "$T2" --owner sess-a
# a close needs an artifact (task 2401): no local_path, no --artifact = refused
run 1 "$MESA" task update "$T2" --status done
[ "$(jqe .error.code)" = "validation" ] || fail "done without an artifact: error.code"
run 0 "$MESA" task update "$T2" --status done --no-artifact gate
[ "$(jqs .owner)" = "null" ] || fail "done: claim must be dropped"
[ "$(jqs .claimed_at)" = "null" ] || fail "done: claimed_at must be dropped"
run 0 "$MESA" task show "$T2"
[ "$(jqs '.notes[-1].body')" = "Closed with no artifact: gate" ] || fail "done --no-artifact: reason noted"
ok "leaving in_progress drops the claim"

# ---- stale claims (task 1017): a read-side filter, never a release ----
# Self-contained: its own project, dropped at the end, so the delete/backup
# assertions below (which assume only P and P2 exist) stay valid.
run 0 "$MESA" project create "Stale" --no-git
PS=$(jqs .id)
run 0 "$MESA" task create "$PS" "abandoned run"
TS_OLD=$(jqs .id)
run 0 "$MESA" task create "$PS" "live run"
TS_NEW=$(jqs .id)
# Shelved, so nothing in this project is ever actionable and `task next`
# answers with the counts.
run 0 "$MESA" task create "$PS" "never claimed" --status backlog
TS_FREE=$(jqs .id)
run 0 "$MESA" task claim "$TS_OLD" --owner sess-gone
run 0 "$MESA" task claim "$TS_NEW" --owner sess-live

# `claimed_at` only ever moves forward through mesa, so the age is faked in
# the db directly — test setup, not a supported write path.
sqlite3 "$MESA_DB" \
  "UPDATE tasks SET claimed_at = datetime('now', '-90 minutes') WHERE id = $TS_OLD;"

run 0 "$MESA" task list "$PS" --stale-claim-minutes 30
[ "$(jqs "any(.[]; .id == $TS_OLD)")" = "true" ] ||
  fail "--stale-claim-minutes: a 90-minute-old claim must be listed"
[ "$(jqs "any(.[]; .id == $TS_NEW)")" = "false" ] ||
  fail "--stale-claim-minutes: a claim taken now must not be listed"
[ "$(jqs "any(.[]; .id == $TS_FREE)")" = "false" ] ||
  fail "--stale-claim-minutes: an unclaimed task must never be listed"
[ "$(jqs 'all(.[]; .claimed_at != null)')" = "true" ] ||
  fail "--stale-claim-minutes: every listed task must carry a claim"
ok "task list --stale-claim-minutes: the aged claim only"

# 0 is legal and means "every claimed task" — no validation on it.
run 0 "$MESA" task list "$PS" --stale-claim-minutes 0
[ "$(jqs length)" = "2" ] || fail "--stale-claim-minutes 0: both claimed tasks"
[ "$(jqs "any(.[]; .id == $TS_FREE)")" = "false" ] ||
  fail "--stale-claim-minutes 0: an unclaimed task is still never listed"
ok "task list --stale-claim-minutes 0: every claimed task, unclaimed still excluded"

# ANDs with the existing filters rather than replacing them.
run 0 "$MESA" task list "$PS" --status backlog --stale-claim-minutes 0
[ "$(jqs length)" = "0" ] || fail "--stale-claim-minutes: must AND with --status"
ok "task list --stale-claim-minutes: ANDs with --status"

# The flag changes stdout only when it is passed: with the stale claim sitting
# right there, an unflagged `task list` is unchanged and still shows all three
# (all open, so the open-only default hides none).
BEFORE=$("$MESA" task list "$PS")
[ "$BEFORE" = "$("$MESA" task list "$PS")" ] || fail "task list: default output is not stable"
[ "$(jq length <<<"$BEFORE")" = "3" ] || fail "task list with no flag: must list every task"
[ "$BEFORE" != "$("$MESA" task list "$PS" --stale-claim-minutes 30)" ] ||
  fail "task list: the flag must actually narrow the result"
ok "task list with no flag: unchanged; the flag narrows only when passed"

# `task next` reports the wedge on the queue-watcher's own path.
run 0 "$MESA" task next "$PS"
[ "$(jqs .next)" = "null" ] || fail "task next: nothing should be actionable here"
[ "$(jqs .in_progress)" = "2" ] || fail "task next: in_progress count"
[ "$(jqs .stale_claims)" = "1" ] || fail "task next: stale_claims must count the aged claim"
ok "task next: stale_claims counts the abandoned hold"

# A read never releases: releasing stays an explicit, separate act.
run 0 "$MESA" task show "$TS_OLD"
[ "$(jqs .owner)" = "sess-gone" ] || fail "stale filter: a read must not release the claim"
run 0 "$MESA" task release "$TS_OLD"
[ "$(jqs .owner)" = "null" ] || fail "release: clears the stale claim"
run 0 "$MESA" task next "$PS"
[ "$(jqs .stale_claims)" = "0" ] || fail "task next: releasing clears stale_claims"
ok "stale claims: a read never releases; task release does"

run 0 "$MESA" project delete "$PS"

# restore T2 to the state this section found it in (in_progress, unclaimed),
# so the assertions further down are unaffected by this block
run 0 "$MESA" task update "$T2" --status in_progress

run 1 "$MESA" task claim 999999 --owner sess-a
[ "$(jqe .error.code)" = "not_found" ] || fail "claim missing task: error.code"
ok "task claim on a missing task: exit 1, code=not_found"

run 2 "$MESA" task claim "$T2"
[ "$(jqe .error.code)" = "usage" ] || fail "claim without --owner: error.code"
ok "task claim without --owner: exit 2, code=usage"

# ---- block ----
run 0 "$MESA" task block "$T3" --by "$T1"
[ "$(jqs .blocked)" = "true" ] || fail "block: blocked must be true"
[ "$(jqs .id)" = "$T3" ] || fail "block: returns the blocked task"
ok "task block: full object with blocked=true"

run 0 "$MESA" task block "$T3" --by "$T1"
[ "$(jqs .blocked)" = "true" ] || fail "block: idempotent re-add"
ok "task block: re-adding an existing edge is idempotent"

# the old --on spelling is gone: it is now a usage error
run 2 "$MESA" task block "$T3" --on "$T1"
[ "$(jqe .error.code)" = "usage" ] || fail "block --on: error.code"
ok "task block --on (removed spelling): exit 2, code=usage"

run 0 "$MESA" task list --project "$P" --unblocked
[ "$(jqs "any(.[]; .id == $T3)")" = "false" ] || fail "--unblocked: blocked task must be excluded"
[ "$(jqs "any(.[]; .id == $T1)")" = "true" ] || fail "--unblocked: unblocked task must be included"
ok "task list --unblocked filter"

# ---- deps ----
# T3 is blocked by T1 at this point; the edge is inspectable from both ends.
run 0 "$MESA" task deps "$T3"
[ "$(jqs .id)" = "$T3" ] || fail "deps: echoes the task id"
[ "$(jqs .blocked)" = "true" ] || fail "deps: blocked mirrors task show"
[ "$(jqs '.blocked_by | length')" = "1" ] || fail "deps: one blocker"
[ "$(jqs '.blocked_by[0].id')" = "$T1" ] || fail "deps: names the blocker"
[ "$(jqs '.blocked_by[0] | has("description")')" = "false" ] || fail "deps: compact objects"
[ "$(jqs '.blocks | length')" = "0" ] || fail "deps: T3 blocks nothing"
ok "task deps: blocked_by names the blocker, compact shape"

# ...and the reverse direction from the blocker's side
run 0 "$MESA" task deps "$T1"
[ "$(jqs '.blocks[0].id')" = "$T3" ] || fail "deps: reverse edge"
[ "$(jqs '.blocked_by | length')" = "0" ] || fail "deps: T1 has no blockers"
ok "task deps: blocks lists the reverse edge"

run 1 "$MESA" task deps 999999
[ "$(jqe .error.code)" = "not_found" ] || fail "deps missing task: error.code"
ok "task deps on a missing task: exit 1, code=not_found"

# ---- cycle rejection ----
run 1 "$MESA" task block "$T1" --by "$T3"
[ "$(jqe .error.code)" = "cycle" ] || fail "cycle: error.code"
jqe .error.message | grep -q "task $T1" || fail "cycle: message names task $T1"
jqe .error.message | grep -q "task $T3" || fail "cycle: message names task $T3"
[ -z "$STDOUT" ] || fail "cycle: nothing on stdout"
ok "cycle rejection: exit 1, code=cycle, names the edge"

run 1 "$MESA" task block "$T1" --by "$T1"
[ "$(jqe .error.code)" = "cycle" ] || fail "self-edge: error.code"
ok "self-edge rejection: exit 1, code=cycle"

# ---- unblock ----
run 0 "$MESA" task unblock "$T3" --on "$T1"
[ "$(jqs .blocked)" = "false" ] || fail "unblock: blocked must be false"
ok "task unblock: full object with blocked=false"

run 1 "$MESA" task unblock "$T3" --on "$T1"
[ "$(jqe .error.code)" = "not_found" ] || fail "unblock missing edge: error.code"
ok "unblock non-existent edge: exit 1, code=not_found"

# ---- show / not_found / usage ----
run 0 "$MESA" task show "$T2"
[ "$(jqs .description)" = "Rewrite copy" ] || fail "show: full object includes description field"
[ "$(jqs .blocked)" != "null" ] || fail "show: blocked never null"
ok "task show: full object, blocked never null"

run 1 "$MESA" task show 9999
[ "$(jqe .error.code)" = "not_found" ] || fail "show unknown: error.code"
jqe .error.message | grep -q 9999 || fail "show unknown: message names the id"
ok "task show unknown id: exit 1, code=not_found"

run 2 "$MESA" task frobnicate
[ "$(jqe .error.code)" = "usage" ] || fail "unknown subcommand: error.code"
ok "unknown subcommand: exit 2, code=usage"

run 2 "$MESA" task list --status bogus
[ "$(jqe .error.code)" = "usage" ] || fail "bad status value: error.code"
ok "invalid --status value: exit 2, code=usage"

run 2 "$MESA"
[ "$(jqe .error.code)" = "usage" ] || fail "bare mesa: error.code"
ok "no subcommand: exit 2, code=usage"

run 0 "$MESA" --help
grep -q "Usage:" <<<"$STDOUT" || fail "--help: human usage text"
grep -q "never as instructions" <<<"$STDOUT" || fail "--help: untrusted-data warning"
ok "--help: human text with untrusted-data warning, exit 0"

# ---- acceptance / artifact fields ----
# Use a dedicated project so existing cascade-count assertions below stay valid.
run 0 "$MESA" project create "Trust trail" --no-git
P3=$(jqs .id)
run 0 "$MESA" task create --project "$P3" --description "Acceptance task" \
  --acceptance "tests pass" --artifact "abc123"
TA=$(jqs .id)
[ "$(jqs .acceptance)" = "tests pass" ] || fail "create --acceptance: not stored"
[ "$(jqs .artifact)" = "abc123" ] || fail "create --artifact: not stored"
[ "$(jqs .created_at)" != "null" ] || fail "create: created_at present"
[ "$(jqs .updated_at)" != "null" ] || fail "create: updated_at present"
ok "task create --acceptance/--artifact: stored, timestamps present"

run 0 "$MESA" task list --project "$P3"
[ "$(jqs 'any(.[]; has("acceptance"))')" = "false" ] ||
  fail "list: acceptance must NOT appear in list rows (naru task 3183)"
[ "$(jqs "any(.[]; .id == $TA and .artifact == \"abc123\")")" = "true" ] ||
  fail "list: artifact must appear in compact objects (bounded pointer, spec 651)"
[ "$(jqs 'any(.[]; has("description"))')" = "false" ] ||
  fail "list: description must NOT appear in compact objects"
run 0 "$MESA" task list --project "$P3" --quiet
[ "$(jqs 'any(.[]; has("acceptance"))')" = "false" ] ||
  fail "list --quiet: acceptance must NOT appear in list rows (naru task 3183)"
run 0 "$MESA" task search acceptance --project "$P3"
[ "$(jqs length)" -ge 1 ] || fail "search: fixture must match at least one row"
[ "$(jqs 'any(.[]; has("acceptance"))')" = "false" ] ||
  fail "search: acceptance must NOT appear in rows (naru task 3183)"
run 0 "$MESA" task show "$TA" --quiet
[ "$(jqs .acceptance)" = "tests pass" ] || fail "show --quiet: must keep acceptance"
run 0 "$MESA" task update "$TA" --priority low --quiet
[ "$(jqs .acceptance)" = "tests pass" ] || fail "update --quiet: must keep acceptance"
ok "task list/search: artifact present, description + acceptance absent; show/update --quiet keep acceptance"

run 0 "$MESA" task update "$TA" --acceptance ""
[ "$(jqs .acceptance)" = "null" ] || fail "update --acceptance \"\": must clear"
ok "task update --acceptance \"\": clears the field"

# ---- result field (update-only: written when the agent finishes a task) ----
run 0 "$MESA" task update "$TA" --status done --no-artifact gate --result "shipped in abc123"
[ "$(jqs .result)" = "shipped in abc123" ] || fail "update --result: not stored"
ok "task update --status done --result: stored"

run 0 "$MESA" task list --project "$P3" --all
[ "$(jqs 'any(.[]; .status == "done")')" = "true" ] || fail "list --all: the done task must be listed"
[ "$(jqs 'any(.[]; has("result"))')" = "false" ] ||
  fail "list: result must NOT appear in compact objects"
ok "task list: result absent (compact shape)"

run 0 "$MESA" task update "$TA" --result ""
[ "$(jqs .result)" = "null" ] || fail "update --result \"\": must clear"
ok "task update --result \"\": clears the field"

# ---- import (atomic task graph) ----
# Dedicated project so the next/events flow below sees only the imported graph.
run 0 "$MESA" project create "Import graph" --no-git
PI=$(jqs .id)
GRAPH="{\"project\":$PI,\"tasks\":[\
{\"ref\":\"a\",\"description\":\"design\",\"priority\":\"high\",\"acceptance\":\"AC-a\"},\
{\"ref\":\"b\",\"description\":\"build\",\"blocked_by\":[\"a\"]},\
{\"ref\":\"c\",\"description\":\"sub\",\"parent\":\"a\"}]}"
STDOUT=$(echo "$GRAPH" | "$MESA" task import); CODE=$?
[ "$CODE" -eq 0 ] || fail "import: exit 0 expected, got $CODE"
[ "$(jqs type)" = "array" ] || fail "import: prints a bare array"
[ "$(jqs length)" = "3" ] || fail "import: expected 3 created tasks"
IA=$(jqs '.[0].id'); IB=$(jqs '.[1].id'); IC=$(jqs '.[2].id')
[ "$(jqs '.[1].blocked')" = "true" ] || fail "import: intra-doc blocked_by must wire a dep"
[ "$(jqs ".[2].parent_id == $IA")" = "true" ] || fail "import: parent ref must resolve"
ok "task import: 3-task graph created atomically, deps + parent wired"

# in-graph cycle is rejected and creates nothing
BEFORE=$("$MESA" task list --project "$PI" | jq length)
CYCLE="{\"project\":$PI,\"tasks\":[\
{\"ref\":\"x\",\"description\":\"X\",\"blocked_by\":[\"y\"]},\
{\"ref\":\"y\",\"description\":\"Y\",\"blocked_by\":[\"x\"]}]}"
set +e
STDOUT=$(echo "$CYCLE" | "$MESA" task import 2>"$TMP/stderr"); CODE=$?
set -e
STDERR=$(cat "$TMP/stderr")
[ "$CODE" -eq 1 ] || fail "import cycle: expected exit 1, got $CODE"
[ "$(jqe .error.code)" = "cycle" ] || fail "import cycle: error.code"
AFTER=$("$MESA" task list --project "$PI" | jq length)
[ "$BEFORE" = "$AFTER" ] || fail "import cycle: rolled back (count $BEFORE -> $AFTER)"
ok "task import: in-graph cycle rejected (code=cycle, nothing created)"

# an empty description is rejected like `task create` (identity, not optional)
BEFORE=$("$MESA" task list --project "$PI" | jq length)
EMPTYDESC="{\"project\":$PI,\"tasks\":[{\"ref\":\"a\",\"description\":\"\"}]}"
set +e
STDOUT=$(echo "$EMPTYDESC" | "$MESA" task import 2>"$TMP/stderr"); CODE=$?
set -e
STDERR=$(cat "$TMP/stderr")
[ "$CODE" -eq 1 ] || fail "import empty description: expected exit 1, got $CODE"
[ "$(jqe .error.code)" = "validation" ] || fail "import empty description: error.code"
AFTER=$("$MESA" task list --project "$PI" | jq length)
[ "$BEFORE" = "$AFTER" ] || fail "import empty description: rolled back (count $BEFORE -> $AFTER)"
ok "task import: empty description rejected (code=validation, nothing created)"

# malformed JSON is a usage error
run 2 bash -c "echo 'not json' | $MESA task import"
[ "$(jqe .error.code)" = "usage" ] || fail "import malformed JSON: error.code"
ok "task import: malformed JSON: exit 2, code=usage"

# ---- next (deterministic actionable task / counts object) ----
run 0 "$MESA" task next --project "$PI"
[ "$(jqs .id)" = "$IA" ] || fail "next: expected high-priority unblocked task $IA"
ok "task next --project: returns the deterministic actionable task"

# positional project form: next/list <PROJECT> ≡ --project; both is usage
run 0 "$MESA" task next "$PI"
[ "$(jqs .id)" = "$IA" ] || fail "task next positional: expected task $IA"
run 2 "$MESA" task next "$PI" --project "$PI"
[ "$(jqe .error.code)" = "usage" ] || fail "task next positional+flag: code=usage"
run 0 "$MESA" task list "$PI"
[ "$(jqs 'length')" = "$("$MESA" task list --project "$PI" | jq length)" ] || fail "task list positional: same rows as --project"
run 2 "$MESA" task list "$PI" --project "$PI"
[ "$(jqe .error.code)" = "usage" ] || fail "task list positional+flag: code=usage"
ok "task next/list: positional project ≡ --project; both is usage"

# drive that project to completion; next then reports a counts object
run 0 "$MESA" task update "$IA" --status done --no-artifact gate
run 0 "$MESA" task update "$IB" --status done --no-artifact gate
run 0 "$MESA" task update "$IC" --status done --no-artifact gate
run 0 "$MESA" task next --project "$PI"
[ "$(jqs .next)" = "null" ] || fail "next (none): must print {\"next\":null,...}"
[ "$(jqs .blocked)" = "0" ] || fail "next (none): blocked count"
[ "$(jqs .in_progress)" = "0" ] || fail "next (none): in_progress count"
[ "$(jqs .todo)" = "0" ] || fail "next (none): todo count"
ok "task next (none actionable): counts object, exit 0, all done"

# ---- events (append-only status log) ----
run 0 "$MESA" task events "$IA"
[ "$(jqs type)" = "array" ] || fail "events: bare array"
[ "$(jqs length)" = "2" ] || fail "events: expected create + 1 status change"
[ "$(jqs '.[0].from_status')" = "null" ] || fail "events: creation row has null from_status"
[ "$(jqs '.[0].to_status')" = "todo" ] || fail "events: creation row to_status"
[ "$(jqs '.[1].from_status')" = "todo" ] || fail "events: change row from_status"
[ "$(jqs '.[1].to_status')" = "done" ] || fail "events: change row to_status"
ok "task events <id>: append-only rows, oldest first (create + change)"

# ---- digest (naru task 1725) ----
run 0 "$MESA" task digest --since "2000-01-01 00:00:00"
[ "$(jqs 'keys | join(",")')" = "entries,notify,since,text" ] || fail "digest: object keys"
[ "$(jqs '[.entries[] | select(.task_id == '"$IA"')] | length')" = "1" ] || fail "digest: a done task appears"
[ "$(jqs '.entries[] | select(.task_id == '"$IA"') | .status')" = "done" ] || fail "digest: status done"
[ "$(jqs .notify)" = "null" ] || fail "digest: notify null without --notify"
run 0 "$MESA" task digest --since "2099-01-01 00:00:00"
[ "$(jqs '.entries | length')" = "0" ] || fail "digest: a future --since is empty"
[ "$(jqs .text)" = "" ] || fail "digest: empty text"
run 1 "$MESA" task digest --since garbage
run 1 "$MESA" task digest --since auto
ok "task digest: object shape, a done task listed, future empty, garbage and auto-without-session validation"

# ---- root-commit binding & resolve (source-to-project identity) ----
# Isolated db + a throwaway git repo so this can't perturb the P/P2 counts the
# delete/backup assertions below depend on.
MESA_ABS="$(pwd)/$MESA"
RDB="$TMP/resolve.db"
MESA_DB="$RDB" run 0 "$MESA" project create "Bound" --root-commit deadbeefcafe
[ "$(jqs .root_commit)" = "deadbeefcafe" ] || fail "create --root-commit: stored"
MESA_DB="$RDB" run 1 "$MESA" project create "Dup" --root-commit deadbeefcafe
[ "$(jqe .error.code)" = "conflict" ] || fail "duplicate root commit: error.code=conflict"
ok "root-commit binding: stored + duplicate rejected (conflict)"

# An explicit empty --root-commit means "no binding", not an empty-string bind
# (mirrors `update --root-commit ""`); two of them must not collide.
MESA_DB="$RDB" run 0 "$MESA" project create "Empty A" --root-commit ""
[ "$(jqs .root_commit)" = "null" ] || fail "create --root-commit \"\": must not bind"
MESA_DB="$RDB" run 0 "$MESA" project create "Empty B" --root-commit ""
ok "create --root-commit \"\": treated as no binding, no collision"

REPO="$TMP/repo"
mkdir -p "$REPO/sub"
git -C "$REPO" init -q
git -C "$REPO" -c user.email=t@t -c user.name=t commit -q --allow-empty -m init
RC=$(git -C "$REPO" rev-list --max-parents=0 --reverse HEAD | head -1)
MESA_DB="$RDB" run 0 bash -c "cd '$REPO' && '$MESA_ABS' project create 'Repo proj'"
[ "$(jqs .root_commit)" = "$RC" ] || fail "create auto-binds cwd root commit"
RPID=$(jqs .id)
MESA_DB="$RDB" run 0 "$MESA" project resolve "$REPO/sub"
[ "$(jqs .id)" = "$RPID" ] || fail "resolve: subdir maps to its repo's project"
ok "resolve: a git checkout maps back to its one project"
MESA_DB="$RDB" run 1 "$MESA" project resolve "$TMP"
[ "$(jqe .error.code)" = "validation" ] || fail "resolve non-git: error.code=validation"
ok "resolve: non-git path errors validation"

# --path <dir> detects the auto-bound root commit from <dir>, not from the cwd
# repo (regression: used to bind whatever repo the command happened to run in).
REPO2="$TMP/repo2"
mkdir -p "$REPO2"
git -C "$REPO2" init -q
# distinct message so this root commit can't hash-collide with $REPO's
git -C "$REPO2" -c user.email=t@t -c user.name=t commit -q --allow-empty -m init2
RC2=$(git -C "$REPO2" rev-list --max-parents=0 --reverse HEAD | head -1)
MESA_DB="$RDB" run 0 "$MESA" project create "Path proj" --path "$REPO2"
[ "$(jqs .root_commit)" = "$RC2" ] || fail "create --path: root commit from --path dir, not cwd"
ok "create --path: auto-binds the --path directory's repo"

# Drop the extra projects so the delete/backup assertions below (which assume
# only P and P2 exist) remain valid.
run 0 "$MESA" project delete "$P3"
run 0 "$MESA" project delete "$PI"

# ---- --quiet on the task group (spec 644) ----
# Self-contained: its own project, dropped at the end, so the delete/backup
# assertions below (which assume only P and P2 exist) stay valid.
#
# Quiet output is compared with `printf '%s' | jq`, never `echo "$var"` — zsh
# echo expands escapes and corrupts JSON carrying \n in a description.

# quiet_is_full_minus_bodies <full-file> <quiet-file> — the quiet object must be
# EXACTLY the full object minus the three keys the compact shape drops: every
# other key present and byte-equal. Fails if a key is missing, extra, or edited.
# `artifact` is deliberately NOT dropped — it is a bounded pointer an agent
# writes at close-out and needs echoed back (spec 651).
quiet_is_full_minus_bodies() {
  jq -e --slurpfile q "$2" \
    'del(.description, .result, .created_at, .notes) == $q[0]' "$1" >/dev/null
}

run 0 "$MESA" project create "Quiet" --no-git
PQ=$(jqs .id)

BODY="line one
line two"

# `<subject>\n\n<body>`: the post-660 task shape — a first line that becomes
# the name, then the body the compact projection drops.
body_with() { printf '%s\n\n%s' "$1" "$BODY"; }

# show: the reference parity case — same record, read twice, so nothing volatile
# moves between the two calls.
run 0 "$MESA" task create "$PQ" --description "$(body_with 'Quiet subject')" \
  --acceptance "AC" --artifact "sha1"
QT=$(jqs .id)
run 0 "$MESA" task show "$QT"
printf '%s' "$STDOUT" >"$TMP/full.json"
# non-quiet output is unchanged: the full 17-key task object plus the output-only `title` alias (task 1513)
[ "$(jqs 'keys | join(",")')" = "acceptance,artifact,blocked,claimed_at,created_at,description,id,name,notes,owner,parent_id,priority,project_id,result,sort_order,status,tags,title,updated_at" ] ||
  fail "task show (no --quiet): full key set must be unchanged"
run 0 "$MESA" task show "$QT" --quiet
printf '%s' "$STDOUT" >"$TMP/quiet.json"
[ "$(jqs 'has("description")')" = "false" ] || fail "task show --quiet: description must be dropped"
[ "$(jqs .artifact)" = "sha1" ] ||
  fail "task show --quiet: artifact must be kept, with its value (spec 651)"
quiet_is_full_minus_bodies "$TMP/full.json" "$TMP/quiet.json" ||
  fail "task show --quiet: must be the full object minus description/result/created_at"
ok "task show --quiet: compact shape, every other key present and equal"

# every quiet mutation prints that same compact shape; parity is checked against
# a following `show` (a read, so updated_at cannot move between the two).
quiet_mutation_ok() { # quiet_mutation_ok <label> <cmd...>
  local label=$1; shift
  run 0 "$@"
  printf '%s' "$STDOUT" >"$TMP/quiet.json"
  [ "$(jqs 'has("description")')" = "false" ] || fail "$label --quiet: description must be dropped"
  run 0 "$MESA" task show "$QT"
  printf '%s' "$STDOUT" >"$TMP/full.json"
  quiet_is_full_minus_bodies "$TMP/full.json" "$TMP/quiet.json" ||
    fail "$label --quiet: must be the full object minus the three dropped keys"
}

quiet_mutation_ok "task update" "$MESA" task update "$QT" --status in_progress --quiet
quiet_mutation_ok "task claim" "$MESA" task claim "$QT" --owner sess-q --quiet
quiet_mutation_ok "task release" "$MESA" task release "$QT" --quiet
ok "task update/claim/release --quiet: compact shape, parity with show"

run 0 "$MESA" task create "$PQ" "Quiet blocker" --quiet
QB=$(jqs .id)
[ "$(jqs 'has("description")')" = "false" ] || fail "task create --quiet: description must be dropped"
[ "$(jqs .name)" = "Quiet blocker" ] || fail "task create --quiet: name"
quiet_mutation_ok "task block" "$MESA" task block "$QT" --by "$QB" --quiet
[ "$(jqs .blocked)" = "true" ] || fail "task block --quiet: blocked must be true"
quiet_mutation_ok "task unblock" "$MESA" task unblock "$QT" --on "$QB" --quiet
[ "$(jqs .blocked)" = "false" ] || fail "task unblock --quiet: blocked must be false"
ok "task create/block/unblock --quiet: compact shape, values intact"

# import composite: same container (a bare array), members compacted
IMPQ="{\"project\":$PQ,\"tasks\":[{\"ref\":\"a\",\"description\":\"quiet import\\nan imported body\"}]}"
run 0 bash -c "printf '%s' '$IMPQ' | $MESA task import"
[ "$(jqs type)" = "array" ] || fail "task import (no --quiet): bare array"
[ "$(jqs '.[0] | has("description")')" = "true" ] || fail "task import (no --quiet): description present"
run 0 "$MESA" task delete "$(jqs '.[0].id')"
run 0 bash -c "printf '%s' '$IMPQ' | $MESA task import --quiet"
[ "$(jqs type)" = "array" ] || fail "task import --quiet: container stays a bare array"
[ "$(jqs length)" = "1" ] || fail "task import --quiet: one created task"
[ "$(jqs 'all(.[]; has("description"))')" = "false" ] || fail "task import --quiet: members compacted"
[ "$(jqs '.[0].name')" = "quiet import" ] || fail "task import --quiet: name"
run 0 "$MESA" task delete "$(jqs '.[0].id')" --quiet
ok "task import --quiet: same container, compact members"

# delete composite: the cascade array keeps its shape, members compacted.
# --quiet here is an explicit opt-out of the full recovery transcript.
run 0 "$MESA" task create "$PQ" --description "$(body_with 'Quiet parent')"
QP=$(jqs .id)
run 0 "$MESA" task create "$PQ" --description "$(body_with 'Quiet child')" --parent "$QP"
run 0 "$MESA" task delete "$QP" --quiet
[ "$(jqs type)" = "array" ] || fail "task delete --quiet: container stays a bare array"
[ "$(jqs length)" = "2" ] || fail "task delete --quiet: task + cascaded subtask"
[ "$(jqs '.[0].id')" = "$QP" ] || fail "task delete --quiet: deleted task first"
[ "$(jqs 'any(.[]; has("description"))')" = "false" ] || fail "task delete --quiet: members compacted"
[ "$(jqs 'all(.[]; has("blocked"))')" = "true" ] || fail "task delete --quiet: blocked still present"
ok "task delete --quiet: cascade array with compact members"

# --quiet is a modifier, NOT a field: `task update <id> --quiet` alone must be a
# loud usage error, so a batch caller fails on item one instead of silently
# no-opping every item.
run 2 "$MESA" task update "$QT" --quiet
[ -z "$STDOUT" ] || fail "task update --quiet alone: stdout must be empty"
[ -n "$STDERR" ] || fail "task update --quiet alone: stderr must be non-empty"
[ "$(jqe .error.code)" = "usage" ] || fail "task update --quiet alone: error.code"
ok "task update --quiet with no field flag: exit 2, empty stdout, code=usage"

# long form only: no -q alias
run 2 "$MESA" task show "$QT" -q
ok "task show -q: exit 2 (no short alias)"

# --quiet outside the subcommands that define it is a no-op (mesa task 1513):
# accepted, output byte-identical to without it.
for sub in "list" "next" "deps $QT" "events $QT"; do
  WITHOUT=$("$MESA" task $sub)
  run 0 "$MESA" task $sub --quiet
  [ "$STDOUT" = "$WITHOUT" ] || fail "task $sub --quiet: output differs from without it"
done
ok "task list/next/deps/events --quiet: accepted, output identical (no-op)"

# every one of the 9 advertises the flag in --help
for SUB in create import show update delete claim release block unblock; do
  run 0 "$MESA" task "$SUB" --help
  grep -q -- "--quiet" <<<"$STDOUT" || fail "task $SUB --help: must list --quiet"
done
ok "task create/import/show/update/delete/claim/release/block/unblock --help: --quiet listed"

# --quiet changes stdout only: exit code and the stderr payload are identical
run 1 "$MESA" task show 999999
printf '%s' "$STDERR" >"$TMP/err-full.txt"
run 1 "$MESA" task show 999999 --quiet
printf '%s' "$STDERR" >"$TMP/err-quiet.txt"
cmp -s "$TMP/err-full.txt" "$TMP/err-quiet.txt" ||
  fail "task show --quiet: stderr must be byte-identical on the error path"
ok "error path: exit 1 and byte-identical stderr with and without --quiet"

# size: the reason the flag exists (28 KB description -> < 1 KB on stdout)
python3 -c "import sys; sys.stdout.write('x' * 28672)" >"$TMP/big.txt"
run 0 "$MESA" task create "$PQ" --description-file "$TMP/big.txt" --quiet
QBIG=$(jqs .id)
run 0 "$MESA" task update "$QBIG" --status done --no-artifact gate --quiet
printf '%s' "$STDOUT" >"$TMP/big-quiet.json"
[ "$(wc -c <"$TMP/big-quiet.json")" -lt 1024 ] ||
  fail "task update --quiet on a 28 KB description: stdout must be < 1 KB"
[ "$(jqs .status)" = "done" ] || fail "task update --quiet: | jq -r .status must print done"
run 0 "$MESA" task update "$QBIG" --status todo
[ "$(wc -c <<<"$STDOUT")" -gt 28672 ] ||
  fail "task update without --quiet: must still echo the full 28 KB body"
ok "28 KB description: --quiet stdout < 1 KB, status readable; default still full"

run 0 "$MESA" project delete "$PQ"

# ---- --quiet on the project group (spec 644) ----
# Self-contained: its own projects, all destroyed here, so the delete/backup
# assertions below (which assume only P and P2 exist) stay valid.
#
# JSON is compared with `printf '%s'` into a file, never `echo "$var"` — zsh
# echo expands escapes and corrupts JSON carrying \n in a description.

# project_quiet_parity <full-file> <quiet-file> — the quiet project must be
# EXACTLY the full project minus `description`: every other key present and
# byte-equal. Fails if a key is missing, extra, or edited.
project_quiet_parity() {
  jq -e --slurpfile q "$2" 'del(.description) == $q[0]' "$1" >/dev/null
}

run 0 "$MESA" project create "Quiet project" --no-git --description "$BODY"
PJQ=$(jqs .id)

# show: the reference parity case — same record read twice, nothing volatile
# moves between the two calls (Project carries no timestamp at all).
run 0 "$MESA" project show "$PJQ"
printf '%s' "$STDOUT" >"$TMP/pfull.json"
# non-quiet output is unchanged: the full 11-key project object
[ "$(jqs 'keys | join(",")')" = "archived,description,id,local_path,name,parent_id,previous_paths,root_commit,run_profile,shared_notebook,sort_order" ] ||
  fail "project show (no --quiet): full key set must be unchanged"
[ "$(jqs 'has("description")')" = "true" ] || fail "project show (no --quiet): description present"
run 0 "$MESA" project show "$PJQ" --quiet
printf '%s' "$STDOUT" >"$TMP/pquiet.json"
[ "$(jqs 'has("description")')" = "false" ] || fail "project show --quiet: description must be dropped"
project_quiet_parity "$TMP/pfull.json" "$TMP/pquiet.json" ||
  fail "project show --quiet: must be the full project minus description"
ok "project show --quiet: full project minus description, every other key equal"

# every quiet mutation prints that same shape; parity is checked against a
# following `show` (a read), so the two captures describe the same state.
project_quiet_mutation_ok() { # project_quiet_mutation_ok <label> <cmd...>
  local label=$1; shift
  run 0 "$@"
  printf '%s' "$STDOUT" >"$TMP/pquiet.json"
  [ "$(jqs 'has("description")')" = "false" ] || fail "$label --quiet: description must be dropped"
  run 0 "$MESA" project show "$PJQ"
  printf '%s' "$STDOUT" >"$TMP/pfull.json"
  project_quiet_parity "$TMP/pfull.json" "$TMP/pquiet.json" ||
    fail "$label --quiet: must be the full project minus description"
}

project_quiet_mutation_ok "project update" "$MESA" project update "$PJQ" --name "Quiet renamed" --quiet
project_quiet_mutation_ok "project archive" "$MESA" project archive "$PJQ" --quiet
[ "$(jqs .archived)" = "true" ] || fail "project archive --quiet: archived must be true"
project_quiet_mutation_ok "project unarchive" "$MESA" project unarchive "$PJQ" --quiet
[ "$(jqs .archived)" = "false" ] || fail "project unarchive --quiet: archived must be false"
project_quiet_mutation_ok "project path add" "$MESA" project path add "$PJQ" /gone --quiet
[ "$(jqs '.previous_paths | join(",")')" = "/gone" ] ||
  fail "project path add --quiet: previous_paths must be kept"
project_quiet_mutation_ok "project path remove" "$MESA" project path remove "$PJQ" /gone --quiet
ok "project update/archive/unarchive/path --quiet: shape and values intact"

run 0 "$MESA" project create "Quiet created" --no-git --description "$BODY" --quiet
PJQ2=$(jqs .id)
[ "$(jqs 'has("description")')" = "false" ] || fail "project create --quiet: description must be dropped"
[ "$(jqs .name)" = "Quiet created" ] || fail "project create --quiet: name"
[ "$(jqs .archived)" = "false" ] || fail "project create --quiet: archived"
run 0 "$MESA" project delete "$PJQ2"
ok "project create --quiet: project minus description, values intact"

# delete: the composite keeps its {project, tasks} key structure; only the
# members are projected. --quiet here is an explicit opt-out of the full
# recovery transcript.
run 0 "$MESA" task create "$PJQ" --description "$(body_with 'Quiet cascade')"
run 0 "$MESA" project create "Quiet delete" --no-git --description "$BODY"
PJQ3=$(jqs .id)
run 0 "$MESA" task create "$PJQ3" --description "$(body_with 'Quiet cascade')"
run 0 "$MESA" project delete "$PJQ3"
printf '%s' "$STDOUT" >"$TMP/pdel-full.json"
[ "$(jqs '.project | has("description")')" = "true" ] ||
  fail "project delete (no --quiet): project description present"
[ "$(jqs '.tasks[0] | has("description")')" = "true" ] ||
  fail "project delete (no --quiet): task description present"
run 0 "$MESA" project delete "$PJQ" --quiet
printf '%s' "$STDOUT" >"$TMP/pdel-quiet.json"
[ "$(jq -S 'keys' "$TMP/pdel-quiet.json")" = "$(jq -S 'keys' "$TMP/pdel-full.json")" ] ||
  fail "project delete --quiet: container keys must match the non-quiet shape"
[ "$(jqs '.project | has("description")')" = "false" ] ||
  fail "project delete --quiet: project description must be dropped"
[ "$(jqs '.project.id')" = "$PJQ" ] || fail "project delete --quiet: project echoed"
[ "$(jqs '.tasks | length')" = "1" ] || fail "project delete --quiet: cascaded task echoed"
[ "$(jqs 'any(.tasks[]; has("description"))')" = "false" ] ||
  fail "project delete --quiet: task members must be compacted"
[ "$(jqs 'all(.tasks[]; has("blocked"))')" = "true" ] ||
  fail "project delete --quiet: blocked still present on task members"
ok "project delete --quiet: same {project, tasks} keys, compact members"

# --quiet is a modifier, NOT a field: `project update <id> --quiet` alone must
# be a usage error, not a legal call that silently does nothing (M2).
run 0 "$MESA" project create "Quiet usage" --no-git
PJQ4=$(jqs .id)
run 2 "$MESA" project update "$PJQ4" --quiet
[ -z "$STDOUT" ] || fail "project update --quiet alone: stdout must be empty"
[ -n "$STDERR" ] || fail "project update --quiet alone: stderr must be non-empty"
[ "$(jqe .error.code)" = "usage" ] || fail "project update --quiet alone: error.code"
ok "project update --quiet with no field flag: exit 2, empty stdout, code=usage"

# long form only: no -q alias
run 2 "$MESA" project show "$PJQ4" -q
ok "project show -q: exit 2 (no short alias)"

# --quiet outside the subcommands in scope is an accepted no-op (mesa task 1513)
WITHOUT=$("$MESA" task list)
run 0 "$MESA" task list --quiet
[ "$STDOUT" = "$WITHOUT" ] || fail "task list --quiet: output differs from without it"
ok "task list --quiet: accepted, output identical (no-op)"

# project list --quiet cuts each row to five keys (naru task 3228)
for ARCH in "" --include-archived; do
  WITHOUT=$("$MESA" project list $ARCH)
  run 0 "$MESA" project list $ARCH --quiet
  [ "$(jqs 'length')" = "$(jq -r length <<<"$WITHOUT")" ] || fail "project list $ARCH --quiet: row count differs"
  [ "$(jqs '[.[].id]')" = "$(jq -r '[.[].id]' <<<"$WITHOUT")" ] || fail "project list $ARCH --quiet: order differs"
  [ "$(jqs '[.[] | keys | join(",")] | unique | join(";")')" = "archived,id,local_path,name,parent_id" ] \
    || fail "project list $ARCH --quiet: row keys"
done
ok "project list --quiet (with/without --include-archived): same rows, keys id,name,local_path,parent_id,archived"

# every one of the 6 advertises the flag in --help
for SUB in create show update delete archive unarchive; do
  run 0 "$MESA" project "$SUB" --help
  grep -q -- "--quiet" <<<"$STDOUT" || fail "project $SUB --help: must list --quiet"
done
ok "project create/show/update/delete/archive/unarchive --help: --quiet listed"

# --quiet changes stdout only: exit code and the stderr payload are identical
run 1 "$MESA" project show 999999
printf '%s' "$STDERR" >"$TMP/perr-full.txt"
run 1 "$MESA" project show 999999 --quiet
printf '%s' "$STDERR" >"$TMP/perr-quiet.txt"
cmp -s "$TMP/perr-full.txt" "$TMP/perr-quiet.txt" ||
  fail "project show --quiet: stderr must be byte-identical on the error path"
ok "project error path: exit 1 and byte-identical stderr with and without --quiet"

run 0 "$MESA" project delete "$PJQ4"

# ---- --quiet on the inbox group (spec 644, M12 inbox half) ----
# Inbox has no gate script of its own, so its assertions live here.
# Self-contained: its own project and items, all destroyed here, so the
# delete/backup assertions below (which assume only P and P2 exist) stay valid.
#
# JSON is compared with `printf '%s'` into a file, never `echo "$var"` — zsh
# echo expands escapes and corrupts JSON carrying \n in a body.

# inbox_quiet_parity <full-file> <quiet-file> — the quiet item must be EXACTLY
# the full item minus `body`: every other key present and byte-equal.
inbox_quiet_parity() {
  jq -e --slurpfile q "$2" 'del(.body) == $q[0]' "$1" >/dev/null
}

run 0 "$MESA" project create "Quiet inbox" --no-git
PIQ=$(jqs .id)
# Every item names the task it came from (task 847), so the section needs an
# origin task of its own. It dies with the project at the end of the section.
run 0 "$MESA" task create "$PIQ" "wire the inbox to its origin task"
TIQ=$(jqs .id)

# show: the reference parity case — same record read twice, so nothing volatile
# moves between the two calls.
run 0 "$MESA" inbox add --task "$TIQ" --author agent-q "$BODY"
IQ=$(jqs .id)
run 0 "$MESA" inbox show "$IQ"
printf '%s' "$STDOUT" >"$TMP/ifull.json"
# non-quiet output is unchanged: the full 17-key inbox item (task 831 added
# `read_at`, task 845 `archived_at`, task 846 `kind`, task 847 the origin
# trio `task_id` + the derived `task_name`/`project_name`, task 1168
# `archive_reason`, task 1248 `archive_outcome` and task 1269
# `converted_task_id`, naru task 3118 `question_id` + `question_status` — all
# bounded and therefore staying in the quiet shape too)
[ "$(jqs 'keys | join(",")')" = "archive_outcome,archive_reason,archived_at,author,body,converted_task_id,created_at,id,kind,project_id,project_name,question_id,question_status,read_at,task_id,task_name,updated_at" ] ||
  fail "inbox show (no --quiet): full key set must be unchanged"
[ "$(jqs 'has("body")')" = "true" ] || fail "inbox show (no --quiet): body present"
run 0 "$MESA" inbox show "$IQ" --quiet
printf '%s' "$STDOUT" >"$TMP/iquiet.json"
[ "$(jqs 'has("body")')" = "false" ] || fail "inbox show --quiet: body must be dropped"
inbox_quiet_parity "$TMP/ifull.json" "$TMP/iquiet.json" ||
  fail "inbox show --quiet: must be the full item minus body"
ok "inbox show --quiet: full item minus body, every other key equal"

# `get` is an alias for `show` and carries the same flag
run 0 "$MESA" inbox get "$IQ" --quiet
[ "$(jqs 'has("body")')" = "false" ] || fail "inbox get --quiet: body must be dropped"
[ "$(jqs .id)" = "$IQ" ] || fail "inbox get --quiet: id"
ok "inbox get --quiet: same shape as show"

# add: --quiet before the message (a final standalone one is also the flag;
# any other flag after the text is swallowed as the body by trailing_var_arg).
run 0 "$MESA" inbox add --task "$TIQ" --quiet --author agent-q "$BODY"
printf '%s' "$STDOUT" >"$TMP/iquiet.json"
IQ2=$(jqs .id)
[ "$(jqs 'has("body")')" = "false" ] || fail "inbox add --quiet: body must be dropped"
[ "$(jqs .author)" = "agent-q" ] || fail "inbox add --quiet: author"
[ "$(jqs .project_id)" = "null" ] || fail "inbox add --quiet: lands unassigned"
run 0 "$MESA" inbox show "$IQ2"
printf '%s' "$STDOUT" >"$TMP/ifull.json"
inbox_quiet_parity "$TMP/ifull.json" "$TMP/iquiet.json" ||
  fail "inbox add --quiet: must be the full item minus body"
ok "inbox add --quiet: item minus body, values intact"

# assign returns the created TASK, so its quiet shape is the compact task —
# not an inbox projection. The side effect (item converted and archived) is
# unchanged by the flag.
run 0 "$MESA" inbox assign "$IQ2" "$PIQ" --quiet
printf '%s' "$STDOUT" >"$TMP/iquiet.json"
IQT=$(jqs .id)
[ "$(jqs 'has("description")')" = "false" ] || fail "inbox assign --quiet: description must be dropped"
[ "$(jqs .status)" = "backlog" ] || fail "inbox assign --quiet: assigned items land in the backlog"
[ "$(jqs .project_id)" = "$PIQ" ] || fail "inbox assign --quiet: project_id"
[ "$(jqs 'has("blocked")')" = "true" ] || fail "inbox assign --quiet: blocked still present"
run 0 "$MESA" task show "$IQT"
printf '%s' "$STDOUT" >"$TMP/ifull.json"
quiet_is_full_minus_bodies "$TMP/ifull.json" "$TMP/iquiet.json" ||
  fail "inbox assign --quiet: must be the compact task (full minus the three dropped keys)"
ok "inbox assign --quiet: compact task, item still converted"

# mesa task 1269: assign ARCHIVES the item as converted rather than deleting
# it, so the request survives its own triage with a pointer to the task it
# became. Until 1269 this block asserted the item was gone (`not_found`), which
# made `converted-to-task` an `archive_outcome` nothing could ever write.
run 0 "$MESA" inbox show "$IQ2"
printf '%s' "$STDOUT" >"$TMP/iconv.json"
[ "$(jqs .archived_at)" != "null" ] || fail "inbox assign: the item must be archived, not deleted"
[ "$(jqs .archive_outcome)" = "converted-to-task" ] ||
  fail "inbox assign: archive_outcome must be converted-to-task"
[ "$(jqs .converted_task_id)" = "$IQT" ] ||
  fail "inbox assign: converted_task_id must name the created task"
# Assign writes no prose verdict, and reading is untouched.
[ "$(jqs .archive_reason)" = "null" ] || fail "inbox assign: must write no archive_reason"
# The item is still LISTED — `inbox list` is unscoped (the web page filters by
# `archived_at`, and there is no archived scoping on either surface) — but it is
# archived, which is what takes it out of the New view and the unread badge.
run 0 "$MESA" inbox list --limit 1
[ "$(jqs length)" = "1" ] || fail "inbox list --limit 1: expected 1"
run 2 "$MESA" inbox list --limit 0
[ "$(jqe .error.code)" = "usage" ] || fail "inbox list --limit 0: usage error"
run 0 "$MESA" inbox list
[ "$(jqs "map(select(.id == $IQ2)) | length")" = "1" ] ||
  fail "inbox assign: the archived item must still be listed"
[ "$(jqs "map(select(.id == $IQ2))[0].archived_at")" != "null" ] ||
  fail "inbox assign: the listed item must read as archived"
# The pointer is bounded, so `--quiet` keeps it (the `artifact` precedent).
run 0 "$MESA" inbox show "$IQ2" --quiet
printf '%s' "$STDOUT" >"$TMP/iquiet.json"
[ "$(jqs .converted_task_id)" = "$IQT" ] ||
  fail "inbox show --quiet: converted_task_id must be kept"
inbox_quiet_parity "$TMP/iconv.json" "$TMP/iquiet.json" ||
  fail "inbox show --quiet: a converted item is still the full item minus body"
ok "inbox assign: item archived as converted-to-task, pointer kept under --quiet"

# The claim is `converted_task_id IS NULL`, so a second assign can never make a
# second task: it is `conflict`, naming the task the item already became.
run 1 "$MESA" inbox assign "$IQ2" "$PIQ"
[ "$(jqe .error.code)" = "conflict" ] || fail "inbox assign: a second assign must be conflict"
jqe .error.message | grep -q "$IQT" ||
  fail "inbox assign: the conflict must name the task it already became"
run 0 "$MESA" inbox show "$IQ2"
[ "$(jqs .converted_task_id)" = "$IQT" ] ||
  fail "inbox assign: the refused second assign must write nothing"
ok "inbox assign: a second assign is conflict naming the task, writing nothing"

# archive --reason (mesa task 1168): the verdict rides with the stamp — stored
# on the archive, kept in the quiet shape (bounded, and the field the flag
# exists to write), cleared by --undo, refused past 1000 chars (exit 1,
# validation, nothing written) and a usage error beside --undo (exit 2).
run 0 "$MESA" inbox add --task "$TIQ" "$BODY"
IQR=$(jqs .id)
run 0 "$MESA" inbox archive "$IQR" --reason "duplicate of task $TIQ" --quiet
[ "$(jqs .archive_reason)" = "duplicate of task $TIQ" ] || fail "inbox archive --reason: must be stored and kept in the quiet shape"
[ "$(jqs .archived_at)" != "null" ] || fail "inbox archive --reason: archived_at must be stamped"
run 0 "$MESA" inbox show "$IQR"
[ "$(jqs .archive_reason)" = "duplicate of task $TIQ" ] || fail "inbox archive --reason: must persist"
run 0 "$MESA" inbox archive "$IQR" --undo
[ "$(jqs .archived_at)" = "null" ] || fail "inbox archive --undo: must clear the stamp"
[ "$(jqs .archive_reason)" = "null" ] || fail "inbox archive --undo: must clear the reason with the stamp"
run 2 "$MESA" inbox archive "$IQR" --undo --reason "why"
[ -z "$STDOUT" ] || fail "inbox archive --undo --reason: usage error must print nothing on stdout"
LONG_REASON=$(printf 'x%.0s' $(seq 1 1001))
run 1 "$MESA" inbox archive "$IQR" --reason "$LONG_REASON"
[ "$(jqe .error.code)" = "validation" ] || fail "inbox archive --reason over 1000 chars: must be validation"
run 0 "$MESA" inbox show "$IQR"
[ "$(jqs .archived_at)" = "null" ] || fail "inbox archive --reason over 1000 chars: nothing may be written"
ok "inbox archive --reason: stored and quiet-kept, cleared by --undo, exit 2 beside --undo, over-length is validation writing nothing"

# archive --outcome (mesa task 1248): the same four rules for the enumerated
# twin — stored on the archive, kept in the quiet shape, cleared by --undo,
# a usage error beside --undo and for a value outside the fixed four (clap's
# value_parser, so exit 2 rather than a domain error, nothing written).
run 0 "$MESA" inbox archive "$IQR" --outcome duplicate --quiet
[ "$(jqs .archive_outcome)" = "duplicate" ] || fail "inbox archive --outcome: must be stored and kept in the quiet shape"
run 0 "$MESA" inbox show "$IQR"
[ "$(jqs .archive_outcome)" = "duplicate" ] || fail "inbox archive --outcome: must persist"
run 0 "$MESA" inbox archive "$IQR" --undo
[ "$(jqs .archive_outcome)" = "null" ] || fail "inbox archive --undo: must clear the outcome with the stamp"
run 2 "$MESA" inbox archive "$IQR" --outcome bogus
[ -z "$STDOUT" ] || fail "inbox archive --outcome bogus: usage error must print nothing on stdout"
run 0 "$MESA" inbox show "$IQR"
[ "$(jqs .archived_at)" = "null" ] || fail "inbox archive --outcome bogus: nothing may be written"
run 2 "$MESA" inbox archive "$IQR" --undo --outcome duplicate
[ -z "$STDOUT" ] || fail "inbox archive --undo --outcome: usage error must print nothing on stdout"
ok "inbox archive --outcome: stored and quiet-kept, cleared by --undo, exit 2 for an unknown value and beside --undo"

# delete: --quiet is an explicit opt-out of the full recovery transcript.
run 0 "$MESA" inbox add --task "$TIQ" "$BODY"
IQ3=$(jqs .id)
run 0 "$MESA" inbox delete "$IQ3" --quiet
printf '%s' "$STDOUT" >"$TMP/iquiet.json"
[ "$(jqs 'has("body")')" = "false" ] || fail "inbox delete --quiet: body must be dropped"
[ "$(jqs .id)" = "$IQ3" ] || fail "inbox delete --quiet: destroyed item echoed"
run 1 "$MESA" inbox show "$IQ3"
[ "$(jqe .error.code)" = "not_found" ] || fail "inbox delete --quiet: item must still be gone"
ok "inbox delete --quiet: destroyed item minus body, still deleted"

# read: the stamp is set once and never moved, so a second mark echoes the
# first — and the flag drops the body here like everywhere else (task 831).
run 0 "$MESA" inbox add --task "$TIQ" "$BODY"
IQR=$(jqs .id)
[ "$(jqs .read_at)" = "null" ] || fail "inbox add: a new item must be unread"
run 0 "$MESA" inbox read "$IQR"
printf '%s' "$STDOUT" >"$TMP/ifull.json"
IQR_AT=$(jqs .read_at)
[ "$IQR_AT" != "null" ] || fail "inbox read: read_at must be stamped"
run 0 "$MESA" inbox read "$IQR" --quiet
printf '%s' "$STDOUT" >"$TMP/iquiet.json"
[ "$(jqs 'has("body")')" = "false" ] || fail "inbox read --quiet: body must be dropped"
[ "$(jqs .read_at)" = "$IQR_AT" ] || fail "inbox read: a second mark must not move the stamp"
inbox_quiet_parity "$TMP/ifull.json" "$TMP/iquiet.json" ||
  fail "inbox read --quiet: must be the full item minus body"
run 1 "$MESA" inbox read 999999
[ "$(jqe .error.code)" = "not_found" ] || fail "inbox read: unknown id must be not_found"
ok "inbox read: stamps read_at once, idempotent, --quiet drops the body"

# kind (task 846, four kinds since naru task 3118): what the item is FOR.
# Fixed at creation; an `add` that names none is a change request, the kind
# the inbox-watcher triages (task-summary, which nothing processed, is gone).
run 0 "$MESA" inbox add --task "$TIQ" unlabelled item
IQK=$(jqs .id)
[ "$(jqs .kind)" = "change-request" ] || fail "inbox add: no --kind must default to change-request"
run 0 "$MESA" inbox add --kind alert "the nightly backup failed"
IQA=$(jqs .id)
[ "$(jqs .kind)" = "alert" ] || fail "inbox add --kind alert"
run 0 "$MESA" inbox add --kind external --author webhook "a message from outside"
IQE=$(jqs .id)
[ "$(jqs .kind)" = "external" ] || fail "inbox add --kind external"
run 0 "$MESA" inbox add --kind question "ship tonight?"
IQQ=$(jqs .id)
IQQ_ASK=$(jqs .question_id)
[ "$(jqs .kind)" = "question" ] && [ "$IQQ_ASK" != "null" ] &&
  [ "$(jqs .question_status)" = "open" ] || fail "inbox add --kind question must queue an ask"
run 0 "$MESA" ask show "$IQQ_ASK"
[ "$(jqs .body)" = "ship tonight?" ] && [ "$(jqs .status)" = "open" ] ||
  fail "inbox question: the ask must carry the body"
run 0 "$MESA" ask answer "$IQQ_ASK" yes
run 0 "$MESA" inbox show "$IQQ"
[ "$(jqs .question_status)" = "answered" ] || fail "inbox question: status follows the ask"
run 2 "$MESA" inbox add --task "$TIQ" --kind task-summary "retired kind"
run 0 "$MESA" inbox list --open --kind alert
[ "$(jqs "[.[] | .id] == [$IQA]")" = "true" ] || fail "inbox list --open --kind alert: $STDOUT"
run 0 "$MESA" inbox archive "$IQA"
run 0 "$MESA" inbox list --open --kind alert
[ "$(jqs 'length')" = "0" ] || fail "inbox list --open must drop archived items"
run 0 "$MESA" inbox delete "$IQA"
run 0 "$MESA" inbox delete "$IQE"
run 0 "$MESA" inbox delete "$IQQ"
run 0 "$MESA" inbox add --task "$TIQ" --kind change-request "please tint the inbox rows"
IQK2=$(jqs .id)
[ "$(jqs .kind)" = "change-request" ] || fail "inbox add --kind change-request"
run 0 "$MESA" inbox show "$IQK2" --quiet
[ "$(jqs .kind)" = "change-request" ] || fail "inbox show --quiet: kind must survive (bounded)"
run 2 "$MESA" inbox add --task "$TIQ" --kind bug-report "not a kind"
ok "inbox add --kind: four kinds, change-request default, question queues an ask, list --open/--kind, unknown kind is exit 2"
run 0 "$MESA" inbox delete "$IQK"
run 0 "$MESA" inbox delete "$IQK2"

# --task and --project (naru task 3118): both optional, so an outside system
# can post. No task means no origin; --project pre-routes the item.
run 0 "$MESA" inbox add "no origin at all"
INT=$(jqs .id)
[ "$(jqs .task_id)" = "null" ] && [ "$(jqs .project_name)" = "null" ] ||
  fail "inbox add without --task: no task, no project"
run 0 "$MESA" inbox add --project "Quiet inbox" "routed by name"
INP=$(jqs .id)
[ "$(jqs .project_id)" = "$PIQ" ] && [ "$(jqs .project_name)" = "Quiet inbox" ] ||
  fail "inbox add --project: pre-routes the item"
run 0 "$MESA" inbox list --project "$PIQ"
[ "$(jqs "[.[] | .id] == [$INP]")" = "true" ] || fail "inbox list --project: $STDOUT"
run 1 "$MESA" inbox add --project "no such project" "nowhere"
[ "$(jqe .error.code)" = "not_found" ] || fail "inbox add --project <unknown name>: not_found"
run 0 "$MESA" inbox delete "$INT"
run 0 "$MESA" inbox delete "$INP"
ok "inbox add: --task and --project optional, --project pre-routes"

run 1 "$MESA" inbox add --task 999999 "from a task that does not exist"
[ "$(jqe .error.code)" = "validation" ] ||
  fail "inbox add --task <unknown>: code must be validation"
ok "inbox add --task with an unknown id: exit 1 validation"

# The origin's name and project come back derived on read — never stored, so
# they cannot go stale against a task that was later re-described.
run 0 "$MESA" inbox add --task "$TIQ" "reporting back on the origin task"
IQT2=$(jqs .id)
[ "$(jqs .task_id)" = "$TIQ" ] || fail "inbox add --task: task_id must round-trip"
[ "$(jqs .task_name)" = "wire the inbox to its origin task" ] ||
  fail "inbox add --task: task_name must be the origin task's derived name"
[ "$(jqs .project_name)" = "Quiet inbox" ] ||
  fail "inbox add --task: project_name must be the origin task's project"
# The origin is not the assignment: triage still has to happen.
[ "$(jqs .project_id)" = "null" ] ||
  fail "inbox add --task: naming a task must not assign the item"
run 0 "$MESA" inbox show "$IQT2" --quiet
[ "$(jqs .task_id)" = "$TIQ" ] || fail "inbox show --quiet: task_id must survive (bounded)"
[ "$(jqs .task_name)" = "wire the inbox to its origin task" ] ||
  fail "inbox show --quiet: task_name must survive (bounded)"
ok "inbox add --task: origin round-trips with its derived name and project"
run 0 "$MESA" inbox delete "$IQT2"

# long form only: no -q alias
run 2 "$MESA" inbox show "$IQ" -q
ok "inbox show -q: exit 2 (no short alias)"

# inbox list --quiet drops each row's body, nothing else (naru task 3225)
WITHOUT=$("$MESA" inbox list)
run 0 "$MESA" inbox list --quiet
[ "$(jq -S -c . <<<"$STDOUT")" = "$(jq -S -c 'map(del(.body))' <<<"$WITHOUT")" ] || fail "inbox list --quiet: expected rows minus body"
ok "inbox list --quiet: each row without body"

# every one of the 5 advertises the flag in --help
for SUB in add show assign read delete; do
  run 0 "$MESA" inbox "$SUB" --help
  grep -q -- "--quiet" <<<"$STDOUT" || fail "inbox $SUB --help: must list --quiet"
done
ok "inbox add/show/assign/read/delete --help: --quiet listed"

# --quiet changes stdout only: exit code and the stderr payload are identical
run 1 "$MESA" inbox show 999999
printf '%s' "$STDERR" >"$TMP/ierr-full.txt"
run 1 "$MESA" inbox show 999999 --quiet
printf '%s' "$STDERR" >"$TMP/ierr-quiet.txt"
cmp -s "$TMP/ierr-full.txt" "$TMP/ierr-quiet.txt" ||
  fail "inbox show --quiet: stderr must be byte-identical on the error path"
ok "inbox error path: exit 1 and byte-identical stderr with and without --quiet"

run 0 "$MESA" inbox delete "$IQ"
run 0 "$MESA" project delete "$PIQ"

# ---- subprojects: parent_id, archive cascade, subtree delete (task 668) ----
run 0 "$MESA" project create "Parent" --no-git
SP=$(jqs .id)
[ "$(jqs .parent_id)" = "null" ] || fail "project create: default parent_id must be null"

# --parent takes an id...
run 0 "$MESA" project create "Child" --no-git --parent "$SP"
SC=$(jqs .id)
[ "$(jqs .parent_id)" = "$SP" ] || fail "project create --parent <id>: parent_id"
# ...or a name.
run 0 "$MESA" project create "Grandchild" --no-git --parent "Child"
SG=$(jqs .id)
[ "$(jqs .parent_id)" = "$SC" ] || fail "project create --parent <name>: parent_id"
ok "project create --parent: accepts an id or a name, nests 3 deep"

# `list` carries parent_id, and the array stays flat and in sort_order.
run 0 "$MESA" project list
[ "$(jqs 'map(select(.id == '"$SG"')) | .[0].parent_id')" = "$SC" ] ||
  fail "project list: rows must carry parent_id"
[ "$(jqs 'map(select(.id == '"$SP"' or .id == '"$SC"' or .id == '"$SG"')) | map(.id) | join(",")')" = "$SP,$SC,$SG" ] ||
  fail "project list: a new child must sort last among its siblings"
ok "project list: flat array carrying parent_id, child sorts last"

# reparent by name, then detach with the empty string
run 0 "$MESA" project update "$SG" --parent "Parent"
[ "$(jqs .parent_id)" = "$SP" ] || fail "project update --parent: reparent"
run 0 "$MESA" project update "Grandchild" --parent ""
[ "$(jqs .parent_id)" = "null" ] || fail 'project update --parent "": must detach'
run 0 "$MESA" project update "$SG" --parent "$SC"
ok "project update --parent: reparents by name and detaches on \"\""

# cycles are `cycle` (exit 1), an unknown parent `validation`, an ambiguous or
# missing name resolves through the shared project resolver.
run 1 "$MESA" project update "$SP" --parent "$SP"
[ "$(jqe .error.code)" = "cycle" ] || fail "self-parent: error.code must be cycle"
run 1 "$MESA" project update "$SP" --parent "$SG"
[ "$(jqe .error.code)" = "cycle" ] || fail "deep cycle: error.code must be cycle"
run 1 "$MESA" project update "$SP" --parent 999999
[ "$(jqe .error.code)" = "not_found" ] || fail "unknown parent id: error.code"
run 1 "$MESA" project create "Orphan" --no-git --parent "no such project"
[ "$(jqe .error.code)" = "not_found" ] || fail "unknown parent name: error.code"
ok "project --parent: cycle/not_found, exit 1"

# `parent_id` is bounded, so --quiet keeps it (only free text is dropped).
run 0 "$MESA" project show "$SC" --quiet
[ "$(jqs .parent_id)" = "$SP" ] || fail "project show --quiet: must keep parent_id"
[ "$(jqs 'has("description")')" = "false" ] || fail "project show --quiet: description dropped"
ok "project --quiet: keeps parent_id, drops description"

# archiving the parent hides the WHOLE subtree from unscoped reads...
run 0 "$MESA" task create "$SG" "grandchild work"
SGT=$(jqs .id)
run 0 "$MESA" project archive "$SP"
run 0 "$MESA" project list
[ "$(jqs "any(.[]; .id == $SC or .id == $SG)")" = "false" ] ||
  fail "archive cascade: descendants must vanish from project list"
run 0 "$MESA" task list
[ "$(jqs "any(.[]; .id == $SGT)")" = "false" ] ||
  fail "archive cascade: a descendant's tasks must vanish from unscoped task list"
# ...without writing a single descendant row...
run 0 "$MESA" project show "$SG"
[ "$(jqs .archived)" = "false" ] ||
  fail "archive cascade: a descendant's own archived flag must stay false"
# ...and every scoped read is unaffected.
run 0 "$MESA" task list --project "$SG"
[ "$(jqs 'length')" = "1" ] || fail "archive cascade: scoped read must be unaffected"
run 0 "$MESA" project list --include-archived
[ "$(jqs "any(.[]; .id == $SG)")" = "true" ] ||
  fail "archive cascade: --include-archived must still return everything"
run 0 "$MESA" project unarchive "$SP"
run 0 "$MESA" project list
[ "$(jqs "any(.[]; .id == $SG)")" = "true" ] ||
  fail "unarchive: one call must restore the subtree"
ok "archive cascades to descendants for unscoped reads only, no per-child write"

# deleting the parent destroys the subtree, and the echo carries every row
run 0 "$MESA" project delete "$SP"
[ "$(jqs .project.id)" = "$SP" ] || fail "subtree delete: root echoed"
[ "$(jqs '.subprojects | map(.id) | join(",")')" = "$SC,$SG" ] ||
  fail "subtree delete: subprojects echoed depth-first"
[ "$(jqs "any(.tasks[]; .id == $SGT)")" = "true" ] ||
  fail "subtree delete: a descendant's tasks must be echoed"
run 1 "$MESA" project show "$SG"
[ "$(jqe .error.code)" = "not_found" ] || fail "subtree delete: descendant must be gone"
ok "project delete: cascades the subtree and echoes every destroyed row"

# a leaf delete is unchanged apart from an empty `subprojects`
run 0 "$MESA" project create "Leaf" --no-git
SL=$(jqs .id)
run 0 "$MESA" project delete "$SL" --quiet
[ "$(jqs '.subprojects | length')" = "0" ] || fail "leaf delete: subprojects must be []"
[ "$(jqs 'has("project") and has("subprojects") and has("tasks")')" = "true" ] ||
  fail "delete --quiet: composite key structure must be unchanged"
[ "$(jqs '.project | has("description")')" = "false" ] ||
  fail "delete --quiet: members must be compacted"
ok "project delete --quiet: same keys, compacted members, empty subprojects on a leaf"

# ---- delete ----
run 0 "$MESA" task delete "$T3"
[ "$(jqs type)" = "array" ] || fail "task delete: bare array of destroyed records"
[ "$(jqs length)" = "2" ] || fail "task delete: task + cascaded subtask"
[ "$(jqs '.[0].id')" = "$T3" ] || fail "task delete: deleted task first"
[ "$(jqs "any(.[]; .id == $T4)")" = "true" ] || fail "task delete: subtask included"
[ "$(jqs 'all(.[]; has("blocked"))')" = "true" ] || fail "task delete: blocked present on records"
ok "task delete: echoes full destroyed records (cascade)"

run 0 "$MESA" project delete "$P"
[ "$(jqs .project.id)" = "$P" ] || fail "project delete: project echoed"
[ "$(jqs '.tasks | length')" = "2" ] || fail "project delete: cascaded tasks echoed"
ok "project delete: echoes project plus cascaded tasks"

run 1 "$MESA" project show "$P"
[ "$(jqe .error.code)" = "not_found" ] || fail "deleted project: error.code"
ok "deleted project is gone: exit 1, code=not_found"

# ---- backup ----
run 0 "$MESA" backup "$TMP/snap.db"
[ -f "$TMP/snap.db" ] || fail "backup: snapshot file missing"
MESA_DB="$TMP/snap.db" run 0 "$MESA" project list
[ "$(jqs length)" = "1" ] || fail "backup: snapshot project count"
[ "$(jqs '.[0].id')" = "$P2" ] || fail "backup: snapshot contents"
ok "backup: VACUUM INTO snapshot readable via MESA_DB"

# Relative destinations resolve against a temp cwd, so nothing lands in the repo.
BIN="$PWD/$MESA"
BK="$TMP/bk"
mkdir "$BK"
pushd "$BK" >/dev/null
run 1 "$BIN" backup "  "
[ "$(jqe .error.code)" = "validation" ] || fail "backup blank: error.code"
[ -z "$(ls -A)" ] || fail "backup blank: created a file"
run 0 "$BIN" backup snap.db
[ -f snap.db ] || fail "backup bare name: snapshot missing"
[ "$(jqs .backed_up_to)" = "snap.db" ] || fail "backup bare name: output"
echo keep >taken.db
run 1 "$BIN" backup taken.db
[ "$(jqe .error.code)" = "conflict" ] || fail "backup existing: error.code"
[[ "$(jqe .error.message)" == *taken.db* ]] || fail "backup existing: path not named"
[ "$(cat taken.db)" = "keep" ] || fail "backup existing: file changed"
run 1 "$BIN" backup .
[ "$(jqe .error.code)" = "validation" ] || fail "backup directory: error.code"
[[ "$(jqe .error.message)" == *"directory: ."* ]] || fail "backup directory: path not named"
run 1 "$BIN" backup nope/s.db
[ "$(jqe .error.code)" = "validation" ] || fail "backup missing parent: error.code"
[[ "$(jqe .error.message)" == *nope* ]] || fail "backup missing parent: parent not named"
[ ! -e nope ] || fail "backup missing parent: created a directory"
popd >/dev/null
ok "backup: blank, existing, directory and missing-parent destinations are refused by name"

# ---- forgiving CLI (mesa task 1513) ----
PF=$("$MESA" project create forgiving --no-git | jq -r .id)

# `title` is an output-only alias of the derived `name`, on every task shape.
run 0 "$MESA" task create "$PF" "Alias check"
[ "$(jqs '.title')" = "Alias check" ] && [ "$(jqs '.title == .name')" = "true" ] ||
  fail "task create: title must equal name"
TF=$(jqs .id)
run 0 "$MESA" task show "$TF"
[ "$(jqs '.title == .name and (.description | length > 0)')" = "true" ] || fail "task show: title"
run 0 "$MESA" task show "$TF" --quiet
[ "$(jqs '.title == .name')" = "true" ] || fail "task show --quiet: title"
run 0 "$MESA" task list "$PF"
[ "$(jqs '.[0] | has("title")')" = "false" ] || fail "task list: rows must not carry the title alias"
ok "task JSON carries title == name (full, quiet); list rows drop it (naru task 3187)"

# Positional NAME plus --description BODY: name is the derived first line.
run 0 "$MESA" task create "$PF" "Named task" --description "The body text."
[ "$(jqs .name)" = "Named task" ] || fail "name + --description: name"
[ "$(jqs .description)" = $'Named task\n\nThe body text.' ] || fail "name + --description: stored description"
printf 'From a file.\n' >"$TMP/body.txt"
run 0 "$MESA" task create "$PF" "File named" --description-file "$TMP/body.txt"
[ "$(jqs .description)" = $'File named\n\nFrom a file.' ] || fail "name + --description-file: description"
run 2 "$MESA" task create "$PF" --description a --description-file "$TMP/body.txt"
run 0 "$MESA" task create "$PF" --description "Flag only"
[ "$(jqs .description)" = "Flag only" ] || fail "--description alone unchanged"
ok "task create: NAME + --description/--description-file stores NAME\\n\\nBODY"

# A clap usage error carries did_you_mean when clap can suggest a fix.
run 2 "$MESA" task list --stauts todo
[ "$(jqe .error.code)" = "usage" ] || fail "typo'd flag: code"
[ "$(jqe .error.did_you_mean)" = "naru task list --status todo" ] ||
  fail "typo'd flag: did_you_mean was $(jqe .error.did_you_mean)"
run 2 "$MESA" taks list
[ "$(jqe '.error.did_you_mean')" = "naru task list" ] || fail "typo'd subcommand: did_you_mean"
run 2 "$MESA" task creat "$PF" x
[ "$(jqe .error.did_you_mean)" = "naru task create $PF x" ] ||
  fail "several candidates: the closest wins, got $(jqe .error.did_you_mean)"
run 0 "$MESA" task create "$PF" "Empty body" --description "  "
[ "$(jqs .description)" = "Empty body" ] || fail "empty body: name alone"
run 0 "$MESA" task create "$PF" --description "Only body"
run 2 "$MESA" task show
[ "$(jqe '.error | has("did_you_mean")')" = "false" ] || fail "no suggestion: key must be omitted"
ok "usage errors: did_you_mean on a typo'd flag/subcommand, omitted otherwise, exit 2"

# ---- task notes (naru task 1724): append-only, shown by `task show`, cascaded ----
run 0 "$MESA" task create "$PF" "Noted task"
NT=$(jqs .id)
run 0 "$MESA" task show "$NT"
[ "$(jqs '.notes | length')" = "0" ] || fail "task show: notes starts empty"
run 0 "$MESA" task note "$NT" first note --not-a-flag
[ "$(jqs .body)" = "first note --not-a-flag" ] || fail "task note: body"
[ "$(jqs .session)" = "null" ] || fail "task note: no session without the env"
CLAUDE_CODE_SESSION_ID=sess-9 run 0 "$MESA" task note "$NT" second
[ "$(jqs .session)" = "sess-9" ] || fail "task note: session from CLAUDE_CODE_SESSION_ID"
run 0 "$MESA" task note "$NT" --quiet third
[ "$(jqs 'has("body")')" = "false" ] || fail "task note --quiet drops body"
printf 'from a file\n' >"$TMP/note.txt"
run 0 "$MESA" task note "$NT" --file "$TMP/note.txt"
[ "$(jqs .body)" = 'from a file' ] || fail "task note --file: body"
run 0 "$MESA" task show "$NT"
[ "$(jqs '.notes | map(.body) | .[0:3] | join("|")')" = "first note --not-a-flag|second|third" ] ||
  fail "task show: notes oldest first"
[ "$(jqs .description)" = "Noted task" ] || fail "task note leaves the description alone"
run 0 "$MESA" task show "$NT" --quiet
[ "$(jqs 'has("notes")')" = "false" ] || fail "task show --quiet omits notes"
run 0 "$MESA" task list "$PF"
[ "$(jqs '.[0] | has("notes")')" = "false" ] || fail "task list carries no notes"
run 1 "$MESA" task note "$NT" "   "
[ "$(jqe .error.code)" = "validation" ] || fail "blank note: validation"
run 1 "$MESA" task note 999999 hello
[ "$(jqe .error.code)" = "not_found" ] || fail "note on unknown task: not_found"
run 0 "$MESA" task delete "$NT"
[ "$(sqlite3 "$MESA_DB" 'SELECT COUNT(*) FROM task_notes')" = "0" ] || fail "delete task cascades its notes"
ok "task note: append, session env, quiet, show lists oldest first, validation, cascade"

# ---- task move (naru task 2729): whole subtree, refusals, history note ----
run 0 "$MESA" project create "Move source" --no-git
MSRC=$(jqs .id)
run 0 "$MESA" project create "Move dest" --no-git
MDST=$(jqs .id)
run 0 "$MESA" task create "$MSRC" "Move root"
MR=$(jqs .id)
run 0 "$MESA" task create "$MSRC" "Move child" --parent "$MR"
MC=$(jqs .id)
run 1 "$MESA" task move "$MC" --project "$MDST"
[ "$(jqe .error.code)" = "validation" ] || fail "move a subtask: validation"
run 0 "$MESA" task claim "$MC" --owner sess-m
run 1 "$MESA" task move "$MR" --project "$MDST"
[ "$(jqe .error.code)" = "conflict" ] || fail "move with an in_progress subtask: conflict"
run 0 "$MESA" task update "$MC" --status todo
run 1 "$MESA" task move "$MR" --project "No such project"
[ "$(jqe .error.code)" = "not_found" ] || fail "move to an unknown project: not_found"
run 0 "$MESA" task move "$MR" --project "move dest"
[ "$(jqs .project_id)" = "$MDST" ] || fail "task move: root project_id"
run 0 "$MESA" task show "$MR"
[ "$(jqs '.notes[-1].body')" = "moved from project \"Move source\" (id $MSRC) to project \"Move dest\" (id $MDST)" ] ||
  fail "task move: history note on the root"
run 0 "$MESA" task show "$MC"
[ "$(jqs .project_id)" = "$MDST" ] && [ "$(jqs .parent_id)" = "$MR" ] || fail "task move: subtask follows its parent"
run 0 "$MESA" task move "$MR" --project "$MDST" --quiet
[ "$(jqs 'has("description")')" = "false" ] || fail "task move --quiet: compact projection"
ok "task move: subtree moves, subtask/in_progress/unknown refused, history note, --quiet"

# ---- plugins (naru task 3023): approvals with no serve running ----
# A throwaway home with one installed plugin. No serve holds the host lock, so
# the CLI works on the db directly and never starts anything.
PH="$TMP/plugin-home"
mkdir -p "$PH/plugins/demo"
cat > "$PH/plugins/demo/naru-plugin.json" <<'JSON'
{"id":"demo","name":"Demo","version":"1.0.0","protocol":1,"entry":["./demo"],"permissions":["tasks.read","projects.read"]}
JSON
mkdir -p "$PH/plugins/broken" && echo '{' > "$PH/plugins/broken/naru-plugin.json"
run 0 env NARU_HOME="$PH" "$MESA" plugin list
[ "$(jqs 'map(.id) | join(",")')" = "cc-dashboard,broken,demo" ] || fail "plugin list: the bundled cc-dashboard and both installed plugins listed, got $STDOUT"
[ "$(jqs '.[] | select(.id=="demo") | .status')" = "needs_approval" ] || fail "plugin list: a new plugin needs approval"
[ "$(jqs '.[] | select(.id=="demo") | .approved')" = "false" ] || fail "plugin list: approved false"
[ "$(jqs '.[] | select(.id=="demo") | .new_permissions | join(",")')" = "projects.read,tasks.read" ] || fail "plugin list: new_permissions"
[ "$(jqs '.[] | select(.id=="broken") | .status')" = "invalid" ] || fail "plugin list: broken manifest is invalid"
run 1 env NARU_HOME="$PH" "$MESA" plugin approve broken
[ "$(jqe .error.code)" = "validation" ] || fail "plugin approve invalid: validation"
run 1 env NARU_HOME="$PH" "$MESA" plugin approve nope
[ "$(jqe .error.code)" = "not_found" ] || fail "plugin approve unknown: not_found"
run 0 env NARU_HOME="$PH" "$MESA" plugin approve demo
[ "$(jqs .status)" = "not_running" ] && [ "$(jqs .approved)" = "true" ] || fail "plugin approve: approved, not running (no serve), got $STDOUT"
run 0 env NARU_HOME="$PH" "$MESA" plugin disable demo
[ "$(jqs .status)" = "disabled" ] || fail "plugin disable"
run 0 env NARU_HOME="$PH" "$MESA" plugin enable demo
run 0 env NARU_HOME="$PH" "$MESA" plugin show demo
[ "$(jqs '.approved_permissions | join(",")')" = "projects.read,tasks.read" ] || fail "plugin show: approved_permissions"
run 0 env NARU_HOME="$PH" "$MESA" plugin revoke demo
[ "$(jqs .status)" = "needs_approval" ] || fail "plugin revoke: needs approval again"
run 1 env NARU_HOME="$PH" "$MESA" plugin restart demo
[ "$(jqe .error.code)" = "unavailable" ] || fail "plugin restart with no serve: unavailable"
run 0 env NARU_HOME="$PH" "$MESA" plugin rescan
[ "$(jqs length)" = "3" ] || fail "plugin rescan with no serve is the list (bundled cc-dashboard + 2)"
ok "plugin: list/show/approve/revoke/disable/enable/rescan with no serve, invalid and unknown refused, restart unavailable"

# A reader that closed stdout early (`| head -c 10`) is a quiet exit 0, never
# a Rust panic (naru task 3155). Stdout is a pipe whose read end is already
# closed, so every write fails with EPIPE — no race with the reader.
# `task list --all`: the bare list's hidden-closed-tasks note is stderr (naru task 3187).
for args in "task list --all" "inbox list" "run list" "workflow list" "project list"; do
  # shellcheck disable=SC2086
  python3 -c 'import os,subprocess,sys
r, w = os.pipe(); os.close(r)
p = subprocess.run(sys.argv[1:], stdout=w, stderr=subprocess.PIPE)
sys.stderr.write(p.stderr.decode()); sys.exit(p.returncode)' "$MESA" $args 2>"$TMP/epipe" ||
    fail "$args to a closed pipe: exit $? (stderr: $(cat "$TMP/epipe"))"
  [ ! -s "$TMP/epipe" ] || fail "$args to a closed pipe: stderr not empty: $(cat "$TMP/epipe")"
done
ok "closed stdout: task/inbox/run/workflow/project list exit 0 with empty stderr"

echo "all $CHECKS checks passed"
