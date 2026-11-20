#!/usr/bin/env bash
# Visual audit of the native desktop app against the web UI (naru task 2939,
# crates/naru-desktop/VISUAL.md). Read-only on the code: it only takes
# screenshots. macOS only, needs loki, khora, jq, sips and a display. Expects
# the app already running via scripts/dev-desktop.sh (the dev env,
# ~/.naru-dev) and the dev serve on :7771 (scripts/dev-env.sh). Runs in
# parallel with other worktrees' runs: own NARU_DEV_DIR/NARU_DEV_PORT, input
# serialized by desktop-live-lib.sh. Never the real install: it refuses :7777.
#
# On one seeded throwaway project (tasks in four statuses, an artifact, a
# project workflow with two nodes, an inbox item) it shows each screen group
# in the native window (loki) and the same web route (khora headless, the
# viewport set to the native window's size at its pixel ratio, the same
# theme, the native one confirmed by its shade before the first
# shot), and writes a pair per shot:
#   <out>/dark/<shot>-native.png, <out>/dark/<shot>-web.png
# for every shot below, and the same for the light spot-check shots under
# <out>/light/. <out> is $NARU_AUDIT_OUT or $TMPDIR/naru-visual-audit;
# screenshots never go in the repo. The first shot of each group is the
# group's pair (VISUAL.md cites it); the `group--sub` shots are extras.
# The files, git and terminal groups (task 2952) run on a second throwaway
# project over a temp git repo (main.rs and README.md, two commits, one
# uncommitted edit). NARU_AUDIT_ONLY="files git terminal" takes only the
# named groups (images of the others already under <out> are kept).
# The theme in force before the run is put back, and the projects, the temp
# repo and the inbox item are deleted, on exit. Every naru command carries the dev
# NARU_HOME/NARU_DB.
set -euo pipefail

if [ "$(uname)" != Darwin ]; then echo "desktop-visual-audit: skipped (macOS only)"; exit 0; fi
fail() { echo "FAIL: $*" >&2; exit 1; }

. "$(dirname "$0")/desktop-live-lib.sh"
[ "$((10#$PORT))" != 7777 ] || fail "refusing port 7777 (the real install's)"
SERVE="http://127.0.0.1:$PORT"
OUT="${NARU_AUDIT_OUT:-${TMPDIR:-/tmp}/naru-visual-audit}"
SETTLE="${NARU_AUDIT_SETTLE:-1.5}"
naru_dev() { NARU_HOME="$DEV" NARU_DB="$DEV/naru.db" naru "$@"; }

PID=$(desktop_pid) || fail "naru-desktop is not running from $ROOT (scripts/dev-desktop.sh); or set NARU_DESKTOP_PID"
desktop_place "$PID"
W=$(loki windows --title Naru --pid "$PID" -f json | jq -r '.[0].window_id // empty')
[ -n "$W" ] || fail "no window titled Naru for pid $PID"
curl -fsS "$SERVE/api/projects" >/dev/null || fail "dev serve is not answering at $SERVE"
# Frontmost: a window covered by another (several dev instances open at the
# same frame) is not repainted on a data change, and its AX tree can be empty.
# Under the input lock: activating an app is input to another run.
ui_lock_hold
osascript -e "tell application \"System Events\" to set frontmost of (first process whose unix id is $PID) to true" >/dev/null ||
  fail "could not bring pid $PID to the front"
ui_lock_release

# The web viewport is the native window's size (points) at its pixel ratio,
# so both images of a pair have the same pixel size.
read -r WW WH < <(loki windows --pid "$PID" -f json | jq -r --argjson w "$W" '.[] | select(.window_id == $w) | .frame | "\(.width | floor) \(.height | floor)"') || fail "no frame for window $W"
mkdir -p "$OUT"
loki screenshot --window "$W" -o "$OUT/.probe.png" >/dev/null
px=$(sips -g pixelWidth "$OUT/.probe.png" | awk '/pixelWidth/ {print $2}')
DPR=$(( (px + WW / 2) / WW ))
[ "$DPR" -ge 1 ] || DPR=1
rm -f "$OUT/.probe.png"

