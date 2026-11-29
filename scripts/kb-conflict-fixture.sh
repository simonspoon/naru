#!/usr/bin/env bash
# KB claims phase A gate (naru task 3047, docs/kb.md "`kb migrate-claims`").
# Copies the 25 notes of the 6 false-conflict groups from a kb copy into a
# THROWAWAY kb (never writes <kb-dir>), seeds the entity vocabulary, runs the
# real `naru kb migrate-claims` (real `claude` haiku, ~60-90 calls) and then
# `naru kb conflicts --candidates`, and prints:
#
#   contradicts=<n>   claim pairs that are a candidate left or a contradiction the
#                     migrate pass reported, each pair counted once
#   migrated=<n>      notes the migration rewrote (all 25 are needed)
#   fallback=<n>      of those, notes whose best answer dropped a sentence or a
#                     title-only detail, written with one more claim holding it
#                     verbatim (naru task 3076)
#   failed=<n>        notes it could not rewrite (0 is needed)
#   pass_failed=<n>   pass errors, cluster-step failures other than the
#                     session-kinds guard refusal, and label errors (0 is needed)
#   unmigrated=<n>    notes candidates left (clusters holding a note with no claim
#                     line); a single failed note forms no cluster, so see failed=
#
# then, per group, the claims of the notes the original paths became, and every
# supersedes chain per about (oldest -> newest, with values), so a person can
# grade the six expected outcomes. Its last line is the mechanical verdict:
# `GATE: met` and exit 0 only with contradicts=0, failed=0, pass_failed=0 and
# all notes migrated whole, else `GATE: NOT met` and exit 1 (the six groups are graded on top).
# The script lists paths and note ids only; note text never enters the repo.
#
#   scripts/kb-conflict-fixture.sh <kb-dir>
# env: NARU_BIN (default target/release/naru, else target/debug/naru),
#      FIXTURE_OUT (default a fresh temp dir; the run's files are kept there)
set -euo pipefail
cd "$(dirname "$0")/.."
REPO=$PWD
SRC="${1:?usage: scripts/kb-conflict-fixture.sh <kb-dir>}"
SRC=$(cd "$SRC" && pwd -P)
[ -d "$SRC/topics" ] || { echo "no topics/ in $SRC" >&2; exit 1; }
command -v jq >/dev/null || { echo "jq is required" >&2; exit 1; }
BIN="${NARU_BIN:-$REPO/target/release/naru}"
[ -x "$BIN" ] || BIN="$REPO/target/debug/naru"
[ -x "$BIN" ] || { echo "no naru binary (cargo build)" >&2; exit 1; }

OUT="${FIXTURE_OUT:-$(mktemp -d /tmp/kb-conflict-fixture.XXXXXX)}"
mkdir -p "$OUT/home"
# Drop inherited NARU_* / MESA_* vars: nothing here may reach a real kb, db or home.
unset $(env | sed -n 's/^\(NARU_[A-Za-z0-9_]*\)=.*/\1/p') $(env | sed -n 's/^\(MESA_[A-Za-z0-9_]*\)=.*/\1/p')
export NARU_KB_DIR="$OUT/kb" NARU_DB="$OUT/fixture.db" NARU_HOME="$OUT/home"
[ ! -e "$NARU_KB_DIR" ] || { echo "$NARU_KB_DIR already exists" >&2; exit 1; }
mkdir -p "$NARU_KB_DIR/topics"

