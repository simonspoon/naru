# Terminal (shell)

The **Terminal** page is a global nav entry (`#/terminal`,
the Terminal row of the Panels list) showing one real interactive
shell — plain `$SHELL` processes at `~/.mesa/workspace`, not `claude attach`
sessions.
Since naru task 3276 a shell lives in a **server-side session registry**
(`src/core/terminal.rs`): the websocket is only a view onto it, so a page
reload or a dropped socket reattaches to the same running shell and screen
(below). The client still owns *which* shell a scope shows, as an id it sends
and keeps in `sessionStorage`.
Mounted once, permanently, in `App.tsx` — never resolved into `<main>` — so
navigating to another page and back never disturbs the open shell.

- `GET /api/terminal/attach?cols=<u16>&rows=<u16>[&project=<i64>][&session=<id>]` upgrades to
  a **WebSocket bridged onto a real shell in a PTY** (`terminal_attach` in
  `src/api.rs`, `portable-pty`): server→client binary frames are raw terminal
  output; client→server binary frames are keystrokes, text frames are JSON
  control (`{"resize":{cols,rows}}`) — the same wire protocol as
  `/api/agents/{id}/attach` (`pump_pty`, which the one-shot shell shares;
  the session path is `pump_session`, same frames plus a leading snapshot).
  Spawn command resolution: `$SHELL` env var, falling back to `/bin/sh`;
  `TERM=xterm-256color`. **Without `session`** each connection is its own
  shell and closing the socket (from either side) kills it — the original
  behaviour, unchanged. **With `session`** see "Persistent sessions" below.
- **cwd is `~/.mesa/workspace`, or a project's folder with `?project=<id>`**
  (the project Terminal tab, below). The workspace is `config::workspace_dir()`,
  created on demand: Claude Code never persists folder trust for the home
  directory, so Naru owns one folder instead. The path is never
  client-supplied: the id is resolved
  through the store to that project's `local_path`, and rejected exactly as
  the agents list route resolves its folder — unknown id is
  `not_found`, unset or non-directory `local_path` is `validation` (422).
  Both fail the handshake *before* the upgrade, so a bad scope never spawns a
  shell somewhere the caller didn't ask for. This adds no new reachability:
  the gate below is unchanged, and any caller that clears it can already run
  `cd <anywhere>` in a workspace shell.
- **Shares `require_agent_access` verbatim with the Agents attach
  endpoint** — same gate, same call shape, no new/weaker/stronger logic; see
  `docs/agents.md`'s "All four agent routes share..." writeup for the full
  loopback/Host/Origin stack and its `--lan` behavior, which applies here
  unchanged (a non-agent route reusing the same gate). The one thing worth
  restating for this surface specifically: a raw shell is a materially
  different *shape* of code execution than a scoped `claude attach <id>`
  bridge, but not a different *reachability class* — any peer that already
  clears this gate under `--lan` can reach unconstrained code execution today
  via `POST /api/projects/{id}/agents` (`claude --bg`), so gate-parity here
  isn't granting a new class of access, just a different shell for the same
  already-gated caller.
- One posture note worth calling out explicitly: because the Terminal page is
  always mounted (below) and seeds one shell by default, a workspace shell
  spawns on **every app load, on any route** — not only once the user
  actually navigates to `#/terminal`. It's gated by the exact same
  `require_agent_access` check as ever; what's changed is that reaching the
  gate no longer requires an explicit "open Terminal" click first.
- No new error codes — denials are `require_agent_access`'s existing
  `validation`/403 shapes, unchanged.

## Persistent sessions

`?session=<id>` (1..=64 of `[A-Za-z0-9_-]`, else 422 `validation` before the
upgrade) names a shell in the registry under `(project, id)`. The page always
sends one: the scope's shell id (`crypto.randomUUID()`), which
`lib/terminalShells.ts` keeps in `sessionStorage` — per browser tab, so every
tab keeps its own shell as before and a reload restores the same ids.

- **Attach** to an id that exists resizes the PTY to the client's `cols`/`rows`
  and replays the screen; an id that does not starts a shell exactly as above
  (same `$SHELL`, `TERM`, cwd). Several sockets may attach to one session; all
  see the output and all can type. `bridge_attach` (the Agent sidebar) never
  uses the registry.