prev_theme=$(jq -r '.appearance.theme // "system"' "$DEV/config.json" 2>/dev/null || echo system)
[ -n "$prev_theme" ] || prev_theme=system
project=""
inbox=""
gproject=""
tmp=""
S=""
# want <group>: whether NARU_AUDIT_ONLY (unset = every group) names it.
want() {
  [ -z "${NARU_AUDIT_ONLY:-}" ] && return 0
  case " $NARU_AUDIT_ONLY " in *" $1 "*) return 0 ;; esac
  return 1
}
cleanup() {
  [ -n "$S" ] && khora kill "$S" >/dev/null 2>&1
  [ -n "$inbox" ] && naru_dev inbox delete "$inbox" >/dev/null 2>&1
  [ -n "$project" ] && naru_dev project delete "$project" >/dev/null 2>&1
  [ -n "$gproject" ] && naru_dev project delete "$gproject" >/dev/null 2>&1
  [ -n "$tmp" ] && rm -rf "${tmp:?}"
  naru_dev theme use "$prev_theme" >/dev/null 2>&1
  true
}
trap cleanup EXIT

# --- Seed ----------------------------------------------------------------------
name="Visual audit $$"
project=$(naru_dev project create "$name" --no-git | jq -r '.id')
[ -n "$project" ] || fail "could not create the throwaway project"
mk() { naru_dev task create "$1" --project "$project" "${@:2}" | jq -r '.id'; }
t_todo=$(mk $'Draft the onboarding checklist\n\nCover install, first project and the board.' --status todo --priority high --tags docs,ux)
mk "Wire the export button to the API" --status in_progress --priority medium --tags api >/dev/null
mk "Fix the flaky clock test" --status done --priority low >/dev/null
mk "Sketch the settings layout" --status backlog --priority low --tags ux >/dev/null
naru_dev task create "Write the checklist's first section" --project "$project" --parent "$t_todo" >/dev/null
naru_dev artifact create "$project" "Release notes" --content-type text/markdown --task "$t_todo" \
  --body $'# Release notes\n\n- **Board** cards show tags\n- Inbox items can be assigned\n\n```\nnaru task list\n```\n' >/dev/null
wf=$(naru_dev workflow create "visual-audit-$$" --project "$project" | jq -r '.id')
n1=$(naru_dev workflow node create "$wf" trigger "Start" | jq -r '.id')
n2=$(naru_dev workflow node create "$wf" cli "Say hello" --config '{"command":"echo hello"}' | jq -r '.id')
naru_dev workflow edge create "$wf" "$n1" "$n2" >/dev/null
inbox=$(naru_dev inbox add --task "$t_todo" --quiet "Visual audit: the board's tag chips look cramped on narrow windows" | jq -r '.id')
sid=$(naru_dev cc sessions --window all --limit 1 2>/dev/null | jq -r '.[0].session_id // empty' || true)
# The files/git/terminal groups: a temp repo with a Rust file rich enough for
# token colours, a markdown file, two commits and one uncommitted edit (plus an
# untracked file), and a project over it. The path is short, so the terminal's
# prompt does not wrap.
if want files || want git || want terminal; then
  tmp=$(mktemp -d /tmp/naru-audit.XXXXXX)
  repo="$tmp/repo"
  g() { git -C "$repo" -c user.name=t -c user.email=t@t -c commit.gpgsign=false "$@"; }
  mkdir -p "$repo"
  g init -q -b main
  cat > "$repo/main.rs" <<'RS'
//! A small tally of word lengths.
use std::collections::HashMap;

#[derive(Debug, Clone)]
struct Tally {
    counts: HashMap<usize, u32>,
    label: &'static str,
}

impl Tally {
    fn new(label: &'static str) -> Self {
        Tally { counts: HashMap::new(), label }
    }

    fn add(&mut self, word: &str) -> Option<u32> {
        let n = self.counts.entry(word.len()).or_insert(0);
        *n += 1;
        if word.is_empty() { None } else { Some(*n) }
    }
}

fn main() {
    let mut t = Tally::new("words");
    for w in "the quick brown fox".split(' ') {
        match t.add(w) {
            Some(n) if n > 1 => println!("{w}: seen {n} times"),
            _ => {}
        }
    }
    let pi: f64 = 3.14159; // not quite
    println!("{:?} {pi:.2} {}", t, 0x2a);
}
RS
  printf '# Audit repo\n\nA **small** project with `code` and a list:\n\n- one\n- two\n\n```rust\nfn main() {}\n```\n' > "$repo/README.md"
  printf 'name,qty,price\nbolt,12,0.40\nnut,30,0.15\nwasher,8,0.05\n' > "$repo/data.csv"
  python3 -I -c 'import struct,sys,zlib
