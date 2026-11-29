#!/usr/bin/env bash
# Old-vs-new comparison of the kb's automatic lookup (naru task 3090,
# docs/kb.md "Comparing old vs new kb"). Copies a pre-rework kb (KB_OLD) and
# the current kb (KB_NEW) into THROWAWAY kbs (both sources are only read), runs
# the fixed questions in scripts/kb-rework-compare/questions.json through the
# real `naru kb hook` on each copy REPEAT times (real `claude` haiku), and
# writes report.md + results.json with hit rate, rank, bytes and a verdict.
# Costs ~questions x 2 x REPEAT haiku calls.
#
#   scripts/kb-rework-compare.sh
# env: NARU_BIN (default target/release/naru), KB_OLD (default
#      ~/.naru/kb-backup-20261116), KB_NEW (default ~/.naru/kb), REPEAT
#      (default 3), JOBS (parallel lookups, default 6), EVAL_OUT (default a
#      fresh temp dir)
set -euo pipefail
cd "$(dirname "$0")/.."
BIN="${NARU_BIN:-$PWD/target/release/naru}"
[ -x "$BIN" ] || { echo "no binary at $BIN (scripts/build.sh)" >&2; exit 1; }
OLD_SRC="${KB_OLD:-$HOME/.naru/kb-backup-20261116}"
NEW_SRC="${KB_NEW:-$HOME/.naru/kb}"
OUT="${EVAL_OUT:-$(mktemp -d /tmp/kb-rework-compare.XXXXXX)}"
real() { python3 -I -c 'import os,sys; print(os.path.realpath(sys.argv[1]))' "$1"; }
# Never write inside the real kb: the scratch dir must not be, or sit in, it.
for guard in "$HOME/.naru/kb" "$HOME/.mesa/kb"; do
  g="$(real "$guard")"
  case "$(real "$OUT")/" in "$g/"*) echo "refusing: $OUT is inside the real kb ($guard)" >&2; exit 1 ;; esac
done
mkdir -p "$OUT"
unset MESA_KB_DIR MESA_DB NARU_KB_SKIP MESA_KB_SKIP
for side in old new; do
  if [ "$side" = old ]; then src="$OLD_SRC"; else src="$NEW_SRC"; fi
  [ -d "$src/topics" ] || { echo "no topics/ in $src" >&2; exit 1; }
  kb="$OUT/$side/kb"
  rm -rf "${OUT:?}/$side"
  mkdir -p "$kb" "$OUT/$side/home"
  for guard in "$HOME/.naru/kb" "$HOME/.mesa/kb"; do
    [ "$(real "$kb")" != "$(real "$guard")" ] || { echo "refusing: $kb is the real kb ($guard)" >&2; exit 1; }
  done
  cp -R "$src/topics" "$kb/topics"
  [ -f "$src/INDEX.md" ] && cp "$src/INDEX.md" "$kb/INDEX.md"
  [ -d "$src/vocab" ] && cp -R "$src/vocab" "$kb/vocab"
  [ -f "$src/sightings.jsonl" ] && cp "$src/sightings.jsonl" "$kb/sightings.jsonl"
  # Build the claim index first: the hook never waits for it, so parallel
  # lookups on a cold copy would answer empty (naru task 3048).
  NARU_HOME="$OUT/$side/home" NARU_KB_DIR="$kb" NARU_DB="$OUT/$side/eval.db" \
    "$BIN" kb claims --about naru > /dev/null
  [ -f "$kb/index.db" ] || { echo "no index.db in $kb after the warm-up" >&2; exit 1; }
  echo "$side: $src -> $kb ($(find "$kb/topics" -name '*.md' | wc -l | tr -d ' ') notes)"
done
exec python3 -I scripts/kb-rework-compare/run.py "$BIN" "$OUT" "$OLD_SRC" "$NEW_SRC" \
  "${REPEAT:-3}" "${JOBS:-6}" scripts/kb-rework-compare/questions.json
