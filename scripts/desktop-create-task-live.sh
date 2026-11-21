#!/usr/bin/env bash
# Live check of the native desktop app's create-task form (naru task 2913,
# docs/desktop.md). macOS only, needs loki, jq and a display. Runs in parallel
# with other worktrees' runs: own NARU_DEV_DIR/NARU_DEV_PORT, input serialized
# by desktop-live-lib.sh.
#
# Launches its OWN debug app on a throwaway home (never the real install, nor
# the dev db), seeds one project with one task, then asserts:
#   - the tab row's `project-add-task` opens the form (`create-task`) over the
#     board, which stays on the Board tab;
#   - typing a description, choosing high and tags, then
#     `create-task-submit-todo` lands a todo task with that priority and those
#     tags in `naru task show` within 2 s, closes the form and draws its card;
#   - `create-task-submit` lands a backlog task within 2 s;
#   - Escape closes the form without creating anything;
#   - `create-task-attach` opens the open panel and the picked file stages as a
#     chip; a PNG on the system clipboard pasted with cmd+v stages as a second
#     (`pasted-<ms>.png`; the person's clipboard text is saved and restored,
#     and the paste step is skipped if it holds an image or files);
#     `create-task-submit` then lands both in `naru attachment list`, with
#     the pasted one typed image/png. `NARU_CREATE_TASK_SHOT=<png>` saves a
#     screenshot of the form with the chips.
# Builds the debug app and CLI first. Removes everything it made on exit.
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-create-task-live: skipped (macOS only)"; exit 0; fi
fail() { echo "FAIL: $*" >&2; exit 1; }
. "$(dirname "$0")/desktop-live-lib.sh"

root="$(cd "$(dirname "$0")/.." && pwd)"
T=$(mktemp -d "${TMPDIR:-/tmp}/desktop-create-task-live.XXXXXX")
APP=""
# restore: puts the person's saved clipboard text back (step 4).
restore() { if [ -s "$CLIP_PREV" ]; then pbcopy <"$CLIP_PREV"; else osascript -e 'set the clipboard to ""'; fi; }
CLIP_SAVED="" CLIP_PREV=""
cleanup() {
  [ -z "$CLIP_SAVED" ] || restore
  [ -n "$APP" ] && kill "$APP" 2>/dev/null
  rm -rf "${T:?}"
  true
}
trap cleanup EXIT

mkdir -p "$T/home" "$T/tree"
export NARU_HOME="$T/home" NARU_DB="$T/home/naru.db" NARU_CC_PROJECTS_DIR="$T/tree"
export NARU_KB_DIR="$T/home/kb" NARU_CONFIG_FILE="$T/home/config.json" NARU_HOOKS_FILE="$T/home/hooks.json"
export NARU_SERVE_URL="http://127.0.0.1:$PORT"

(cd "$root" && cargo build --quiet --bin naru && cargo build --quiet -p naru-desktop)
naru() { "$root/target/debug/naru" "$@"; }

project=$(naru project create "desktop-create-task-live $$" --no-git | jq -r '.id')
naru task create "already here" --project "$project" >/dev/null
count() { naru task list --project "$project" | jq 'length'; }

"$root/target/debug/naru-desktop" >"$T/app.log" 2>&1 &
APP=$!
W=""
for _ in $(seq 1 40); do
  W=$(loki windows --title Naru --pid "$APP" -f json 2>/dev/null | jq -r '.[0].window_id // empty')
  [ -n "$W" ] && break
  sleep 0.5
done
[ -n "$W" ] || fail "no window titled Naru for pid $APP (log: $(tail -3 "$T/app.log"))"
PID=$APP
desktop_place "$APP"
loki tree "$W" --depth 1 -f json >/dev/null   # the throwaway query
sleep 1

has_element() { [ -n "$(loki find "$W" --id "$1" -f json | jq -r '.[0].identifier // empty')" ]; }
no_element() { ! has_element "$1"; }
# click <ax id>: waits up to 5 s for the element, then clicks it.
click() {
  for _ in 1 2 3 4 5 6 7 8 9 10; do
    if has_element "$1"; then
      loki click-element "$W" --id "$1" >/dev/null && return 0
    fi
    sleep 0.5
  done
  fail "no element $1"
}
label() { loki find "$W" --id "$1" -f json | jq -r '.[0].title // empty'; }
label_is() { [ "$(label "$1")" = "$2" ]; }
# wait_for <seconds> <what> <command...>: polls every 0.25 s.
wait_for() {
  local secs=$1 what=$2; shift 2
  local n=$((secs * 4))
  for _ in $(seq "$n"); do
    "$@" && return 0
    sleep 0.25
  done
  fail "$what (not within ${secs} s)"
}
# task_with <description>: the task's JSON, empty while there is none.
task_with() { naru task list --project "$project" | jq -c --arg d "$1" '[.[] | select(.name == $d)][0] // empty'; }
exists() { [ -n "$(task_with "$1")" ]; }

click "nav-project-$project"
wait_for 5 "screen-title to read the project" label_is screen-title "desktop-create-task-live $$"