def c(t,d): return struct.pack(">I",len(d))+t+d+struct.pack(">I",zlib.crc32(t+d))
raw=b"".join(b"\x00"+b"".join(bytes([x*16,y*16,160]) for x in range(16)) for y in range(16))
sys.stdout.buffer.write(b"\x89PNG\r\n\x1a\n"+c(b"IHDR",struct.pack(">IIBBBBB",16,16,8,2,0,0,0))+c(b"IDAT",zlib.compress(raw))+c(b"IEND",b""))' > "$repo/pixel.png"
  printf 'keep\nold line\nkeep too\n' > "$repo/notes.txt"
  g add .
  g commit -q -m "Add the tally"
  printf 'keep\nnew line\nkeep too\nanother line\n' > "$repo/notes.txt"
  g add notes.txt
  g commit -q -m "Reword the notes"
  sed -i '' 's/"words"/"letters"/; s/seen {n} times/seen {n}x/' "$repo/main.rs"
  printf 'scratch\n' > "$repo/untracked.txt"
  gproject=$(naru_dev project create "Visual audit repo $$" --no-git --path "$repo" | jq -r '.id')
  [ -n "$gproject" ] || fail "could not create the repo project"
  echo "ok: seeded repo project $gproject over $repo"
fi
echo "ok: seeded project $project (workflow $wf, inbox $inbox); window ${WW}x${WH} @${DPR}x"

# --- Drivers -------------------------------------------------------------------
S=$(khora launch --window-size "${WW}x${WH}" -f json | jq -r '.session_id // .id // empty')
[ -n "$S" ] || fail "khora launch gave no session"
khora set-viewport "$S" "${WW}x${WH}" "$DPR" >/dev/null

loki tree "$W" --depth 1 -f json >/dev/null   # the throwaway query
sleep 1
has_element() { [ -n "$(loki find "$W" --id "$1" -f json | jq -r '.[0].identifier // empty')" ]; }
# click <ax id>: waits up to 5 s for the element, then clicks it.
click() {
  for _ in $(seq 60); do
    if has_element "$1"; then
      loki click-element "$W" --id "$1" >/dev/null && return 0
    fi
    sleep 0.25
  done
  fail "no element $1"
}
key() { loki key --pid "$PID" "$1" >/dev/null; }
web() { khora navigate "$S" "$SERVE/#$1" >/dev/null; }
# reload_web: a full load, so a theme change reaches the page.
reload_web() { khora navigate "$S" about:blank >/dev/null; khora navigate --no-cache "$S" "$SERVE/#/" >/dev/null; sleep 2; }

dir=""
shots=0
# snap <shot>: the native window and the web viewport, after $SETTLE.
snap() {
  sleep "$SETTLE"
  loki screenshot --window "$W" -o "$dir/$1-native.png" >/dev/null
  khora screenshot "$S" --viewport -o "$dir/$1-web.png" >/dev/null
  [ -s "$dir/$1-native.png" ] && [ -s "$dir/$1-web.png" ] || fail "shot $1 is missing an image"
  shots=$((shots + 1))
  echo "ok: $dir/$1-{native,web}.png"
}
wait_canvas() {
  for _ in $(seq 60); do has_element wf-canvas && return 0; sleep 0.25; done
  fail "the workflow builder (wf-canvas) did not open"
}
board() { click "nav-project-$project"; click project-tab-board; }
# The terminal shot types this into both shells: the 16 ANSI colours and a
# background, so the palette shows on both sides.
ansi='for i in 30 31 32 33 34 35 36 37 90 91 92 93 94 95 96 97; do printf "\033[${i}m %s" $i; done; printf "\033[41m bg \033[0m\n"'
# shade: "light" or "dark", the window's mean colour (a 1x1 `sips` scale of
# a `screencapture -l`) against mid-grey; with no arg, of the theme <id>'s bg.
shade() {
  if [ -n "${1:-}" ]; then
    naru_dev theme show "$1" | jq -r '.slots.bg'
  else
    screencapture -x -o -l "$W" "$OUT/theme-probe.png" &&
      sips -z 1 1 -s format bmp "$OUT/theme-probe.png" --out "$OUT/theme-probe.bmp" >/dev/null 2>&1 &&
      python3 -c 'import struct, sys; d = open(sys.argv[1], "rb").read(); o, = struct.unpack_from("<I", d, 10); print("#%02x%02x%02x" % (d[o + 2], d[o + 1], d[o]))' "$OUT/theme-probe.bmp"
  fi | python3 -c 'import sys; r, g, b = bytes.fromhex(sys.stdin.read().strip().lstrip("#")); print("light" if .2126 * r + .7152 * g + .0722 * b > 127 else "dark")'
}
# use_theme <id>: sets the theme and waits for the app to show it. The app
# re-reads the appearance only on a `Changes` (another process's db commit)
# and `naru theme use` writes only config.json, so an unchanged project
# update makes that commit; then, within 10 s, the window must turn the
# theme's shade (task 2954: a fixed sleep caught it before the reload).
use_theme() {
  local want got=""
  want=$(shade "$1")
  naru_dev theme use "$1" >/dev/null
  naru_dev project update "$project" --name "$name" >/dev/null
  for _ in $(seq 20); do
    got=$(shade) || got=""
    [ "$got" = "$want" ] && break
    sleep 0.5
  done
  rm -f "$OUT/theme-probe.png" "$OUT/theme-probe.bmp"
  [ "$got" = "$want" ] || fail "$1: the window is still '$got' 10 s after naru theme use, want $want"
  echo "ok: the app shows the $1 theme ($got)"
}

