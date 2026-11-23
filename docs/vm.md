# Test VMs (Tart macOS guests driven by loki over ssh)

Naru task 3004, step 2 of the "Isolated live testing" chain (3003–3007);
agents: the route to take for a desktop live check is under "The default for
agents' desktop live checks" below. The
goal of the chain: desktop live tests (loki-driven) run in parallel inside
macOS VMs, so they never take over the person's real mouse, keyboard or
screen. This page covers one VM, built and proven; later steps (two clones,
Naru inside them, running the live tests) build on it.

## Pieces

| Piece | Value |
| --- | --- |
| Hypervisor | Tart 2.42 (`brew install openai/tools/tart`; the `cirruslabs/cli` tap now redirects there, and Homebrew asks you to `brew trust --formula openai/tools/tart` and `openai/tools/softnet`) |
| Image | `ghcr.io/cirruslabs/macos-golden-gate-base:latest`, macOS 27.2, 31.8 GB compressed, 38 GB on disk |
| Local base VM | `naru-golden-gate-base`, never booted; every test VM is an APFS clone of it (instant, copy-on-write) |
| Test VM | `naru-test-1` (any name works), 4 CPU, 8 GB, 1728x1117 display (setup.sh sets it; the image ships 1024x768), headless (`tart run --no-graphics`) |
| Guest login | `admin` / `admin`, auto-login to the desktop; passwordless `sudo`; SIP **off** (the image ships that way) |
| ssh | `admin@$(tart ip <vm>)` with key `~/.naru-vm/id_ed25519` (setup puts it in `authorized_keys`) |
| loki in the guest | `/usr/local/bin/loki`, a copy of the host's (`LOKI_BIN` overrides) |
| State on the host | `~/.naru-vm` (`NARU_VM_DIR`): the ssh key, `<vm>.log` (the `tart run` output), `<vm>-smoke.png` |

Apple allows at most **two** macOS guests running at once; `setup.sh` refuses
to boot a third.

## Scripts (`scripts/vm/`)

```bash
scripts/vm/setup.sh [vm]           # fetch image if needed, clone, boot headless, ssh key, loki, TCC; idempotent
scripts/vm/loki.sh <vm> <args...>  # run loki in the guest with the host loki's arguments
scripts/vm/loki-smoke.sh [vm]      # PASS/FAIL proof: windows, type, click, AX read-back, screenshot, host untouched
scripts/vm/stop.sh <vm>            # shut down (disk kept; setup.sh brings it back)
scripts/vm/live.sh <test>...       # desktop live tests in the VMs, in parallel (task 3006; the agents' default, task 3007); the VMs are the run's own clones, deleted after (task 3017)
scripts/vm/sweep.sh                # delete stale naru-run-* clones (live.sh does this itself first)
scripts/vm/grant-tcc.sh <vm>       # (called by setup) Accessibility, PostEvent, ScreenCapture, Automation for loki over ssh
scripts/vm/fetch-image.py          # (called by setup) the fast image download, below
tart delete <vm>                   # remove a test VM for good
```

`lib.sh` (sourced) has `vm_ssh <vm> <cmd>`, `vm_scp`, `vm_ip`, `vm_running`
and the ssh options, for later steps' scripts.

Coordinates given to `loki.sh` are the guest's screen points (1728x1117),
not the host's.

## Two VMs with Naru inside (task 3005)

Step 3 of the chain: two clones, `naru-test-1` and `naru-test-2`, each running
a throwaway Naru server and Naru Desktop built from a given commit, with its
own data dir, so nothing is shared with the host or each other.

```bash
scripts/vm/up.sh [commit]          # setup both VMs, build once, deploy into both in parallel (default HEAD)
scripts/vm/deploy.sh <vm> [commit] # (re)deploy one commit into one running VM; fresh data dir every time
scripts/vm/build.sh [commit]       # (called by deploy) host build, cached in ~/.naru-vm/builds/<sha>
scripts/vm/down.sh [--delete]      # shut both down; --delete also removes the clones
```