- **Replay.** The session owns a `vt100::Parser` (scrollback 5000, matching
  xterm's) fed by the PTY reader thread. Feeding the parser and broadcasting
  the chunk happen under one lock, and an attach takes the snapshot and
  subscribes under that same lock, so replay and live output neither overlap
  nor leave a gap. The snapshot (`terminal::snapshot`) is the first binary
  frame and begins with `ESC c` + `ESC [ 3 J`, so it is also a valid resync.
  It carries the main screen's scrollback (rows written as lines, then a
  screen-height of newlines pushes them into xterm's scrollback), the visible
  screen with colours and attributes, the cursor position and visibility, and
  the input modes (bracketed paste, application cursor/keypad, mouse). When a
  full-screen program holds the alternate screen, vt100 can't show the main
  grid, so the parser is stepped out (`?1049l`), the main screen dumped, and
  the alternate screen put back by re-feeding its own dump after `?1049h`;
  the snapshot then ends with `?1049h` and the alternate screen's contents.
  A socket whose broadcast receiver lags gets a fresh snapshot the same way.
  Checking replayed scrollback in a browser (naru task 3277): xterm 6 scrolls
  its own element, so `.xterm-viewport`'s `scrollHeight` always equals its
  `clientHeight`, and one wheel event moves about three lines whatever its
  delta. Send many wheel events and read `.xterm-rows`; neither of the first
  two says the scrollback is empty.
- **A socket closing only detaches.** The keepalive (30 s ping, 90 s silence)
  and wire protocol are the same as for a one-shot shell; a resize also
  resizes the parser.
- **The shell ends three ways**, each killing and reaping the process and
  removing the entry: it exits (its sockets are closed, so the page shows the
  "shell closed" banner; **reconnect** with the same id starts a fresh shell);
  it has been detached for the idle timeout (default 30 minutes,
  `NARU_TERMINAL_IDLE_SECS` / `MESA_TERMINAL_IDLE_SECS`, a reattach before it
  fires cancels it); or `DELETE /api/terminal/sessions/{session}[?project=<id>]`
  (same `require_agent_access` gate, answers `{"closed": true|false}`, false =
  no such session, still 200). Closing a further Terminal dock panel
  (`closeTerminalInstance`) calls it.
- **Limit:** vt100 drops an alternate-screen program's scroll region
  (DECSTBM), saved cursor and origin mode across the snapshot, and the dump
  never carried them. After a reattach a full-screen program that had set one
  does not get it back until it redraws (a window resize or Ctrl-L does it).
- Duplicating a browser tab copies its `sessionStorage`, so the two tabs share
  one shell (and its size).
- Only dock Terminal instances send the DELETE; the global and project shells
  rely on the idle timeout.
- A server restart ends every session (the shells are its children); the page
  reconnects to a fresh one.

## Single-shell UI

Since naru task 3070 the page renders exactly **one** shell `PtySlot` filling
the whole panel: no page header (the old "Terminal" `h2`, pane count and
`+ new shell` button), no per-pane header (drag grip, "shell" label, `close`
button) and no padding. The split/drag/resize pane-tree engine that used to
sit here — `ShellPane`, `SoloShellPane`, `TerminalSplitView` and the per-scope
tree map — is gone from `TerminalPage.tsx`; `frontend/src/lib/paneTree.ts`
itself stays, still used by the Agent sidebar, the dock and the project panes
(`docs/agents.md`). One page, one shell: the global page, the docked Terminal
panel and the project Terminal tab all render the same thing.

**Closing a shell** is typing `exit` in it (or, for a further dock panel,
closing the panel). PtyTerminal's existing "shell
closed" banner then offers **reconnect**, which opens a fresh shell in the
same slot. There is no close button.

**Font stack.** Every embedded terminal — the Terminal page's shell, the
per-project Terminal tab, and the Agent sidebar's `claude attach` panes —
renders through the one xterm.js component `PtyTerminal.tsx`, which is the
**only** place the family list is named: `"Share Tech Mono", "Pure Nerd Font",
Menlo, monospace`. Share Tech Mono stays primary so ordinary text looks exactly
as it did; the second family is an icons-only Nerd Font (v3 symbol set) that
supplies only the Private Use Area codepoints Share Tech Mono lacks, so a
starship/p10k prompt's git, branch and folder glyphs draw as icons instead of
tofu. The font is bundled from the `@azurity/pure-nerd-font` dependency and
imported in `frontend/src/main.tsx` beside the two `@fontsource` imports — never
a CDN, because the UI is embedded in the binary and must render offline; Vite
emits the hashed `.woff2` into `frontend/dist/assets/`, where rust-embed picks
it up like the other font files. Font *size* is unrelated and stays the
CSS-driven `--pty-font-size` breakpoint (`docs/mobile.md`).

**Cross-nav persistence.** `TerminalPage` is mounted exactly once in
`App.tsx`, as a permanent sibling of `<main>`'s router outlet (not a branch of
the route-conditional `page` variable that resolves into `<main>` and
unmounts on every navigation) — the same pattern the Agent sidebar already
uses. Whichever of `<main>`/`<TerminalPage>` isn't the active route is
toggled with `visibility: hidden`, never `display: none` and never a
conditional render, since a `display:none` box collapses to zero size and
breaks `FitAddon.fit()`'s layout read for a shell resized while hidden (a
browser-window resize while the user is on a different page, for instance).
The result: navigating away from Terminal and back leaves the open shell's
websocket, PTY, and xterm scrollback completely untouched — no reconnect, no
PTY restart, verified via `ps` (same PIDs before/after) and a live command
(e.g. `sleep 300`) continuing exactly where it was.

