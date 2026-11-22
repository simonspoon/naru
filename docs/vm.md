# Test VMs (Tart macOS guests driven by loki over ssh)

Naru task 3004, step 2 of the "Isolated live testing" chain (3003–3007). The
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
| Test VM | `naru-test-1` (any name works), 4 CPU, 8 GB, 1024x768 display, headless (`tart run --no-graphics`) |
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
scripts/vm/grant-tcc.sh <vm>       # (called by setup) Accessibility, PostEvent, ScreenCapture for loki over ssh
scripts/vm/fetch-image.py          # (called by setup) the fast image download, below
tart delete <vm>                   # remove a test VM for good
```

`lib.sh` (sourced) has `vm_ssh <vm> <cmd>`, `vm_scp`, `vm_ip`, `vm_running`
and the ssh options, for later steps' scripts.

Coordinates given to `loki.sh` are the guest's screen points (1024x768),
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
restarts `tccd`. This needs SIP off in the guest, which the image has; on an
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