# group|path|note id (the paths as of 2026-11-26; the id finds a note that moved)
NOTES='1|topics/testing/e2e-live-played-and-route-checks.md|132a383b-4212-4d4b-893c-4ec08a14df2e
1|topics/verification/e2e-live-reply-loudness-check.md|ed2afcea-b0aa-4fdd-8e01-5ca2abcb7069
1|topics/naru-audio/e2e-live-coexistence-rms-and-pkill.md|0ecdfacb-803d-4a9f-bcde-77413d15ed63
1|topics/audio/blackhole-routing-mute-checks.md|744e3a77-b804-4e2b-ab79-0d08b154404a
2|topics/naru-audio/ambient-wake-event-unhandled.md|e95721cc-b53e-49e9-b1b6-600456a9b305
2|topics/naru-audio/ambient-port-status.md|60679bc4-7b73-43c0-85c5-5f2285b29e5f
2|topics/agents/ambient-engine-removal-blockers.md|0c3faf9c-61f1-455c-bc74-59affdbcd286
2|topics/naru-audio/naru-audio-wake-test-config-dependence.md|89c6f150-e995-421a-a965-26ebcc9f7239
2|topics/naru-audio/wake-tests-live-config-override.md|49e4deba-fc00-41cb-8a17-f51b5a956136
2|topics/testing/wake-tests-live-config-fixture.md|9cde325a-4f6e-48d3-87f1-9a26ab56cdce
3|topics/agents/naru-live-idle-handoff.md|3d73564b-45ea-49fe-ae10-77038c52bca5
3|topics/naru-live/live-handoff-context-threshold.md|b25a8503-4376-494b-b888-b35e8a9254fd
3|topics/naru-live/live-handoff-threshold-config.md|e3ea7b07-8f9e-4a7f-9d21-63e925afc794
3|topics/naru-live/live-agent-idle-shutdown-race.md|86f65ca4-7731-436d-956c-5cd657d33f43
3|topics/agents/live-voice-session-cost-handoff.md|1eaece2a-65d4-4bec-aa05-25629ef940be
3|topics/agents/naru-live-warm-ping-fallback.md|f7f370a6-48ac-4aee-a701-995fd51be4b5
3|topics/naru/live-notebook-budget-1000-stale-spots.md|985bac21-b226-4244-bd20-d47f03c5b983
3|topics/naru-live/project-notebook-word-budget.md|94f2d06c-b201-4e8b-86f2-50e1cda69108
4|topics/agents/ambient-owner-voice-instance-scope.md|66e75822-c85b-442c-b80e-69c70af874cd
4|topics/agents/voice-guard-instance-ownership.md|23d098ff-3c20-4476-99da-175ab74facca
5|topics/agents/agent-messages-to-running-task.md|b3c4d10b-1a68-4807-9697-e2e9f021c7ab
5|topics/naru-tasks/task-edit-not-seen-by-running-agent.md|63e94671-fafe-45e2-b953-b6f670764eb4
6|topics/naru-mac/muted-hold-tap-test-preexisting-fail.md|ed56f560-2473-40c7-9d03-c2e6bd32b6b5
6|topics/naru-mac/naru-mac-muted-input-test.md|ca8ee80e-637f-4e6d-90e6-88c045672962
6|topics/naru-mac/naru-mac-test-device-dependent.md|36f32681-470f-4f4a-8fed-a9ebaa685638'