**A terminal's flex chain must carry `min-width: 0`, not just `min-height: 0`**
(mesa task 552). `.agent-terminal` and `.agent-terminal-screen` — the two
boxes `PtyTerminal` renders, shared by this page and the Agent sidebar — are
flex items, and a flex item defaults to `min-width: auto`, i.e. it refuses to
shrink below its content's min-content width. An xterm's content is a
character grid, so its min-content width is `cols × cell width`: when the
surrounding layout gets *narrower*, the box stays pinned at the old size,
`FitAddon.fit()` measures that stale width (it reads
`terminal.element.parentElement`), derives a cols count still too large, and
xterm re-lays-out — which resizes the box again and re-fires the
`ResizeObserver` that called `fit()`. The loop walks the terminal down two
columns per frame until it reaches the true fit, sending one
`{"resize":…}` frame per step: **89 frames measured from a single
un-maximize click**, i.e. 89 SIGWINCHes into the attached process. A raw
shell shrugs that off; the `claude attach` bridge does not — Claude Code's
Ink TUI redraws its prompt box on every one, which surfaced as the input box
steadily gaining line breaks. With `min-width: 0` on both boxes the same
click sends exactly 1. Both are required: `.agent-terminal-screen` alone
still stormed at 89, since its own parent still refused to shrink. The
mirror of the `display: none` trap above — that one collapses the measured
box to zero, this one pins it too wide.

**The phone tier needs no special case on this page** (naru task 3070). With
a single shell there is no split to collapse, so the `SoloShellPane` that
mesa task 560 added here is gone, and the phone tier renders the same one
slot as every other width. The Agent sidebar still renders a single pane
below 600px (`SoloAgentPane`) and still leaves its tree unpruned, for the
reason that applies to it alone: pruning would kill live sessions' sockets
(`docs/agents.md`, `docs/mobile.md`, including the on-screen-keyboard sizing
and the measured frame counts).

**Counting a terminal's outbound resize frames.** The measurement behind mesa task
552's number, and the one any change to the resize path owes: hook the socket
from inside the page and read `window.__sent`.

```js
const o = WebSocket.prototype.send
window.__sent = []
WebSocket.prototype.send = function (d) {
  window.__sent.push({ t: Math.round(performance.now()),
    s: typeof d === 'string' ? 'TEXT:' + d : 'BIN' })
  return o.apply(this, arguments)
}
```

Text frames are the `{"resize":{cols,rows}}` controls; binary frames are
keystrokes. A healthy transition sends **one** text frame per live PTY. A
climbing sequence (`…,52,54,55,56`) is `FitAddon` converging — expected after a
font-size change, and the signature of the task-552 feedback loop if it appears
after a plain width change.