shot() {
  case "$1" in
    shell)  board; web "/projects/$project"; sleep 1; key cmd+k; khora key "$S" Cmd+k >/dev/null
            snap shell; key escape; khora key "$S" Escape >/dev/null ;;
    board)  board; web "/projects/$project"; snap board ;;
    board--task-panel) board; click "task-card-$t_todo"; web "/projects/$project/tasks/$t_todo"; snap "$1"
            click task-panel-close ;;
    board--create-task) board; click project-add-task; web "/projects/$project/create-task"; snap "$1"
            key escape ;;
    inbox)  click nav-inbox; web /inbox; snap inbox ;;
    inbox--kb) click nav-kb; web /kb; snap "$1" ;;
    cc)     click nav-dashboard; click cc-tab-overview; web /; snap cc ;;
    cc--sessions) click nav-dashboard; click cc-tab-sessions; web /cc/sessions; snap "$1" ;;
    cc--session)
            [ -n "$sid" ] || { echo "skip: cc--session (no Claude Code session on this machine)"; return 0; }
            click nav-dashboard; click cc-tab-sessions; click "cc-session-$sid"; web "/cc/sessions/$sid"; snap "$1"
            click cc-session-back ;;
    cc--project-dashboard) click "nav-project-$project"; click project-tab-dashboard; web "/projects/$project/dashboard"; snap "$1" ;;
    live)   click nav-live; web /cc; sleep 1; web /live; snap live ;;
    live--ambient) click nav-ambient; web /ambient; snap "$1" ;;
    live--agent-watcher) click nav-agent-watcher; web /agent-watcher; snap "$1" ;;
    settings) click "nav-project-$project"; click project-tab-settings; web "/projects/$project/settings"; snap settings ;;
    settings--prefs) click nav-settings; web /settings; snap "$1" ;;
    settings--appearance) click nav-settings; click settings-tab-appearance; web /settings/appearance; snap "$1" ;;
    library) click nav-library; web /library; snap library ;;
    library--scripts) click nav-library; click library-tab-scripts; web /library/scripts; snap "$1" ;;
    artifacts) click "nav-project-$project"; click project-tab-artifacts; web "/projects/$project/artifacts"; snap artifacts ;;
    artifacts--workflows) click "nav-project-$project"; click project-tab-workflows; web "/projects/$project/workflows"; snap "$1" ;;
    artifacts--canvas) click "nav-project-$project"; click project-tab-workflows; click "workflows-item-$wf-name"
            wait_canvas; web "/projects/$project/workflows/$wf"; snap "$1" ;;
    files)  click "nav-project-$gproject"; click project-tab-files; click file-row-README.md
            web "/projects/$gproject/files"; sleep 1.5; khora click "$S" 'li[data-upload-path="README.md"]' >/dev/null; snap files ;;
    files--editor) click "nav-project-$gproject"; click project-tab-files; click file-row-main.rs
            web "/projects/$gproject/files"; sleep 1.5; khora click "$S" 'li[data-upload-path="main.rs"]' >/dev/null; snap "$1" ;;
    files--search) click "nav-project-$gproject"; click project-tab-files; click file-row-main.rs
            key cmd+shift+f; sleep 1; loki type --window "$W" "tally" >/dev/null; key return
            web "/projects/$gproject/files"; sleep 1.5; khora click "$S" '.files-tree-search-toggle' >/dev/null
            khora type "$S" '.files-search-input' tally >/dev/null; khora key "$S" Enter >/dev/null; snap "$1"
            key escape ;;
    files--csv) click "nav-project-$gproject"; click project-tab-files; click file-row-data.csv
            web "/projects/$gproject/files"; sleep 1.5; khora click "$S" 'li[data-upload-path="data.csv"]' >/dev/null; snap "$1" ;;
    files--image) click "nav-project-$gproject"; click project-tab-files; click file-row-pixel.png
            web "/projects/$gproject/files"; sleep 1.5; khora click "$S" 'li[data-upload-path="pixel.png"]' >/dev/null; snap "$1" ;;
    git)    click "nav-project-$gproject"; click project-tab-git; web "/projects/$gproject/git"; snap git ;;
    git--commit) click "nav-project-$gproject"; click project-tab-git; click git-commit-subject
            loki type --window "$W" "Polish the commit box" >/dev/null
            web "/projects/$gproject/git"; sleep 1.5; khora type "$S" '.git-commit-subject' "Polish the commit box" >/dev/null; snap "$1"
            # A focused text field hides the nav rows from the accessibility tree.
            click project-tab-board ;;
    git--refs) click "nav-project-$gproject"; click project-tab-git; click git-refs-toggle
            web "/projects/$gproject/git"; sleep 1.5; khora click "$S" '.git-refs-button' >/dev/null; snap "$1"
            click git-refs-toggle ;;
    git--diff) click "nav-project-$gproject"; click project-tab-git; click git-file-changes-main.rs
            web "/projects/$gproject/git"; sleep 1.5; khora click "$S" '.git-wt-row .git-wt-main' >/dev/null; snap "$1" ;;
    git--history) click "nav-project-$gproject"; click project-tab-git; click git-mode-history
            web "/projects/$gproject/git"; sleep 1.5; khora click "$S" '.git-mode-row .git-mode-toggle button:nth-child(2)' >/dev/null; snap "$1"
            click git-mode-tree ;;
    terminal) click "nav-project-$gproject"; click project-tab-terminal; click terminal-grid; sleep 1
            web "/projects/$gproject/terminal"; sleep 3
            loki type --window "$W" "$ansi" >/dev/null; key return
            khora click "$S" .xterm >/dev/null; khora type-keys "$S" .xterm-helper-textarea "$ansi" >/dev/null; khora key "$S" Enter >/dev/null
            snap terminal ;;
    *) fail "unknown shot $1" ;;
  esac
}