# 1. Create + send to queued, high, two tags.
click project-add-task
wait_for 5 "the form to open" has_element create-task
label_is project-tab-board "Board (selected)" || fail "project-tab-board reads '$(label project-tab-board)' under the form"
echo "ok: Add task opens the form over the board"
click create-task-description
desc="Made in the app $$"
loki type --window "$W" "$desc" >/dev/null
click create-task-priority-high
click create-task-tags
loki type --window "$W" "alpha, beta" >/dev/null
click create-task-submit-todo
wait_for 2 "the queued task in naru task list" exists "$desc"
id=$(task_with "$desc" | jq -r '.id')
shown=$(naru task show "$id")
[ "$(jq -r '.status' <<<"$shown")" = todo ] || fail "task $id is $(jq -r '.status' <<<"$shown"), want todo"
[ "$(jq -r '.priority' <<<"$shown")" = high ] || fail "task $id is $(jq -r '.priority' <<<"$shown"), want high"
[ "$(jq -c '.tags' <<<"$shown")" = '["alpha","beta"]' ] || fail "task $id tags $(jq -c '.tags' <<<"$shown")"
wait_for 5 "the form to close" no_element create-task
wait_for 5 "the new card" has_element "task-card-$id"
echo "ok: create + send to queued landed task $id (todo, high, alpha/beta) and its card"

# 2. Create (backlog).
click project-add-task
wait_for 5 "the form to open again" has_element create-task
click create-task-description
desc2="Backlog from the app $$"
loki type --window "$W" "$desc2" >/dev/null
click create-task-submit
wait_for 2 "the backlog task in naru task list" exists "$desc2"
[ "$(task_with "$desc2" | jq -r '.status')" = backlog ] || fail "Create made a $(task_with "$desc2" | jq -r '.status') task"
wait_for 5 "the form to close" no_element create-task
echo "ok: create landed a backlog task"

# 3. Escape discards.
before=$(count)
click project-add-task
wait_for 5 "the form to open a third time" has_element create-task
click create-task-description
loki type --window "$W" "never saved" >/dev/null
loki key --window "$W" escape >/dev/null
wait_for 5 "escape to close the form" no_element create-task
[ "$(count)" = "$before" ] || fail "escape created a task"
echo "ok: escape closes the form without creating"

# 4. Staged attachments: a picked file and a pasted image upload after create.
# path_panel <path>: waits for the app's open panel, goes to <path> (Go to
# Folder) and confirms.
path_panel() {
  local panel=""
  for _ in $(seq 20); do
    panel=$(loki windows --pid "$APP" -f json | jq -r '[.[] | select(.title != "Naru")][0].window_id // empty')
    [ -n "$panel" ] && break
    sleep 0.25
  done
  [ -n "$panel" ] || fail "no open panel opened"
  sleep 0.5
  loki key cmd+shift+g >/dev/null
  sleep 1
  loki type "$1" >/dev/null
  sleep 0.7
  loki key return >/dev/null
  sleep 1
  loki key return >/dev/null
}
click project-add-task
wait_for 5 "the form to open for attachments" has_element create-task
click create-task-description
desc3="With attachments $$"
loki type --window "$W" "$desc3" >/dev/null
printf 'hello attachment\n' >"$T/notes.txt"
click create-task-attach
path_panel "$T/notes.txt"
wait_for 5 "the picked file to stage" has_element create-task-staged-0
echo "ok: the open panel staged notes.txt"

# A PNG on the system clipboard; the person's clipboard text is kept and put
# back. A clipboard holding an image or files cannot be restored: skip then.
pasted=""
if osascript -e 'clipboard info' | grep -Eq 'PNGf|TIFF|furl|JPEG'; then
  echo "skip: the clipboard holds an image or files; not pasting"
else
  prev="$T/clip.txt"
  pbpaste >"$prev" 2>/dev/null || true
  base64 -D >"$T/pixel.png" <<<'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGP4z8DwHwAFAAH/q842iQAAAABJRU5ErkJggg=='
  osascript -e "set the clipboard to (read (POSIX file \"$T/pixel.png\") as «class PNGf»)"
  click create-task-description
  loki key --window "$W" cmd+v >/dev/null
  # The app reads the clipboard when it handles the key, after loki returns,
  # so it is put back only once the chip shows (or on exit, by cleanup).
  CLIP_PREV="$prev"; CLIP_SAVED=1
  wait_for 5 "the pasted image to stage" has_element create-task-staged-1
  restore; CLIP_SAVED=""
  pasted=1
  echo "ok: cmd+v staged the clipboard image"
fi
if [ -n "${NARU_CREATE_TASK_SHOT:-}" ]; then
  loki screenshot --window "$W" -o "$NARU_CREATE_TASK_SHOT" >/dev/null
fi
click create-task-submit
wait_for 5 "the task with attachments" exists "$desc3"
id3=$(task_with "$desc3" | jq -r '.id')
want=1
[ -z "$pasted" ] || want=2
has_attachments() { [ "$(naru attachment list "$id3" | jq 'length')" = "$want" ]; }
wait_for 5 "$want attachment(s) on task $id3" has_attachments
list=$(naru attachment list "$id3")
[ "$(jq -r '[.[] | select(.filename == "notes.txt")] | length' <<<"$list")" = 1 ] || fail "notes.txt is not attached: $list"
if [ -n "$pasted" ]; then
  [ "$(jq -r '[.[] | select((.filename | test("^pasted-[0-9]+[.]png$")) and .content_type == "image/png")] | length' <<<"$list")" = 1 ] \
    || fail "no pasted-<ms>.png typed image/png: $list"
fi
wait_for 5 "the form to close" no_element create-task
echo "ok: the staged file${pasted:+ and the pasted image} landed on task $id3 (naru attachment list)"

echo "desktop-create-task-live: PASS"