**Surviving a remount, not just navigation.** The terminal is never rendered
directly where the page puts it; it is portaled once into a stable,
pool-owned DOM container (`frontend/src/lib/ptyPool.ts` + the always-mounted
`PtyPool` component + a `PtySlot` placeholder where the shell shows, shared
verbatim with the Agent sidebar) that the slot merely relocates via
`appendChild` whenever it mounts. That is what lets the project Terminal tab,
which unmounts on every tab switch, come back to the same running process,
scrollback and cursor state (below), and it is what the Agent sidebar relies
on for its drag-to-split and cross-split moves (the reparenting a leaf under a
freshly-minted split id would otherwise remount). A plain remount never
removes an entry from the pool; on this page nothing does — `exit` then
**reconnect** reuses the same pool id, and a shell left closed stays in the
pool until reload. The shell is
also kept by the server (above), so even a full page reload reattaches to it;
only a shell that has *ended* is unrecoverable, which is why `reconnect` then
opens a fresh one.

## Project Terminal tab

`#/projects/:id/terminal` is the same `TerminalPage` component rendered as a
project tab beside Files, with its shells rooted in that project's
`local_path` instead of `~/.mesa/workspace`. One optional `projectId` prop is
the whole difference: it picks the endpoint (`?project=<id>`, so the *server* resolves
the folder) and the scope key. Everything else — the single shell slot,
`PtySlot`/`PtyPool`, the `exit` + `reconnect` close path — is the global
page's code unchanged.

- **Every scope remembers its own shell**, in a module-level `shellIds` `Map`
  in `TerminalPage.tsx` keyed `global` / `project:<id>` and holding that
  scope's one shell's pool id (naru task 3070; it replaced the per-scope
  `trees` map of pane trees). Unlike the global page, the tab is inside
  `<main>`'s routed content and therefore *unmounts* when you switch tabs.
  The shell survives that on its own (it lives in the always-mounted
  `PtyPool`, and a detached pool container is relocated, never recreated) —
  but the id is plain component state, which would reset to a fresh shell and
  orphan the still-running one. The map is what closes that gap;
  `ProjectTasksPage` renders the page with `key={`project-${projectId}`}` so
  switching projects is a fresh mount that restores the new scope's own shell.
  There is deliberately **no** second permanent mount and no `visibility`
  toggle for this surface: the pool already provides the process-level
  persistence that motivated the global page's permanent mount.
- **Sizing**: the embedded page adds `.terminal-page-embedded`, which drops
  the standalone scroll and binds the shell to the same
  `--tab-viewport-*` box the Files/Agents layouts use — inside the project
  frame's block flow, `flex: 1` has nothing to grow against and the shell
  would otherwise collapse to zero height. Above 860px that box is no longer
  the window: the project frame is a `height: 100%` flex column there and
  rebinds `--tab-viewport-*` to the room the title and tab strip leave (task
  875), so the shell reaches the bottom of the project view rather than
  stopping 18rem short of it. At the phone tier this box drops
  `--tab-viewport-min`'s 256px floor: with an on-screen keyboard up the tab
  has 112px to work with, and the floor alone put the prompt back under the
  keyboard (`docs/mobile.md`). There is no page header to hide any more
  (naru task 3070 removed `.terminal-page-header` along with its
  phone-tier rule).
- **A project with no `local_path`** shows the Files/Git tabs' "no linked
  folder" placeholder instead of a shell, so the dead case is a quiet
  empty state, not a socket that opens and immediately closes. A
  `local_path` that is set but no longer a directory is left to the server's
  own `validation` rejection (the terminal shows its "shell closed" banner) —
  there's no status call on this tab to read that rung from.
- The `'a'` create-task shortcut reaches this tab like every other project
  view (task 811), and `shouldIgnoreShortcut`'s `.xterm`/`.agent-terminal`
  rule is now the only thing standing between it and a keystroke meant for a
  shell — it used to be the second of two, behind a Board-only listener. A
  typed `a` still lands in the shell; `a` with focus outside it opens
  the create-task modal over the tab, which is the point.
