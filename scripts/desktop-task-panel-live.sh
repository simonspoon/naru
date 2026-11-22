#!/usr/bin/env bash
# Live check of the native desktop app's task panel, board columns and
# project header against the web's TaskPanel / KanbanBoard / project heading
# (naru task 2990, docs/desktop.md). macOS only, needs loki and a display.
# Expects the app already running via scripts/dev-desktop.sh (the dev env,
# ~/.naru-dev). Own NARU_DEV_DIR/NARU_DEV_PORT, input serialized by
# desktop-live-lib.sh, as the other desktop-*-live.sh.
#
# Two throwaway projects (A, B) and a task in A. Asserts, each through the
# CLI's read of the db: the header's "no description — click to add" saves a
# description; the todo column's ▾ folds it into a strip and the strip
# unfolds it; Acceptance and Artifact save from their click-to-add lines;
# add note lands a note; add subtask lands a todo subtask of the task;
# delete task on that subtask arms, then confirm deletes it; the project
# chooser moves the task to B and the app follows to B's board. Both
# projects are deleted on exit. Every naru command carries the dev
# NARU_HOME/NARU_DB.
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-task-panel-live: skipped (macOS only)"; exit 0; fi
fail() {
  echo "FAIL: $*" >&2
  # NARU_LIVE_SHOT=<png>: the window as it was when the check failed.
  if [ -n "${NARU_LIVE_SHOT:-}" ] && [ -n "${W:-}" ]; then loki screenshot --window "$W" -o "$NARU_LIVE_SHOT" >/dev/null 2>&1 || true; fi
  exit 1
}

. "$(dirname "$0")/desktop-live-lib.sh"
naru_dev() { NARU_HOME="$DEV" NARU_DB="$DEV/naru.db" naru "$@"; }
PID=$(desktop_pid) || fail "naru-desktop is not running from $ROOT (scripts/dev-desktop.sh); or set NARU_DESKTOP_PID"
desktop_place "$PID"
W=$(loki windows --title Naru --pid "$PID" -f json | jq -r '.[0].window_id // empty')
[ -n "$W" ] || fail "no window titled Naru for pid $PID"

a=$(naru_dev project create "desktop-task-panel-live A $$" --no-git | jq -r '.id')
b=$(naru_dev project create "desktop-task-panel-live B $$" --no-git | jq -r '.id')
[ -n "$a" ] && [ -n "$b" ] || fail "could not create the throwaway projects"
trap 'naru_dev project delete "$a" >/dev/null 2>&1 || true; naru_dev project delete "$b" >/dev/null 2>&1 || true' EXIT
id=$(naru_dev task create "desktop-task-panel-live throwaway $$" --project "$a" --status todo | jq -r '.id')
[ -n "$id" ] || fail "could not create the throwaway task"
echo "ok: task $id in project $a (B is $b)"

loki tree "$W" --depth 1 -f json >/dev/null
sleep 1

has() { [ -n "$(loki find "$W" --id "$1" -f json | jq -r '.[0].identifier // empty')" ]; }
# reveal <ax id>: inside the task panel (which scrolls, and in a docked
# layout is shorter than its sections), wheel-scrolls it until the element
# is inside the panel's frame; a click on a clipped element lands on
# whatever is drawn there. A no-op outside the panel.
reveal() {
  local px py pw ph y h dy
  case "$1" in task-*) ;; *) return 0 ;; esac
  has task-panel || return 0
  for _ in $(seq 20); do
    read -r px py pw ph <<<"$(loki find "$W" --id task-panel -f json | jq -r '.[0].frame | "\(.x|floor) \(.y|floor) \(.width|floor) \(.height|floor)"')"
    read -r y h <<<"$(loki find "$W" --id "$1" -f json | jq -r '.[0].frame | "\(.y|floor) \(.height|floor)"')"
    if [ "$y" -ge $((py + 8)) ] && [ $((y + h)) -le $((py + ph - 8)) ]; then return 0; fi
    dy=$((y + h / 2 - py - ph / 2))
    loki wheel --window "$W" $((px + pw / 2)) $((py + ph / 2)) "0,$dy" >/dev/null
    sleep 0.2
  done
  fail "could not scroll $1 into the task panel"
}
# click <ax id>: waits up to 5 s for the element, then clicks it.
click() {
  for _ in 1 2 3 4 5 6 7 8 9 10; do
    if has "$1"; then reveal "$1"; loki click-element "$W" --id "$1" >/dev/null && return 0; fi
    sleep 0.5
  done
  fail "no element $1"
}
# type_into <ax id> <text>: clicks the field and types, holding the input
# lock across both so another run's input cannot land between them.
type_into() {
  ui_lock_hold || fail "no input lock"
  click "$1"
  loki type "$2" >/dev/null
  ui_lock_release
}
# gone <ax id>: waits up to 5 s for the element to go.
gone() {
  for _ in 1 2 3 4 5 6 7 8 9 10; do has "$1" || return 0; sleep 0.5; done
  fail "$1 still shown"
}
# poll <what> <want> <cmd…>: waits up to 3 s for the command to print want.
poll() {
  local what=$1 want=$2 got=""; shift 2
  for _ in 1 2 3 4 5 6; do
    got=$("$@" 2>/dev/null || true)
    [ "$got" = "$want" ] && return 0
    sleep 0.5
  done
  fail "$what reads '$got', want '$want'"
}
label() { loki find "$W" --id "$1" -f json | jq -r '.[0].title // empty'; }