PATHS=()
: > "$OUT/groups.tsv"
: > "$OUT/ids.txt"
while IFS='|' read -r g p id; do
  if [ ! -f "$SRC/$p" ]; then
    # The note moved: find it by its id.
    found=$(grep -rl --include='*.md' "^id: $id\$" "$SRC/topics" | head -1 || true)
    [ -n "$found" ] || { echo "note $id ($p) is not in $SRC" >&2; exit 1; }
    p=${found#"$SRC"/}
    echo "moved: $id is now $p"
  fi
  mkdir -p "$NARU_KB_DIR/$(dirname "$p")"
  cp "$SRC/$p" "$NARU_KB_DIR/$p"
  PATHS+=("$p")
  printf '%s\t%s\t%s\n' "$g" "$p" "$id" >> "$OUT/groups.tsv"
  echo "$id" >> "$OUT/ids.txt"
done <<< "$NOTES"
# The notes' own history (sightings), so `from` is the day each was first seen.
if [ -f "$SRC/sightings.jsonl" ]; then
  jq -c --rawfile ids "$OUT/ids.txt" 'select(.note as $n | ($ids | split("\n")) | index($n))' "$SRC/sightings.jsonl" > "$NARU_KB_DIR/sightings.jsonl" || true
fi
echo "kb: $NARU_KB_DIR (${#PATHS[@]} notes)  bin: $BIN  out: $OUT"

"$BIN" kb vocab seed --repo "$REPO" > "$OUT/seed.json"
echo "vocab: $(jq -c '{added,total}' "$OUT/seed.json")"
"$BIN" kb migrate-claims --paths "${PATHS[@]}" > "$OUT/migrate.json"
jq -c '{backup, migrated: (.migrated|length), skipped: (.skipped|length), failed, model_calls, labels: (.labels|length)}' "$OUT/migrate.json"
"$BIN" kb conflicts --candidates > "$OUT/candidates.json"

PAIRS=$(jq '[.[] | select(.kind == "claims")] | length' "$OUT/candidates.json")
REPORTED=$(jq '.contradicts | length' "$OUT/migrate.json")
CONTRADICTS=$(jq -n --slurpfile c "$OUT/candidates.json" --slurpfile m "$OUT/migrate.json" \
  '[($c[0][] | select(.kind == "claims") | [.claims[0].id, .claims[1].id]), ($m[0].contradicts[] | [.a, .b])] | map(sort) | unique | length')
MIGRATED=$(jq '.migrated | length' "$OUT/migrate.json")
FAILED=$(jq '.failed | length' "$OUT/migrate.json")
FALLBACK=$(jq '[.migrated[] | select(.fallback)] | length' "$OUT/migrate.json")
# The one cluster failure that is a guard refusing a relation on purpose
# (src/core/kb/cluster.rs `apply`); any other is a failure, rule or not.
GUARD="the claims hold in different session kinds"
PASS_FAILED=$(jq --arg g "$GUARD" '(.errors | length) + ([.clusters[]?.failed[]? | select(.error != $g)] | length) + ([.labels[]? | select(.error != null)] | length)' "$OUT/migrate.json")
echo "contradicts=$CONTRADICTS   (claim pairs left: $PAIRS, reported by the migrate pass: $REPORTED)"
echo "migrated=$MIGRATED   (of ${#PATHS[@]})"
echo "fallback=$FALLBACK"
echo "failed=$FAILED"
echo "pass_failed=$PASS_FAILED"
echo "unmigrated=$(jq '[.[] | select(.kind == "notes")] | length' "$OUT/candidates.json")"
jq -r '.contradicts[]? | "  reported: ^\(.a) vs ^\(.b): \(.why)"' "$OUT/migrate.json"
jq -r '.[] | select(.kind == "claims") | "  left: \(.about) ^\(.claims[0].id) vs ^\(.claims[1].id)"' "$OUT/candidates.json"
jq -r '.failed[]? | "  FAILED: \(.path): \(.error)"' "$OUT/migrate.json"
jq -r '.migrated[] | select(.fallback) | "  FALLBACK: \(.path): kept verbatim \(.fallback | length)"' "$OUT/migrate.json"
jq -r '.errors[]? | "  PASS ERROR: \(.)"' "$OUT/migrate.json"
jq -r --arg g "$GUARD" '.clusters[]?.failed[]? | select(.error != $g) | "  CLUSTER FAILED: \(.a // .claim // "-") \(.b // "") \(.error)"' "$OUT/migrate.json"
jq -r '.labels[]? | select(.error != null) | "  LABEL FAILED: ^\(.a) vs ^\(.b): \(.error)"' "$OUT/migrate.json"

# Every claim of the kb, one array.
ENTITIES=$(grep -rhoE '\{about: [a-z0-9-]+' "$NARU_KB_DIR/topics" | sed 's/{about: //' | sort -u || true)
: > "$OUT/claims.ndjson"
for e in $ENTITIES; do
  "$BIN" kb claims --about "$e" | jq -c '.[]' >> "$OUT/claims.ndjson"
done
jq -s '.' "$OUT/claims.ndjson" > "$OUT/claims.json"
echo "claims: $(jq length "$OUT/claims.json") in $(echo "$ENTITIES" | wc -w | tr -d ' ') entities"

# The line a human reads for one claim.
FMT='def line: "  ^\(.id) [\(.status // "plain")] ctx=\([.ctx|to_entries[]|"\(.key)=\(.value|join(","))"]|join(" ")) from=\(.from // "?")\(if .until then " until=" + .until else "" end)\(if .links.supersedes then " supersedes=" + (.links.supersedes|map("^"+.)|join(",")) else "" end)\(if .links.refines then " refines=" + (.links.refines|map("^"+.)|join(",")) else "" end)\(if .links["same-as"] then " same-as=" + (.links["same-as"]|map("^"+.)|join(",")) else "" end) :: \(.text|gsub("\n";" ")|.[0:170])";'

echo
echo "== the six groups: each original note and the claims of the note(s) it became =="
for g in 1 2 3 4 5 6; do
  echo "--- group $g ---"
  while IFS=$'\t' read -r gg p id; do
    [ "$gg" = "$g" ] || continue
    res=$(jq -r --arg p "$p" '.migrated[] | select(.path == $p) | .paths | join(" ")' "$OUT/migrate.json")
    echo "note $p -> ${res:-NOT MIGRATED}"
    for r in $res; do
      echo " [$r]"
      jq -r --arg r "$r" "$FMT"' .[] | select(.note == $r) | line' "$OUT/claims.json"
    done
  done < "$OUT/groups.tsv"
done

echo
echo "== supersedes chains per about (oldest -> newest, with values) =="
jq -r "$FMT"'
  group_by(.about)[] | . as $cs | ($cs[0].about) as $about
  | ([$cs[] | select(.links.supersedes) | {new: .id, olds: .links.supersedes}]) as $edges
  | if ($edges | length) == 0 then empty else
      "about \($about)",
      ($edges[] | . as $e | "  chain: " + ([$e.olds[], $e.new] | map(. as $i | "^\($i) (" + ([$cs[] | select(.id == $i)][0].text // "?" | gsub("\n";" ") | .[0:70]) + ")") | join("  ->  ")))
    end' "$OUT/claims.json"

echo
echo "== claims per about (current claims first) =="
jq -r "$FMT"'
  group_by(.about)[] | (.[0].about) as $a | "about \($a)", (sort_by(.status != "current", .from)[] | line)' "$OUT/claims.json"
echo
echo "files kept in $OUT (migrate.json, candidates.json, claims.json, kb/)"
if [ "$CONTRADICTS" -eq 0 ] && [ "$FAILED" -eq 0 ] && [ "$PASS_FAILED" -eq 0 ] && [ "$MIGRATED" -eq "${#PATHS[@]}" ]; then
  echo "GATE: met (contradicts=0 failed=0 pass_failed=0 migrated=$MIGRATED); grade the six groups above"
else
  echo "GATE: NOT met (contradicts=$CONTRADICTS failed=$FAILED pass_failed=$PASS_FAILED fallback=$FALLBACK migrated=$MIGRATED of ${#PATHS[@]})"
  exit 1
fi