- **Build** (`build.sh`): a detached `git worktree` of the commit in
  `~/.naru-vm/src/<sha>` (outside the repo), `target/` warmed from the main
  checkout's by `scripts/worktree-warm.sh`, `node_modules` APFS-cloned from
  main's when `package-lock.json` matches (else `npm ci`), the frontend built,
  `cargo build --release --bin naru`, then `scripts/desktop-app.sh` (no
  `--install`). `naru`, `Naru Desktop.app` and `COMMIT` are kept in
  `~/.naru-vm/builds/<sha>`; the worktree is removed. A second call for the
  same commit returns at once. It builds, it does not gate: no `cargo test`,
  no lint (that is `scripts/build.sh`'s job).
- **In the guest** (`deploy.sh`), all under `~/naru-test`:

  | Path | What |
  | --- | --- |
  | `build/` | the commit's `naru`, `Naru Desktop.app`, `COMMIT`; `/usr/local/bin/naru` links to `build/naru` |
  | `data/` | `NARU_HOME`, db, config, kb, hooks, attachments. Wiped on every deploy (the app's macOS state under `~/Library`, e.g. window frames, is not) |
  | `env.sh` | `. ~/naru-test/env.sh` gives a guest shell the same `NARU_*` variables serve and the app run with, so `naru` there reads the VM's own db |
  | `serve.log`, `app.log` | serve's and the app's output |

  Serve listens on the guest's `127.0.0.1:7771` (watchers off, as
  `scripts/dev-env.sh` runs it); the app is opened with `open -n --env …`
  pointing at that data dir and `NARU_SERVE_URL=http://127.0.0.1:7771`. No
  audio daemon runs in the guest (`NARU_AUDIO_URL` points at a dead port).
  deploy stops the previous serve and app first, and ends only once serve
  answers `/api/version` and loki sees the app's window
  (`--bundle-id com.naru.desktop`).
- **Two at most**: `up.sh` refuses while any VM other than these two runs;
  `setup.sh` refuses a third.
- **Drive it**: `scripts/vm/loki.sh <vm> …` for the app,
  `vm_ssh <vm> '. ~/naru-test/env.sh && naru …'` (from `lib.sh`) for the
  CLI against the VM's db.

- **Reading the app with loki**: as on the host, GPUI builds its AX tree
  only after a first query, so make one throwaway
  `scripts/vm/loki.sh <vm> tree <window> --depth 1` and wait ~2 s before
  `find`/`click-element` (until then the window is one empty `AXGroup`).
  The window id comes from `windows --bundle-id com.naru.desktop -f json`
  (`.[0].window_id`). The app renders fine on the guest's paravirtual GPU.
- **Builds are serialised per commit** (a `builds/<sha>.lock` dir with the
  holder's pid); a build killed mid-way leaves its worktree, which the next
  build of that commit removes and starts over.

Proof (2026-11-22, commit cc591a76): first build 3 min 35 s (warm target),
then `up.sh` with both VMs already booted 10 s, a single redeploy 4 s.
`naru project create proof-<vm>` in each guest (via `env.sh`) showed in that
guest's app nav as `nav-project-1` with that name only, clicking it set
`screen-title` to it; the host db had no `proof-*` project; a redeploy left
the guest's project list empty; `down.sh` stopped both.

## Running desktop live tests in the VMs (task 3006)

Step 4 of the chain: `scripts/vm/live.sh` runs `scripts/desktop-*-live.sh`
inside the VMs, spread over both in parallel, and brings the results back.

```bash
scripts/vm/live.sh board inbox files-ops git-keys   # names, script names or paths
scripts/vm/live.sh --vms 1 --commit <ref> --out <dir> <test>...
```

- **Per run**: the run's own clones of the base VM (see "Ephemeral run
  VMs" below; `--vms` is how many, 1 or 2, default 2), `deploy.sh` into every VM in parallel (so each starts on a
  fresh data dir), and `git archive <commit>` unpacked into the guest's
  `~/naru-test/src`, so the tests are the deployed commit's.
- **Per test**, in the guest: `cd ~/naru-test/src`, `env.sh`, then
  `NARU_DEV_DIR=~/naru-test/data NARU_DEV_PORT=7771
  NARU_DESKTOP_PID=<the deployed app>` and `bash scripts/<test>`. The script
  runs exactly as on the host (`desktop-live-lib.sh` included); its loki is
  the guest's, so the input goes to the guest's screen. Tests run one at a
  time per VM; the VMs take them from one queue in the order given, a VM that
  finishes early taking the next (an atomic `mv` per queued file).
- **Results** in `--out` (default `~/.naru-vm/runs/<time>`): `NNNN-<test>.log` (the
  script's output; NNNN its place in the queue, so a test given twice keeps
  both), `NNNN-<test>.png` (the app's window right after the test),
  `results.tsv` (test, VM, PASS/FAIL, seconds), `wall-seconds` (the test
  phase, deploy excluded), `deploy-<vm>.log`. Exit 0 only if every test
  passed.
- **A test that quits the app** (those that relaunch it through
  `scripts/dev-desktop.sh` need cargo, which the guest does not have) fails;
  before the next test the runner reopens the app with the guest's
  `~/naru-test/open-app.sh` (written by `deploy.sh`).
- **Guest display** is 1728x1117 (the host's screen; `setup.sh`,
  `NARU_VM_DISPLAY`), so `desktop_place` gives the tests their usual
  1440x900 window. At the image's 1024x768 the board's cards land below the
  fold. tart applies a display change at boot only: `stop.sh`, then `setup.sh`.
- **Automation**: `desktop_place` asks Finder for the screen bounds and
  System Events to size the window. Without a grant every such `osascript`
  over ssh raises a consent prompt nobody answers and hangs 2 min, so
  `grant-tcc.sh` also grants AppleEvents (Finder, System Events) to loki and
  sshd-keygen-wrapper, below.
- **Timeouts and interrupts**: a test gets `NARU_VM_TEST_TIMEOUT` seconds
  (default 600), then its ssh is killed, the test in the guest too
  (`pkill`), and the log ends `vm: timed out`. A SIGTERM or Ctrl-C to the
  runner stops both workers and the guests' tests (exit 130).

Not runnable in the VMs as of a7a26b04 (the same tests on a fresh host dev
dir may share some of these): `nav-custom` (relaunches through cargo),
`prefs` (expects `config.json` to exist; a fresh data dir has none), `theme`
(the window's background pixel differs on the guest's display), and
`files-tabs`, `git-status`, `settings` failed there on one run each (a
missing `files-split`, a scroll, a 2 s budget); untried: the rest. Tests that
need `node`, `claude`, audio or the clipboard of the host are not expected to
work.

Proof (2026-11-22, commit a7a26b04): the same nine tests (board, inbox,
task-panel, header, files-tree, files-ops, files-find, files-search,
git-keys), once on `naru-test-1` alone and once over both VMs: 9/9 PASS
both times, the same result per test, 138.6 s against 78.7 s for the test
phase (1.76x; naru-test-1 ran 4, naru-test-2 5; an earlier pair gave 137.7 s
and 78.2 s). Each run has a log and a window screenshot per test.
`terminal` (in the first pair) passed on naru-test-1 and failed on
naru-test-2; three more runs on each gave 2/3 on naru-test-1 and 3/3 on
naru-test-2 (its `tput cols` after a window shrink), so it is flaky in the guests and was left out of the
comparison. A 5 s `NARU_VM_TEST_TIMEOUT` failed the test with the timeout
line and left no test running in the guest; a SIGTERM mid-run left no
worker, ssh or guest test behind.

## The default for agents' desktop live checks (task 3007)

Step 5 of the chain. An implementer, ui-verifier or supervisor that needs a
`scripts/desktop-*-live.sh` check picks the first route that is available:

1. **The VMs** (the default): commit the change (a worktree branch commit is
   fine; the VMs build a commit, never the working tree), then

   ```bash
   scripts/vm/live.sh --commit <sha> <test>...   # e.g. board files-ops git-keys
   ```

   from the repo or worktree. It clones and boots two fresh VMs for this
   run, builds and deploys the commit into both, runs the tests
   spread over them and deletes the VMs; read `results.tsv`, the per-test log and the window
   screenshot in the `--out` dir it prints. Nothing reaches the person's
   mouse, keyboard or screen. One run holds the VMs at a time
   (`~/.naru-vm/run.lock`, a symlink to the holder's pid, its command in
   `run.lock.what`; taken by `live.sh` and `up.sh`, not by `down.sh`,
   `stop.sh` or `deploy.sh`, so never run those while someone else's run
   holds it): a second run waits up to `NARU_VM_LOCK_WAIT` seconds (default
   1800) and says once whom it waits for; a dead holder's lock is taken
   over. With any other VM running (e.g. `up.sh`'s two) `setup.sh` refuses
   (Apple's two-guest limit). Batch every test a change needs into one call rather than
   one call per test: each call redeploys.
2. **The host, in-app input**, when the VMs are unavailable (no `tart`, no
   `naru-golden-gate-base`, another VM running so Apple's two-guest limit is
   reached, the lock wait timed out) or the test is one the VMs cannot run
   (below): the dev environment in docs/desktop.md "Live checks in
   parallel" with `NARU_DESKTOP_INPUT=app` (docs/desktop.md "In-app
   simulated input"), which never moves the cursor or activates the app.
3. **The host, real OS input** (`NARU_DESKTOP_INPUT=os`, the default for all
   but `files-editor`) only for a test that needs it (a native open/save
   panel, the global hotkey, a wry web view, the list in docs/desktop.md)
   and the VMs cannot run; it takes over the Mac while it runs, so say so in
   the report.

Not for the VMs: tests that relaunch the app through `scripts/dev-desktop.sh`
(no cargo in the guest), tests that need `node`, `claude`, naru-audio or the
host's clipboard, and the ones listed under task 3006 above. Report which
route each check took.

**Watching a run.** The guests run headless, but macOS Screen Sharing is on
in the image (`com.apple.screensharing` running, port 5900 answering, checked
2026-11-22): `open "vnc://admin:admin@$(tart ip <vm>)"` (the run's VM
names, `naru-run-…`, are in `tart list` and in `results.tsv`) shows a guest's screen live while `live.sh` drives it
(watch only: a click or key in the viewer goes to the guest and can break
the test). After the run, the per-test window
screenshots in the `--out` dir show where each test ended.

Proof (2026-11-22, commit 9eeb3da6, both VMs stopped beforehand): one
`live.sh` call booted both, built the commit and ran the nine tests of task
3006: 9/9 PASS, 78.4 s for the test phase (`~/.naru-vm/runs/task3007-demo`).
Two `live.sh` calls started a second apart: the second printed `waiting for
the VMs: held by pid … (live.sh board)` and ran after the first, both PASS,
no lock left. The lock alone, with stub holders: six waiters on a dead
holder's lock took it strictly one after another; a timed-out waiter named
the holder and left its lock; a SIGTERM'd holder released it.

## Ephemeral run VMs (task 3017)

Test VMs exist only while a run uses them: two idle 8 GB guests left booted
for ~21 h held ~25 GB of the host's RAM. `naru-golden-gate-base` is the one
long-lived VM (never booted); every `live.sh` run, after taking the run
lock:

1. **Sweeps** (`vm_sweep` in `lib.sh`; by hand `scripts/vm/sweep.sh`): stops
   and deletes every `naru-run-*` VM whose runner pid is gone or that is
   older than `NARU_VM_RUN_MAX_AGE` seconds (default 7200).
2. **Clones** its own VMs, `naru-run-<runner pid>-<epoch>-<i>` (APFS
   copy-on-write, a second), and boots them through `setup.sh` (ssh key,
   loki, TCC on each fresh clone, ~25 s).
3. **Deletes** them when it ends, whatever the end (pass, fail, a test
   timeout, Ctrl-C, SIGTERM): the EXIT trap SIGTERMs the runner's descendants
   (a `setup.sh` still cloning), then stops each VM (`tart stop --timeout
   5`) and `tart delete`s it, and its boot log, before releasing the lock.
   For a SIGKILL, where no trap runs, a watchdog started with the clones in
   its own session (so a signal to the runner's process group misses it)
   waits for the runner's pid to go, then for 3 minutes deletes any of the
   run's VMs it finds (so a clone an orphaned `setup.sh` makes late goes
   too). A host reboot loses the watchdog; the next run's sweep catches that.
   `sweep.sh` takes the run lock, so it never sweeps a run still going.

Proof (2026-11-23, commit 2f0700c9, `live.sh board inbox`): after each run
`tart list` showed only `naru-golden-gate-base`, stopped, with no `tart run`,
runner or ssh process left: a pass (2/2, two clones; and 2/2 with
`--vms 1`), a fail (`NARU_VM_TEST_TIMEOUT=5`, 0/2, exit 1), a SIGTERM to the
runner while the second clone booted (an orphaned `setup.sh` subshell led to
`vm_kill_tree`), and a SIGKILL mid-test (the watchdog deleted both within a
minute; the orphaned worker's ssh to its deleted guest ended on the
keepalives instead of the 600 s test alarm; the dead holder's `run.lock` was
taken over by the next run). Clone, boot and setup cost ~25 s per VM per run.

`up.sh`/`down.sh` (`naru-test-1`/`-2`) stay for poking at a deployed build by
hand; they are not swept, so `down.sh --delete` when done, and `live.sh`
cannot boot its clones while they run.

## Why `fetch-image.py` instead of `tart pull`

`tart pull` reads all layers over one HTTP/2 connection; on this Mac's link a
single connection to ghcr's CDN gets 0.6–1.8 MB/s (`--concurrency` does not
open more connections), so 31.8 GB took ~12 h. Separate TCP connections are
not capped together: 16 parallel `curl -4` reached ~21 MB/s. `fetch-image.py`
downloads every blob that way (resuming, each checked against its sha256)
into `~/.naru-vm/blobs`, serves them as a minimal read-only OCI registry on
127.0.0.1, runs `tart pull --insecure` against it (seconds), clones the
result to `naru-golden-gate-base`, deletes the mirror's cache entry and the
blobs (`--keep-blobs` keeps them). Measured 2026-11-22: ~30 min end to end.

## Permissions (TCC) in the guest

A process started from an ssh login is attributed to
`/usr/libexec/sshd-keygen-wrapper` by TCC, so that is the client that needs
Accessibility (AX reads, `click-element`), PostEvent (synthetic clicks and
keys) and ScreenCapture (`screenshot`). The base image already grants it
these; `grant-tcc.sh` writes the rows for it and for `/usr/local/bin/loki`
itself (csreq from `codesign -d -r-`: an Apple anchor for the wrapper, the
cdhash for the ad-hoc-signed loki, so a different loki binary needs the grant
re-run, which `setup.sh` does every time) into the system `TCC.db` and
restarts `tccd`. Automation (`kTCCServiceAppleEvents`, Finder and System Events,
for the live tests' `osascript`) goes in the user's `TCC.db` instead, which
on macOS 27 is not under `~/Library` but in a
`/private/var/containers/Data/ProtectedSystem/<uuid>/…` container: the script
takes the path the user's `tccd` has open (`lsof`). That row needs the
target's requirement in `indirect_object_code_identity` as well as the
client's `csreq` (copied from the row macOS writes when Allow is clicked);
without it tccd prompts anyway. This needs SIP off in the guest, which the image has; on an
image with SIP on, `grant-tcc.sh` stops with a message rather than guessing.

## Proof (2026-11-22)

`tart delete naru-test-1 && scripts/vm/setup.sh naru-test-1` (clone, boot,
ssh, loki, TCC: 23 s), then `scripts/vm/loki-smoke.sh naru-test-1`, host
Finder frontmost and its cursor parked:

```
PASS windows: TextEdit window 48 listed
PASS type: typed text arrived (1-vm133417987)
PASS click: click at (85,95) put the caret at the line start (want 1-vm133417987, got 1-vm133417987)
PASS screenshot: ~/.naru-vm/naru-test-1-smoke.png (16426 bytes)
PASS host: host cursor and frontmost app unchanged (945,788 com.apple.finder -> 945,788 com.apple.finder)
loki-smoke: PASS
```

## Gotchas

- Right after boot `tccd` can hold `TCC.db` locked (`database is locked`);
  `grant-tcc.sh` runs `sqlite3` with `.timeout 30000`.
- TextEdit (and other text views) autocapitalise and autocorrect typed text;
  compare case-insensitively or use tokens that survive it.
- `loki wait-window` in a fresh guest can take seconds while an app opens for
  the first time; pass `-t 30000`.
- The guest's Notification Center widgets show as windows in `loki windows`;
  filter by `--title` or `--bundle-id`.