click "nav-project-$a"
[ "$(label project-description)" = "no description — click to add" ] \
  || fail "project-description reads '$(label project-description)'"
click project-description
type_into project-description-input "described by the desktop"
click project-description-save
poll "the project's description" "described by the desktop" \
  sh -c "NARU_HOME='$DEV' NARU_DB='$DEV/naru.db' naru project show '$a' | jq -r '.description'"
echo "ok: the header description saved"

click board-collapse-todo
gone "task-card-$id"
case "$(label board-column-todo)" in
  "queued, 1 task, collapsed. Expand column") ;;
  *) fail "board-column-todo reads '$(label board-column-todo)'" ;;
esac
click board-column-todo
click "task-card-$id"
echo "ok: the todo column folded to a strip and back"

click task-acceptance
type_into task-acceptance-input "it works live"
click task-acceptance-save
poll "acceptance" "it works live" sh -c "NARU_HOME='$DEV' NARU_DB='$DEV/naru.db' naru task show '$id' | jq -r '.acceptance'"
click task-artifact
type_into task-artifact-input "abc123"
loki key return >/dev/null
poll "artifact" "abc123" sh -c "NARU_HOME='$DEV' NARU_DB='$DEV/naru.db' naru task show '$id' | jq -r '.artifact'"
echo "ok: acceptance and artifact saved in place"

type_into task-note-input "a note from the desktop"
click task-note-add
poll "the note" "a note from the desktop" sh -c "NARU_HOME='$DEV' NARU_DB='$DEV/naru.db' naru task show '$id' | jq -r '.notes[-1].body'"
echo "ok: the note landed"

type_into task-subtask-input "a subtask from the desktop"
click task-subtask-add
poll "the subtask" "todo" sh -c "NARU_HOME='$DEV' NARU_DB='$DEV/naru.db' naru task list --project '$a' | jq -r '[.[] | select(.parent_id == $id)][0].status'"
sub=$(naru_dev task list --project "$a" | jq -r "[.[] | select(.parent_id == $id)][0].id")
echo "ok: subtask $sub landed as todo"

click "task-subtask-$sub"
click task-delete
[ "$(label task-delete-message)" = "Deletes this task and 0 subtask(s)." ] \
  || fail "task-delete-message reads '$(label task-delete-message)'"
click task-delete-confirm
poll "the subtask's delete" "not_found" sh -c "NARU_HOME='$DEV' NARU_DB='$DEV/naru.db' naru task show '$sub' 2>&1 >/dev/null | jq -r '.error.code'"
gone task-panel
echo "ok: delete task armed, then deleted the subtask"

click "task-card-$id"
click task-project
click "task-project-$b"
poll "the task's project" "$b" sh -c "NARU_HOME='$DEV' NARU_DB='$DEV/naru.db' naru task show '$id' | jq -r '.project_id'"
for _ in 1 2 3 4 5 6 7 8 9 10; do
  has "task-panel" && [ "$(label nav-project-$b)" != "" ] && has "task-card-$id" && break
  sleep 0.5
done
has "task-card-$id" || fail "the task's card is not on B's board after the move"
echo "ok: the move landed in B and the app followed"
echo "desktop-task-panel-live: PASS"