DARK=(shell board board--task-panel board--create-task inbox inbox--kb cc cc--sessions cc--session
      cc--project-dashboard live live--ambient live--agent-watcher settings settings--prefs
      settings--appearance library library--scripts artifacts artifacts--workflows artifacts--canvas
      files files--editor files--csv files--image files--search git git--commit git--diff git--history git--refs terminal)
LIGHT=(shell board inbox cc settings--prefs artifacts--canvas files--editor git--diff terminal)

for theme in dark light; do
  use_theme "$theme"
  dir="$OUT/$theme"
  # A full run starts clean; a NARU_AUDIT_ONLY run keeps the other groups' images.
  [ -n "${NARU_AUDIT_ONLY:-}" ] || rm -rf "${dir:?}"
  mkdir -p "$dir"
  reload_web
  if [ "$theme" = dark ]; then list=("${DARK[@]}"); else list=("${LIGHT[@]}"); fi
  for s in "${list[@]}"; do want "${s%%--*}" && shot "$s"; done
done

# Every audited group has its pair, and the light spot-checks theirs.
for g in shell board inbox cc live settings library artifacts files git terminal; do
  want "$g" || continue
  [ -s "$OUT/dark/$g-native.png" ] && [ -s "$OUT/dark/$g-web.png" ] || fail "group $g has no dark pair"
done
for s in files--editor git--diff terminal; do
  want "${s%%--*}" || continue
  [ -s "$OUT/light/$s-native.png" ] && [ -s "$OUT/light/$s-web.png" ] || fail "no light pair for $s"
done
echo "desktop-visual-audit: PASS ($shots pairs in $OUT)"
