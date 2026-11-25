# Plugins (design, naru task 3021)

The design for splitting Naru into a small core plus out-of-process plugins.
**Built: tasks 3022, 3023, 3024 and 3025** (host, protocol, the manifest,
discovery, approvals and the per-call permission check, `naru plugin`, the
plugin page, panel, status shells and approval prompt, the echo test plugin,
and the CC Dashboard split into a bundled plugin; see "Built in 3022" to
"Built in 3025" at the end). Of section 8 only candidate 1 (the CC Dashboard)
is built; candidates 2 to 4 are still design only. The implementation tasks cite this
page and it wins over their text: 3022 (host + protocol), 3023 (manifest +
permissions), 3024 (UI extension points), 3025 (CC Dashboard split). Line
numbers are as of commit `164f5bbc`.

Out of scope: the Mac app, which keeps working unchanged, and any plugin
marketplace or distribution of third-party plugins. The native desktop app
(`crates/naru-desktop`) shows plugin panels since task 3029 (see "Built in
3029" and "Native desktop app" under section 8).

## Agreed decisions

Settled with the person before this page was written. Not open for redesign.

| # | Decision | Where it is specified |
| --- | --- | --- |
| D1 | Plugins run as separate processes. | 3. Lifecycle |
| D2 | They talk to core over a local socket (Unix domain socket; named pipe on Windows) in a compact binary format. | 1. Wire protocol, 6. Windows |
| D3 | A plugin reaches Naru only through the core's API and declares what it needs up front. | 2. Manifest, 4. Permissions |
| D4 | UI: a plugin adds its own page plus an optional panel. | 5. UI extension points |
| D5 | Core starts, watches and auto-restarts plugins. | 3. Lifecycle |
| D6 | Trust: a manifest lists permissions; the person approves once. | 4. Permissions |
| D7 | The first plugin to split is the CC Dashboard. | 8. Candidates (confirmed, with corrections) |

## Shape

```
browser                    naru serve (core)                    plugin process
┌──────────────────┐  HTTP  ┌───────────────────────────┐ socket ┌─────────────┐
│ app page         │───────▶│ /api/plugins…  (list,rpc) │◀──────▶│ handles     │
│  └ sandboxed     │        │ /plugins/<id>/ui/… (files)│  msgpk │ ui.call,    │
│    plugin frame  │        │ plugin host:              │ frames │ calls core  │
│    (postMessage) │        │  spawn, watch, permission │        │ methods     │
└──────────────────┘        │  check on every call      │        └─────────────┘
                            └───────────────────────────┘
```

Three rules hold the design together:

- **One enforcement point.** Every plugin call into Naru is a socket request
  that the plugin host checks against the plugin's approved permissions before
  it touches `core`. The browser half of a plugin has no route into `/api`.
- **The host is a third thin surface over `core`**, beside `cli.rs` and
  `api.rs`. A socket method calls the same `core` function the matching API
  handler calls and holds no business logic of its own (`docs/contracts.md`:
  CLI and API never diverge; that now covers plugins). All writes still go
  through `Store`.
- **A plugin is not an agent spawn.** Its entry command is an argv array run
  directly (no `bash -c`, no `{placeholder}` substitution), so the spawn
  template contract (`docs/config.md`) does not apply and there is nothing to
  quote. A plugin that wants an agent asks core for one through a capability;
  core then uses `agents::spawn_bg` or the structured builders as today.

Code lives in `src/core/plugins/` (host, codec, transport, manifest), with
handlers in `api.rs` and a `naru plugin` command in `cli.rs`.

## 1. Wire protocol

### Transport and connection

Core listens on **one** local stream socket (path in section 7). It starts a
plugin with these variables and the plugin connects back:

| Variable | Value |
| --- | --- |
| `NARU_PLUGIN_SOCKET` | the socket path (Windows: the pipe name) |
| `NARU_PLUGIN_TOKEN` | 32 random bytes, hex, minted per spawn |
| `NARU_PLUGIN_ID` | the manifest `id` |
| `NARU_HOME` | core's own resolved home, always set |

The token is how core knows which plugin a connection is: only the process core
just spawned holds it. A connection whose `hello` carries no live token is
closed. One connection per plugin process; a second `hello` for the same token
is refused. A listener (not an inherited socketpair) is used because it is the
same model on Unix sockets and Windows named pipes.

### Framing

```
┌────────────────────────┬──────────────────────────────┐
│ length: u32 big-endian │ payload: MessagePack, N bytes │
└────────────────────────┴──────────────────────────────┘
```

- Payload is one MessagePack **map with string keys** (`rmp_serde::to_vec_named`).
  Core types are already serde (`Cargo.toml:44`), so no schema file, codegen or
  build step is needed. Protobuf was rejected for that cost: a `.proto` mirror
  of every type in `src/core/types.rs` plus `prost-build` in the build chain,
  for no gain on a local socket between two programs from the same repo.
- Named maps (not positional arrays) cost a few bytes per message and buy
  forward compatibility: a receiver ignores keys it does not know.
- **Max frame: 16 MiB** (`16 * 1024 * 1024` payload bytes). A larger length
  prefix is a protocol error: the receiver closes the connection without
  reading the body. For core that counts as a plugin crash (section 3). Methods
  that can return more are paged by their own parameters.
- Length 0 is a protocol error.

### Message kinds

Every message has `t`. Requests flow **both ways**; each side numbers its own
requests from 1 (`id` is a u64, unique per direction per connection).

| `t` | Direction | Fields | Meaning |
| --- | --- | --- | --- |
| `hello` | plugin → core | `proto`, `plugin` (the manifest `id`), `version`, `token` | First frame. `proto` is the protocol major the plugin speaks. |
| `welcome` | core → plugin | `proto`, `core` (Naru version), `granted` (string[]), `max_frame` | Handshake accepted. Nothing else may be sent before it. |
| `req` | both | `id`, `m` (method), `p` (params map, optional) | A call. |
| `res` | both | `id`, then exactly one of `ok` (any value) or `err` (`{code, message}`) | The one answer to a `req`. |
| `ev` | core → plugin | `topic`, `p` | A push event on a topic the plugin subscribed to. No answer. |
| `cancel` | both | `id` | The requester no longer wants `req` `id`. |
| `ping` / `pong` | core → plugin / back | `n` | Heartbeat (section 3). |
| `shutdown` | core → plugin | `reason` (`serve_exit`, `revoked`, `restart`, `disabled`) | Finish and exit. The plugin closing the socket is the acknowledgement. |

Rules:

- Exactly one `res` per `req`, in any order (the connection is multiplexed).
  After a `cancel` the responder still sends the one `res`: the result if it
  finished anyway, else `err.code = "cancelled"`. A `cancel` for an unknown or
  finished id is ignored.
- A refused handshake is a `res`-shaped frame `{t: "res", id: 0, err}` followed
  by close, so the plugin's log says why.
- Core allows 64 in-flight requests per plugin in each direction; one more is
  answered `unavailable`.
- Events: a plugin calls `events.subscribe {topics}`. Each topic needs a
  capability (section 4); `events.unsubscribe {topics}` drops them. Both answer
  `{topics}`, the subscriptions now held, and an unknown topic is `usage`.
  Events are best-effort and carry no history; a plugin re-reads state after a
  reconnect. v1 topics: `cc.changed` (`cc.read`), delivered as `ev
  {topic: "cc.changed", p: {stamp}}` when a `CcViews` sync or reset in **this
  serve** sees the `cc_stamp` move (an idle subscriber is not woken by another
  process's ingest, which only shows at the next sync).
- Core → plugin methods in v1: `ui.call {method, params, surface}` (a call from
  the plugin's own browser frame, section 5). Default timeout 10 s (the
  manifest's `ui.rpc_timeout_ms` raises it up to 120 s); on timeout core sends
  `cancel` and answers the browser `unavailable`.

### Errors

The API's shape, unchanged: `{code, message}`. Codes are the existing set
(`not_found | validation | cycle | conflict | usage | unavailable`) plus two
that only this surface needs, `forbidden` and `cancelled`. The four this
surface raises itself:

| Code | When |
| --- | --- |
| `forbidden` | The method or topic needs a capability the plugin was not granted (the word custom panels already use, `docs/custom-panels.md`). |
| `cancelled` | The request was cancelled before it finished. |
| `usage` | Unknown method, malformed params, bad handshake field. |
| `unavailable` | Plugin down or restarting, timeout, in-flight limit. |

`core` errors map exactly as `ApiError::from` maps them (`src/api.rs:5268`).

### Versioning and compatibility

- `proto` is one integer, the **major**. This page defines `proto = 1`.
- Compatible changes do **not** bump it: a new method, a new optional field, a
  new event topic, a new capability, a new message kind. Therefore: a receiver
  must ignore unknown map keys, answer an unknown `m` with `usage`, and ignore
  (and log once) an unknown `t`.
- Anything else bumps the major: removing or renaming a method or field,
  changing a type or a meaning, changing the framing.
- Core lists the majors it accepts (v1: `[1]`). The manifest's `protocol` is
  checked **before** spawn (status `incompatible`, never started) and `hello`
  re-checks it. When a major is retired, core accepts the old one for at least
  one release beside the new one.
- Method names are `<area>.<verb>`; each belongs to exactly one capability.

## 2. Manifest and discovery

File: **`naru-plugin.json`** at the root of the plugin's directory.

```json
{
  "id": "cc-dashboard",
  "name": "CC Dashboard",
  "version": "1.0.0",
  "protocol": 1,
  "entry": ["./naru-plugin-cc-dashboard"],
  "permissions": ["cc.read", "cc.assign"],
  "ui": {
    "dir": "ui",
    "page":  { "title": "CC Dashboard", "path": "index.html", "nav": true },
    "panel": { "title": "CC live", "path": "panel.html" },
    "rpc_timeout_ms": 10000
  }
}
```

| Field | Required | Rule |
| --- | --- | --- |
| `id` | yes | `[a-z][a-z0-9-]{1,31}`; must equal the directory name. It is the URL segment, the log name and the approval key. |
| `name` | yes | Shown in the nav and the approval prompt. 1 to 40 chars. Data, never markup. |
| `version` | yes | Semver (`MAJOR.MINOR.PATCH`). Informational plus the upgrade check. |
| `protocol` | yes | A protocol major core accepts. |
| `entry` | yes | Non-empty argv array. `entry[0]` starting with `./` is relative to the plugin directory; otherwise it is looked up on `PATH`. No shell. In a **bundled** manifest only, `entry[0]` may be the literal `$NARU_EXE`, which the host replaces with `std::env::current_exe()`; in an installed manifest that string is a manifest error. |
| `permissions` | yes (may be `[]`) | Capability names from section 4. An unknown name is a manifest error. |
| `ui` | no | Absent means no UI. |
| `ui.dir` | with `ui` | Directory of static files, relative, inside the plugin directory. |
| `ui.page` | no | `title`, `path` (file under `ui.dir`), `nav` (bool, default true: list it in the nav). At most one. |
| `ui.panel` | no | `title`, `path`. At most one. |
| `ui.rpc_timeout_ms` | no | 1000 to 120000, default 10000. |

Unknown top-level keys are ignored (forward compatibility). Any rule broken
gives the plugin status `invalid` with the reason; it is listed, never started.

### Discovery

At `serve` start, and on `naru plugin rescan` (`POST /api/plugins/rescan`):

1. **Bundled** plugins: manifests compiled into the `naru` binary (see
   "Packaging" in section 8).
2. **Installed** plugins: `<NARU_HOME>/plugins/<id>/naru-plugin.json`, one
   directory level, symlinks to directories followed (so a dev checkout can be
   linked in).

An installed plugin with the same `id` as a bundled one **replaces** it (and
needs approval like any installed plugin). There is no file watching: a changed
manifest is picked up by rescan or the next serve start.

The `naru plugin` CLI (JSON, like every command): `list`, `show <id>`,
`approve <id>`, `revoke <id>`, `restart <id>`, `disable <id>`, `enable <id>`,
`rescan`. `list`/`show` read the manifests and the approval table directly and
ask a running serve for live status over `GET /api/plugins`; with no serve
running, `status` is `not_running`. API: `GET /api/plugins`,
`POST /api/plugins/{id}/approve|revoke|restart|disable|enable`,
`POST /api/plugins/rescan`, `POST /api/plugins/{id}/rpc`. All but the GET and
`rpc` carry `require_agent_access` (`src/api.rs:13982`).

## 3. Lifecycle

The host runs inside `naru serve` only. The CLI never starts a plugin.

```
discovered ─▶ invalid | incompatible | disabled | needs_approval
     │ (valid, approved, enabled)
     ▼
  starting ──hello ok──▶ running ──exit / EOF / missed pings──▶ backoff ─▶ starting
     │ no hello in 5 s ─────────────────────────────────────────▲      │
     └──────────────────────────────────────────────────────────┘      └─▶ failed (give-up)
```

| Step | Rule |
| --- | --- |
| Spawn | `entry` argv, cwd = plugin directory, the four variables of section 1 added to core's environment, stdin null, its own process group (`proc::isolate`, `src/core/proc.rs`). |
| Handshake | A valid `hello` within **5 s** of spawn, else the group is killed and it counts as a crash. |
| Heartbeat | Core sends `ping` every **10 s**. Two consecutive pings unanswered within 10 s each (so 20 s of silence) → the group is killed, counts as a crash. Any frame from the plugin counts as life. |
| Crash detection | Any of: the child exits (seen at once through `wait`), the socket reaches EOF or errors, a protocol error, missed pings. In-flight requests to it are answered `unavailable`. |
| Restart backoff | 0.5 s, 1 s, 2 s, 4 s, 8 s, then 30 s. The delay resets after **60 s** of unbroken `running`. |
| Give-up | **5 crashes within 5 minutes** → `failed`. It stays down until `naru plugin restart <id>`, the UI's Restart button, a rescan that finds a changed manifest, or the next serve start. |
| Clean shutdown | On serve exit (the graceful-shutdown path, `src/api.rs:4231`) and before `POST /api/restart` re-execs (`src/api.rs` ~4987): `shutdown` to every plugin, wait **2 s**, SIGTERM the group, wait 1 s, SIGKILL the group. Revoke, disable and rescan-removal use the same sequence for one plugin. |
| Core dies uncleanly | A plugin **must** exit within 1 s of socket EOF. As a second line, core writes `<NARU_HOME>/run/plugins/<id>.pid` and at start kills a recorded pid whose command line still matches the manifest `entry`. |
| Logs | stdout and stderr appended to `<NARU_HOME>/logs/plugins/<id>.log` (the `logs` directory `memory_job.rs:142` and `model_router.rs:537` already use). Rotated at 5 MB to `<id>.log.1`, one generation. Host events (spawn, crash reason, backoff, give-up) go to the same file prefixed `[host]`. `GET /api/plugins/{id}/log?tail=N` (agent-grade) serves the tail. |

Statuses reported by `naru plugin list` and `GET /api/plugins`: `invalid`,
`incompatible`, `disabled`, `needs_approval`, `starting`, `running`, `backoff`
(with `retry_in_ms`), `failed` (with `last_error`), `not_running` (CLI only).

### What the UI shows when a plugin is down

The page and panel shells are core code, so they render whatever the plugin's
state is. The frame is mounted only while `running`.

| Status | Page / panel body |
| --- | --- |
| `starting`, `backoff` | "<name> is restarting…" and the retry countdown. It remounts the frame by itself when `running` returns (status is polled every 2 s while not `running`, every 20 s otherwise). |
| `failed` | "<name> stopped after repeated crashes", the last error line, **Restart**, **View log**. |
| `needs_approval` | The approval prompt (section 4). |
| `disabled`, `invalid`, `incompatible` | One line saying which, with the reason. |
| unknown id | The app's normal not-found page. |

A call from a frame while the plugin is not `running` fails with `unavailable`;
the frame is unmounted on the next status poll. The rest of the app is never
blocked by a plugin's state.

## 4. Permissions

### What a permission is, and is not

A capability names a group of core methods. A plugin may call a method only if
its capability is in the plugin's **approved** set. That check is the whole
model.

It is **not** an OS sandbox. A plugin is a native program running as the
person; nothing stops it opening files or the database directly. Approval is
informed consent about what a plugin is *meant* to use, and it keeps a
well-behaved plugin's access narrow and visible. Install only plugins you would
run as a program. This is the same honesty `docs/custom-panels.md` has about its
limits; the sandbox that does exist is on the browser half (section 5).

### Capabilities

"v1" means implemented by tasks 3022–3025. The rest are **reserved**: the name
and scope are fixed here, the methods are added (a compatible change) by the
task that splits the plugin needing them.

| Capability | Grants | Methods | Status |
| --- | --- | --- | --- |
| (none needed) | Protocol housekeeping | `core.info`, `events.subscribe`, `events.unsubscribe` | v1 |
| `cc.read` | Claude Code telemetry, read-only. Includes session prompts and paths. | `cc.dashboard {window}`, `cc.project_dashboard {project, window}`, `cc.scorecard {since?, until?}`, `cc.live {minutes}`, `cc.usage`, `cc.session {id}`, `cc.session_graph {id}`, `cc.node_text {session, node}`, `cc.assignments`; topic `cc.changed` | v1 |
| `cc.assign` | Attribute a session or subagent run to a project (the one write the dashboard pages make). | `cc.assign {session_id, agent_id?, project_id}` (as the removed `PUT /api/cc/assignments`; a null `project_id` removes) | v1 |
| `projects.read` | Projects, including `local_path`. | `projects.list`, `project.get` | v1 (3023; the echo plugin's granted call) |
| `tasks.read` | Tasks and notes. | `tasks.list`, `task.get` | v1 (3023; the echo plugin's refused call) |
| `tasks.write` | Create, update, note, claim, delete tasks. | reserved | reserved |
| `kb.read` | Knowledge base notes and usage. | reserved | reserved |
| `kb.write` | Write and merge notes. | reserved | reserved |
| `llm.run` | Run a structured `claude -p` job through core's builders (`agents::structured_script`); the plugin never spawns `claude` itself. | reserved | reserved |
| `agents.read` | Agent list, watch and orbit feeds, transcripts. | reserved | reserved |
| `agents.control` | Spawn, stop, send to agents (through `agents::spawn_bg` / `core::runner`). | reserved | reserved |
| `pty.spawn` | A shell in the workspace or a project folder. Code execution. | reserved (needs the byte-channel message, section 8) | reserved |
| `fs.project` | Read and write files inside a project's `local_path`, through `safe_path()` only (`docs/files-tab.md`). | reserved | reserved |

`cc.reset` (`POST /api/cc/reset`) is deliberately in **no** capability: it is
an operator action from Settings and stays there.

Each v1 method returns exactly the JSON its API twin returns (same serde type),
so a plugin page that used to `fetch` an endpoint reads the same shape.

### Approval

- **Stored once, in the database**, through `Store` (a new appended migration):
  table `plugin_approvals (plugin_id TEXT PRIMARY KEY, permissions TEXT NOT
  NULL /* sorted JSON array */, version TEXT NOT NULL, approved_at TEXT NOT
  NULL)` plus `plugin_state (plugin_id TEXT PRIMARY KEY, disabled INTEGER NOT
  NULL)`. The database is the right place because enforcement is in core; and
  `NARU_DB` already separates dev from real.
- **A plugin runs iff `manifest.permissions ⊆ approved.permissions`.** The
  `granted` list in `welcome` is the manifest's list.
- **First install:** status `needs_approval`; the process is not spawned. The
  prompt shows the name, id, version, entry command and one plain line per
  permission (`pty.spawn`, `fs.project`, `agents.control`, `llm.run` and every
  `*.write` are marked as high-impact). **Allow** stores the manifest's current
  permission list.
- **Upgrade asking for more:** not started; status `needs_approval`; the prompt
  lists only the **new** permissions under "also wants". Approving stores the
  **union** of the stored list and the new manifest's. The old version is not kept running:
  its files were replaced.
- **Upgrade asking for the same or less:** runs with no prompt. The stored list
  is not shrunk, so going back to a set that was approved before does not
  prompt again (the rule custom panels use).
- **Revoke** (`naru plugin revoke <id>` or the UI) deletes the row and stops
  the plugin with `shutdown {reason: "revoked"}`. A bundled plugin has no row:
  revoking it is a `validation` error that says to use `disable`.
- **Bundled plugins are approved implicitly**: they ship in the Naru binary and
  carry the trust of core itself. `list` shows `approved: "bundled"`. They can
  still be disabled.
- **Who can approve:** the web prompt, `naru plugin approve` and the API route
  (agent-grade). An agent with a shell can therefore approve a plugin, exactly
  as it could run the plugin's binary by hand; the prompt protects the person
  from a plugin asking for more than they expect, not from a local agent.

### Enforcement

In the host's dispatch function, **per call**, before any `core` code runs:
look up the method's capability in one static table, check it against the
connection's granted set, answer `forbidden` (naming the capability) if absent.
The granted set is fixed at `welcome`; a revoke ends the connection rather than
editing it. A method with no table entry does not exist (`usage`). There is no
"allow all" permission and no wildcard.

## 5. UI extension points

### Isolation: a sandboxed iframe, not same-origin script

A plugin's page and panel each run in
`<iframe sandbox="allow-scripts" src="/plugins/<id>/ui/<path>#k=<key>">`.
Without `allow-same-origin` the frame has an opaque origin: it cannot `fetch`
`/api`, read the app's storage or touch its DOM.

Same-origin loading (the plugin's script running inside the app page) was
rejected: it would hand every plugin the whole API and make the permission list
meaningless (D3). The cost of the iframe is that a plugin bundles its own
framework and styles; a plugin in this repo can import shared source (charts,
tables, formatters) from `frontend/src` at build time.

### Assets: served by core from the plugin's `ui.dir`

`GET /plugins/<id>/ui/<file>`: core reads the file from the plugin directory
(or the embedded bundle) itself. Static bytes do not travel through the socket
and the plugin needs no HTTP server. Rules:

- Path resolution goes through one chokepoint with the `safe_path()` rules
  (no `..`, no absolute path, no symlink leaving `ui.dir`).
- Served for any status except `invalid` (so the shell can show a state; the
  frame is only mounted while `running`).
- Every response carries `Content-Security-Policy: sandbox allow-scripts;
  default-src 'none'; script-src <ui> <sdk>; style-src <ui> 'unsafe-inline';
  img-src <ui> data: blob:; font-src <ui> data:; media-src <ui> data: blob:;
  connect-src 'none'; form-action 'none'; base-uri 'none'`, where `<ui>` is
  `<scheme>://<host>/plugins/<id>/ui/` and `<sdk>` is
  `<scheme>://<host>/plugins/sdk.js`, scheme and host taken from the request
  (the Host is already vetted by `guard`; the scheme is `http` unless a
  front end says otherwise). The `sandbox` directive in
  the **header** keeps the document opaque-origin even when someone opens the
  URL directly in a tab, the same job `RENDER_CSP` does for boards
  (`src/api.rs:8338`). `connect-src 'none'`: a frame talks to nothing but the
  app page.
- `Access-Control-Allow-Origin: *` on these static files only, because an
  opaque-origin document fetches module scripts and fonts in CORS mode. They
  are a plugin's public static code; no API or rpc response ever carries it.
- `Cache-Control: no-cache` with an ETag, so a plugin upgrade is seen at once.
- The path is under the same `guard` middleware as everything else
  (`src/api.rs:5211`): Host allowlist in default mode, unchanged.

Task 3024 must confirm the CSP source expressions and CORS behaviour in a real
browser with the test plugin (khora) before the dashboard is moved; if a
browser rejects the path-scoped sources, the fallback is a single-file UI
(inline script and style under `script-src 'unsafe-inline'`, as custom panels).

### The API a frame calls

The bridge is the custom-panel protocol (`docs/custom-panels.md`, `panelSdk.ts`)
with a second version number so the two cannot be confused:

- Frame → page: `{naru: 2, k, id, method, params?}`. Page → frame:
  `{naru: 2, id, result}` or `{naru: 2, id, error: {code, message}}`, and
  unsolicited `{naru: 2, event, data}`.
- `k` is a random key the page mints per mount and passes in the URL fragment.
  The page accepts a message only when `e.source` is that frame's
  `contentWindow`, `k` matches and the shape matches. The page replies with
  `contentWindow.postMessage(reply, '*')`: an opaque origin cannot be targeted.
- Core serves the SDK at `/plugins/sdk.js` (the CSP's `<sdk>` source, with the
  same CORS header as the static files); it defines `window.naru`.

| `window.naru` | Does |
| --- | --- |
| `call(method, params)` | The page sends `POST /api/plugins/<id>/rpc {method, params, surface}`; core forwards it to the plugin process as `ui.call`; the promise resolves with the plugin's `ok` or rejects with an `Error` carrying `.code`. **The only data path.** |
| `route` / `onRoute(fn)` / `setRoute(rest)` | The part of the hash after the plugin's prefix, for deep links (below). |
| `navigate(hash)` | Asks the app to go to an app address. The page accepts only a string starting `#/`. |
| `theme` / `onTheme(fn)` | The `--naru-*` variables a board gets (`boardTheme.ts`), sent on mount and on change (no reload). |
| `setContext({label?, detail?})` | Feeds `useLiveContext` as kind `plugin`, id `<id>`, so the live voice knows what is on screen. |
| `surface` | `"page"`, `"panel"` or `"embed"`. |

So the browser half of a plugin can reach exactly one thing: its own process.
Everything it shows comes from `ui.call` handlers, which get Naru data through
capability-checked socket calls. `POST /api/plugins/{id}/rpc` is a mutation
(JSON Content-Type gate applies), is not agent-grade (it grants nothing beyond
the plugin's approved set), and takes the `id` from the URL the page built, never
from the frame's message.

### Page: the hash router (`frontend/src/App.tsx`)

- Route: **`#/p/<id>`** and **`#/p/<id>/<rest>`**. One new match beside the
  others (~540–584): `/^\/p\/([a-z][a-z0-9-]+)(?:\/(.*))?$/`. The parser is a
  pure function in its own `.ts` module with vitest coverage (the frontend test
  rule). It renders `<PluginPage id rest>`: the status shell of section 3, and
  the frame while `running`.
- `<rest>` is given to the frame as `naru.route`; the frame's `setRoute`
  replaces the hash; a hash change reaches the frame as an `onRoute` call, not a
  reload.
- The plugin page is recorded as a last view like the other routes (~99) only
  while its plugin is `running`.
- Nav (`frontend/src/components/Sidebar.tsx` ~632–661, and the nav rail): one
  row per plugin with `ui.page.nav`, from `GET /api/plugins`, after the
  built-in rows, in manifest-name order. A plugin that is not `running` keeps
  its row with a small status dot.
- **Embedding.** Core views may mount `<PluginFrame id route>` themselves. This
  is not a third manifest extension point: the plugin still declares only a
  page, and core decides where else that page appears (used once, for the
  project Dashboard tab, section 8).

### Panel: the dock (`frontend/src/dockLayout.ts`, `components/DockLayout.tsx`)

- A new id family beside `agent:` and `panel:` (`dockLayout.ts:41–49`):
  **`plugin:<id>`**, added to `PanelId`, labelled by `panelLabel` from the
  manifest's `ui.panel.title`.
- Unlike those two families it is **not** transient: it is listed in the
  panels menu (`DockBar`, `DockLayout.tsx:330`) and the "every panel is closed"
  list, remembers its last spot, and survives a reload, because it names a
  stable installed thing. `PANEL_IDS` stays the fixed built-in list; the menu
  and `closedPanels` take built-ins plus the plugin panels from
  `GET /api/plugins`. A saved layout naming a plugin that is gone drops that
  tab on load.
- The slot body (`DockSlot`) is the same shell and frame as the page, with
  `surface: "panel"` and `ui.panel.path`. Moving the tab between groups
  reparents and reloads the frame (the known custom-panel limit).
- Docked tiers only in v1; the phone tier shows the page, not the panel
  (`docs/mobile.md`).
- Keyboard: focus inside a frame is outside the app's key handling; no key
  relay in v1 (`docs/keyboard.md` is unchanged).

### Known limits

- A frame can navigate itself to another URL and so leak what it was shown;
  CSP cannot stop self-navigation. Same accepted limit as custom panels and
  boards. The document it lands on has no key `k`.
- Under `--lan`, plugin pages work for LAN browsers (the rpc route is not
  agent-grade), but approving or restarting needs the agent-grade gate.

## 6. Windows

One trait in `src/core/plugins/transport.rs`; the host and codec are written
against it and nothing else is platform-aware:

```rust
pub(crate) trait Transport: Sized {
    type Stream: AsyncRead + AsyncWrite + Unpin + Send + 'static;
    fn bind(endpoint: &Endpoint) -> io::Result<Self>;
    fn accept(&mut self) -> impl Future<Output = io::Result<Self::Stream>> + Send;
}
#[cfg(unix)]    pub(crate) type Local = UnixTransport;   // tokio::net::UnixListener
#[cfg(windows)] pub(crate) type Local = PipeTransport;   // tokio::net::windows::named_pipe
```

- The trait is resolved **statically** (`Local` is a type alias, no `dyn`, no
  boxing), so on macOS and Linux the compiled code is a `UnixListener` used
  directly: no extra indirection, allocation or latency, and no Windows code in
  the binary.
- No lowest-common-denominator choices. Unix keeps what only Unix has: socket
  file mode `0600` in a `0700` directory, process groups and signals for
  shutdown. Windows gets its own equivalents behind `cfg(windows)`: pipe
  `\\.\pipe\naru-<h>-plugins` (`<h>` = first 16 hex chars of SHA-256 of the
  canonical `NARU_HOME`), created with `reject_remote_clients(true)` and
  first-instance-only, an ACL for the current user, and `taskkill /T` for
  shutdown as `proc.rs` already does.
- The repo already splits by `cfg(unix)`/`cfg(windows)` in several files
  (`proc.rs`, `agents.rs`, `runner.rs`, …), so this follows the existing
  pattern. `tokio`'s `net` feature (already on, `Cargo.toml:47`) covers both.
  The pipe's current-user ACL needs a security descriptor, which is `unsafe`
  Win32; it stays inside `PipeTransport` and is the only `unsafe` this surface
  adds. `PipeTransport` exists only under `cfg(windows)`: it is not compiled
  on Mac or Unix.
- Framing, messages, token handshake, manifest and permissions are identical
  on both. `entry[0]` on Windows may omit `.exe`.
- Every Windows task for this surface must state that it does not change Mac or
  Unix behaviour; the Unix transport's tests run unchanged.

## 7. Dev env and paths

Everything is derived from Naru's home, the directory `config::dot_dir_in`
resolves (`src/core/config.rs:466`): `NARU_HOME`/`MESA_HOME` verbatim when
set, else `~/.naru` (or `~/.mesa` for an old install).

| Thing | Path |
| --- | --- |
| Installed plugins | `<home>/plugins/<id>/` |
| Socket | `<home>/run/plugins.sock` |
| Host lock | `<home>/run/plugins.lock` |
| Pid files | `<home>/run/plugins/<id>.pid` |
| Logs | `<home>/logs/plugins/<id>.log` |
| Approvals | the database (`NARU_DB`) |

- `scripts/dev-env.sh` exports `NARU_HOME=~/.naru-dev` and `NARU_DB` under it
  (`docs/dev-env.md`), so the dev serve (:7771) uses
  `~/.naru-dev/plugins`, `~/.naru-dev/run/plugins.sock` and its own approvals,
  and the real install (:7777) uses `~/.naru/…`. They can never share a socket
  because the path has no fixed part outside the home. No new variable is
  needed in `dev-env.sh`.
- **Socket path length.** `sun_path` holds 104 bytes on macOS (108 on Linux).
  If the path is longer than 100 bytes (a deep temp `NARU_HOME` in a test),
  the socket is `/tmp/naru-<h>/plugins.sock` instead, `<h>` as in section 6,
  directory mode `0700`. Still a pure function of `NARU_HOME`.
- **One host per home.** The host takes an exclusive lock on `plugins.lock`
  before it removes a stale socket file and binds. A second `serve` on the same
  home does not get the lock: it runs with the plugin host off, logs one line
  and reports every plugin as `unavailable`. It never steals the socket.
- **Sandbox guard.** A `serve` with a throwaway `NARU_DB` but the real home and
  no `NARU_HOME` does not start the host, by the same test the runner uses
  (`runner::sandboxed_against_real_runs`, `src/core/runner.rs:383`): otherwise a
  test server would run the real install's plugins against a throwaway db.
- Bundled plugins run under whichever serve starts them and inherit its
  `NARU_HOME`, so they are separated the same way.
- QA for all four implementation tasks is on :7771 only. The dev-env guard hook
  needs no change.

## 8. Candidates and split order

### Order

| # | Plugin | Why here |
| --- | --- | --- |
| 1 | **CC Dashboard** | Lowest privilege (reads plus one small write), no process spawning, no latency requirement, and it exercises every part of the system: page, deep links, embedding, rpc, events, two capabilities. |
| 2 | **Knowledge Base** | Small core coupling (two files), but it writes files and runs `claude` jobs, so it needs `kb.write` and `llm.run` to exist first. |
| 3 | **Terminal** | Small code, but the highest privilege and the only latency-sensitive one; it needs a new protocol message. Best done once the host has run two plugins. |
| 4 | **Agent Watcher** | Most coupled to core on both sides; last, and possibly only in part. |

### 1. CC Dashboard: confirmed as first, with four corrections to the recon

Confirmed: the pages are `frontend/src/pages/CCDashboardView.tsx` (707 lines),
`CCSessionDetailView.tsx` (781) and `CCSessionTimelineView.tsx` (307), and
nothing outside them calls the dashboard reads (`getCcDashboard`, `getCcLive`,
`getCcScorecard`, `getProjectCcDashboard`, `getCcSessionDetail`,
`getCcSessionGraph` are each used by exactly one of those files).

Corrections:

1. **It is not purely read-only.** `CCSessionDetailView.tsx` calls
   `putCcAssignment` (`PUT /api/cc/assignments`, `src/api.rs:4973–4976`, task 2890).
   Hence the separate `cc.assign` capability. Still the mildest candidate.
2. **The `/api/cc` group is wider than the dashboard**, and only part moves:

   | Route (`src/api.rs`) | Used by | After the split |
   | --- | --- | --- |
   | `/api/cc` (4938), `/api/cc/scorecard` (4939), `/api/cc/live` (4941), `/api/cc/sessions/{id}` (4943), `…/graph` (4945), `…/nodes/{node}/text` (4950; `CcNodeTextModal.tsx`, imported only by the timeline page), `/api/cc/assignments` (4973), `/api/projects/{id}/cc` (4982) | the three dashboard pages only | HTTP route removed; reachable as socket methods under `cc.read` / `cc.assign` |
   | `/api/cc/sessions/{id}/chat` (4956), `…/subagents/{agent}/chat` (4962) | `AgentChat.tsx`, `RunPane.tsx`, `ChildPane.tsx`, `AgentWatcherView.tsx` (the Agents surface) | **stay core** |
   | `/api/cc/usage` (4937) | `App.tsx` header chips, the dashboard card, `crates/naru-desktop` (its one HTTP dependency here) | **stays core**; also `cc.usage` on the socket |
   | `/api/cc/reset` (4969) | `SettingsView.tsx` | **stays core**, in no capability |

3. **The aggregation stays in core, not just the index.** `naru cc summary`
   and `naru cc sessions` (`src/cli.rs:4902`) call `cc::collect` directly, and
   the CLI never goes through the server. So `src/core/cc.rs` (11,405 lines;
   referenced from `store.rs`, `model_router.rs`, `guard.rs`, `library.rs`,
   `run_profile.rs`, `migrate.rs`, `agents.rs`, `audio.rs`, `cc_ledger.rs`,
   `retro.rs`, `orbit.rs`, among others) stays whole. The plugin does **not** recompute the
   dashboard: its `ui.call` handlers call `cc.dashboard` and friends and pass
   the JSON on. What leaves core is about 1,800 lines of page code plus its
   helper modules, eight HTTP routes, and the dashboard cache in `AppState`
   (`get_cc_dashboard`, `src/api.rs:16946–16985`), which moves behind the
   `cc.dashboard` method unchanged. The value of this split is proving the
   plugin system on a safe surface more than shrinking core.
   **Prerequisite inside 3025 (done, `core::cc_views`):** that handler was not
   thin. The cache (`AppState.cc_cache` and the per-project one),
   `usage_window_since`, `cc_sync_api` and the `MAX_SESSION_ROWS` truncation
   lived in `api.rs`. They moved into `core` first (one method per view on
   `CcViews`), so the HTTP handlers that remained for the interim, the socket
   methods and the parity test all called the same code and the host stayed
   logic-free.
4. **Something else in the app does use the dashboard UI.**
   `frontend/src/pages/ProjectTasksPage.tsx:35` imports `CCDashboardView` for
   the project Dashboard tab. That tab becomes an embed (below). **This differs
   from task 3025's text** ("computes the dashboard views from data read
   through the core API"); that task's description was updated to match.

Landing. The root address is the dashboard today (`ccMatch`,
`frontend/src/App.tsx:552`, which also matches the empty path). After the
split:

- `#/` resolves in order: (a) the bundled `cc-dashboard` plugin when it is
  `running` or `starting` → `#/p/cc-dashboard`; (b) otherwise (absent,
  disabled, `backoff`, `failed`, `needs_approval`) the **Projects panel**
  (`#/projects`, `projectsPanelMatch` ~540), which is core, always present and
  needs no plugin. The redirect uses `HashRedirect` (`App.tsx:139`), so Back
  does not bounce. A person who opened `#/p/cc-dashboard` directly while it is
  down sees the status shell, not a redirect.
- The landing decision is made once per load from `GET /api/plugins`; the
  header and nav never wait on it.
- Old addresses keep working through `HashRedirect`: `#/cc[/tab]` →
  `#/p/cc-dashboard[/tab]`, `#/cc/sessions/<id>[/timeline|/graph]` →
  `#/p/cc-dashboard/sessions/<id>[/timeline]`.
- The project Dashboard tab (`#/projects/:id/dashboard`, `App.tsx:584`) stays a
  core tab that mounts `<PluginFrame id="cc-dashboard" route="projects/<id>">`;
  with the plugin down it shows the status shell inside the tab.
- The header's plan-limit chips (`App.tsx` ~148–157) keep reading
  `/api/cc/usage` from core and do not depend on the plugin.

### 2. Knowledge Base

`src/core/kb.rs` (5,870 lines) is file-based (`NARU_KB_DIR`, `kb.rs:149`) and
referenced only from `api.rs`, `cli.rs`, `kb_lookup.rs` and `memory_job.rs`.
Six routes (`/api/kb/notes|note|ask|usage|dupes|merge`, `src/api.rs:5132–5139`).
But: `kb_lookup` is a library built-in hook injected into task execution
(`library.rs:240`, and `llm.rs:99`/`workflow.rs:4082` set its skip variable),
`naru kb …` is a CLI surface that must work with no server, and `ask`/dream
jobs run `claude`. So the split is the **web viewer and its routes**; `kb.rs`,
`kb_lookup` and the CLI stay core and the plugin uses `kb.read`, `kb.write`
and `llm.run`. Which of the six routes stay for other callers is decided by the
task that splits it.

### 3. Terminal

One route, `/api/terminal/attach` (`src/api.rs:4716`, handler 16654): a PTY per
WebSocket through `portable_pty`, behind `require_agent_access`. As a plugin
the PTY lives in the plugin process and keystrokes travel browser → core →
socket → plugin. That needs (a) `pty.spawn`, the highest-impact capability,
with the agent-grade gate kept on the browser side; (b) a **byte-channel
message** (`chan` open/data/close with flow control), a compatible protocol
addition, since `req`/`res` is the wrong shape for a stream; (c) a WebSocket
bridge on the frame side; (d) a latency budget: one extra local hop must stay
under 1 ms per keystroke, measured before it ships. Not first for all four
reasons.

### 4. Agent Watcher

`src/core/agents.rs` (3,530 lines) is referenced from 16 files (`live.rs`,
`guard.rs`, `llm.rs`, `system.rs`, `scripts.rs`, `runner.rs`, `supervisor.rs`,
`workflow.rs`, `store.rs`, …) and holds `spawn_bg`, a contract chokepoint; it
stays core permanently. The UI side is `AgentSidebar.tsx` (2,331 lines), which
mints the `agent:` dock tabs and is wired into the dock, chat and live
surfaces. Only the watcher *page* (`AgentWatcherView.tsx`, `/api/agents/watch`,
`/api/agents/orbit`) is a plausible plugin, under `agents.read`; the sidebar
probably never is. Decide after the first three.

### Packaging of first-party plugins (recommendation; open question)

A first-party plugin must reach every install without a second download,
because the dashboard is the landing page. Recommended: the plugin is its own
crate in the workspace (`crates/naru-plugin-cc-dashboard`, depending only on a
small protocol-client crate, never on `core`), linked into the `naru` binary
and started as a **separate process of the same executable**:
`entry = ["$NARU_EXE", "plugin-run", "cc-dashboard"]` (section 2), manifest and `ui/`
embedded with rust-embed like `frontend/dist`. D1 holds (separate process,
socket only), and release, Homebrew, `install.sh` and the Windows installer
keep shipping one file.

The alternative is a separate `naru-plugin-cc-dashboard` binary installed
beside `naru`, which makes the core binary smaller but changes every packaging
path. The protocol and the host do not care which is chosen (`entry` is just a
command), so this is asked of the person on task 3025 and does not block 3022–3024.

### Native desktop app

Since task 3029 `crates/naru-desktop` shows a plugin's page or panel as a dock
panel of its own ("Built in 3029"). Its native views (`src/cc.rs`'s dashboard,
`src/kb.rs`) still use `core::cc` and `core::kb` directly as a library and are
unchanged: of the routes discussed here the app calls `/api/cc/usage`, and for
plugin panes `/api/plugins` and the routes beside it, over HTTP, since the
plugin host lives only in `naru serve`.

## Build order and new dependencies

| Task | Adds | Notes |
| --- | --- | --- |
| 3022 host + protocol | codec, transport, spawn/watch/restart, logs, `naru plugin list|restart`, `GET /api/plugins`, `core.info` | Manifests and approvals do not exist yet. The host takes its plugin list from **`NARU_PLUGIN_DEV_MANIFESTS`** (colon-separated paths to `naru-plugin.json` files), parses only `id`, `version`, `protocol` and `entry`, and grants every capability. The variable is honoured only while the home is not the real one (the `notify::sandboxed_home` test, `src/core/notify.rs:34`), so it can never widen a real install. `list` reports no approval field yet. |
| 3023 manifest + permissions | full manifest validation, discovery, the two tables, approve/revoke/disable/enable/rescan, the capability table and per-call check, `projects.read` and `tasks.read` methods | From here a dev-manifest plugin is checked like any other: the variable only adds discovery paths. |
| 3024 UI | `/plugins/<id>/ui/…`, `/plugins/sdk.js`, `POST /api/plugins/{id}/rpc` and `ui.call`, `PluginPage`, `PluginFrame`, the `plugin:<id>` dock family, nav rows, the approval prompt, status shells | `GET /api/plugins` lists **every** discovered plugin with its status, not only approved ones (the prompt and the status shells need the rest). |
| 3025 dashboard | the `cc.*` methods and `cc.changed`, the move of dashboard logic into `core`, the plugin, landing and redirects | Packaging per ask 285. |

New dependencies (3022): `rmp-serde`; `sha2` and `getrandom` (socket-path hash,
token) unless an equivalent is already in the tree; tokio features `io-util`
(framed reads and writes) and `process` (async child `wait`) added to the
existing set (`Cargo.toml:47`). Nothing new on the frontend.

## Test plugin

Task 3022 adds `echo`: a test-only binary that answers `ui.call` with its
params, calls one method it is granted and one it is not, and can be told to
exit, hang or send an oversized frame. Tasks 3023 and 3024 extend it with a
manifest and a trivial page and panel. It is never bundled in a release build.

## Built in 3022

Code: `src/core/plugins/` (`codec.rs`, `transport.rs`, `manifest.rs`,
`host.rs`), the two `/api/plugins` routes in `src/api.rs`, `naru plugin` in
`src/cli.rs`, and `examples/plugin_echo.rs` (the host tests build it with
`cargo build --example plugin_echo`, since a filtered `cargo test` skips
examples; never shipped). What exists: the framing and message kinds of section 1, the
handshake and `core.info` (the only plugin-to-core method), the whole
lifecycle of section 3 (spawn, 5 s hello, ping, backoff, give-up, clean
shutdown, pid files, logs), the transport seam of section 6 and the paths of
section 7. Every timing is one `Timing` struct with the design's values as its
default. `granted` in `welcome` is every capability name of the section 4
table; there is no capability check yet.

Additions and deviations from the text above, so the later tasks start from the
truth:

- **The lock file carries `{"pid":…,"port":…}`.** The host that holds
  `<home>/run/plugins.lock` writes its pid and the serve's HTTP port there. That
  is how `naru plugin list|restart` finds the serve: the dev serve has no
  `serve.port` in its config, so the config port would be wrong for :7771. The
  CLI reads the lock with a shared non-blocking lock: while it is held there is
  a host and the file names it. A serve with no plugin that can run takes no
  lock and binds no socket.
- **Plugin list.** `NARU_PLUGIN_DEV_MANIFESTS` (colon-separated manifest paths),
  honoured only when the home is not the real one. Only `id`, `version`,
  `protocol` and `entry` are read; `id` must also be a safe file name
  (`[a-z][a-z0-9-]*`, at most 32) because it names the log and pid file; a second
  manifest with the same id is `invalid`.
- **Statuses.** Besides the section 3 set a host that could not come up (lock
  held by another serve, sandbox guard, socket not bindable) reports every
  plugin `unavailable` with the reason in `last_error`. `GET /api/plugins` is
  `[{id, version, status, pid, retry_in_ms, last_error}]`; it is not
  agent-grade, `POST /api/plugins/{id}/restart` is.
- **Windows.** `PipeTransport` is written (first instance only,
  `reject_remote_clients`) but the current-user ACL is not: that is the one
  `unsafe` Win32 item and is a follow-up (task 3026). The Windows items are the
  `cfg(windows)` ones in `transport.rs` and have not been compiled on a
  Windows host.
- **Not in 3022:** `GET /api/plugins/{id}/log` (the log file is on disk),
  `events.subscribe`, the capability check, approvals, the UI routes and
  `POST /api/plugins/{id}/rpc`. The echo plugin does not call an ungranted
  method yet: nothing is ungranted until 3023.
- **Signal stop.** `naru serve` has no SIGINT/SIGTERM handler (a graceful
  shutdown could hang on open websockets), so a signal stop skips the clean
  sequence. It relies on the plugin exiting within 1 s of socket EOF plus the
  pid-file reap at the next start (a recorded pid is killed only when its
  whitespace-split command line is the manifest entry: same program, same
  arguments). `/api/restart` and a listener error do run the clean sequence
  and release the host lock before the re-exec.
- **Restart route.** `POST /api/plugins/{id}/restart`: unknown id `not_found`,
  a plugin that cannot run (invalid, incompatible, host off) `conflict` with the
  status and reason, else `{"restarting": id}`.
- **Protocol errors.** A plugin that reuses a request id while it is still in
  flight breaks "one `res` per `req`", so it is a protocol error and counts as
  a crash. A crash's `last_error` names the child's exit status when the child
  has exited (the socket closing a moment earlier does not decide the reason).
- **Tests.** `crash_restart_test` (in `host_tests.rs`) runs the echo plugin
  through SIGKILL, `exit`, `hang` (killed by missed pings), `oversize` and a
  clean shutdown, and asserts no process of it is left. The echo plugin also
  takes the arguments `crash-on-start` and `bad-proto` (the environment
  variables `ECHO_CRASH_ON_START` and `ECHO_BAD_PROTO` do the same), so a test
  needs no process-wide environment.

## Built in 3023

Code: `src/core/plugins/manifest.rs` (every rule of the section 2 table,
`Sources::discover`), `approval.rs` (new: `gate`, `approve`, `revoke`,
`set_disabled`, the types), `host.rs` (dynamic entries, the method table and
`dispatch`), the plugin routes in `src/api.rs`, `naru plugin` in `src/cli.rs`,
`Store::plugin_*` and the migration in `src/core/store.rs`
(`MIGRATIONS` index 114, resulting `user_version` 115: `plugin_approvals` and
`plugin_state`), and the echo plugin. No ts-rs type changed.

What exists: the manifest rules, with `invalid` / `incompatible` verdicts and a
reason; discovery (bundled list, `<home>/plugins/<id>/`, symlinks followed,
`NARU_PLUGIN_DEV_MANIFESTS` as extra paths for a non-real home only, validated
and approved like any installed plugin; an installed plugin with a bundled id
replaces it); the approval rule exactly as section 4 words it (union on
approve, no shrink, bundled implicit, a bundled revoke is `validation` naming
`disable`); approve, revoke, disable, enable and rescan acting on processes;
the capability table checked per call before any core code; `projects.list`,
`project.get`, `tasks.list` and `task.get`; `naru plugin
list|show|approve|revoke|restart|disable|enable|rescan`; `GET /api/plugins`
and `POST /api/plugins/{id}/approve|revoke|disable|enable`,
`POST /api/plugins/rescan` (all agent-grade except the GET).

Additions and deviations from the text above:

- **The host always takes the lock.** A serve that is not sandboxed and whose
  lock is free takes `plugins.lock` and binds the socket even when no plugin
  can run (3022 did not). Otherwise a serve whose plugins are all
  `needs_approval`, or that has none yet, could not be found by `naru plugin
  approve` or `rescan`. The sandbox guard and a lock held by another serve are
  unchanged (host off, every plugin `unavailable`); a serve with the host off
  answers approve, revoke, disable, enable and rescan with `conflict`.
- **Statuses.** `disabled` and `needs_approval` join the set. `last_error`
  carries the reason for `needs_approval` (the permissions it wants). A
  `GET /api/plugins` record is `{id, name, version, status, pid, retry_in_ms,
  last_error, approved (true | false | "bundled"), bundled, permissions,
  approved_permissions, new_permissions}`. `approved` is `false` for an
  installed plugin whose manifest asks for more than was approved, with the
  stored list in `approved_permissions`.
- **Checks, ordered.** `protocol` is checked right after `id`, `name` and
  `version`, so a manifest of a future protocol is `incompatible` rather than
  `invalid` for rules that protocol may change. The `id` must equal its
  directory name (the dev manifests' too); a bundled manifest has no directory
  and runs with the home as cwd. `ui` is validated lexically (relative, no
  `..`); whether `ui.dir` exists, and symlinks inside it, are the serving task's
  (3024). Unknown `ui` keys are ignored and `ui` is not kept on the record yet.
  A directory under `plugins/` with no manifest, or an unreadable one, is
  listed `invalid`; dot-directories and plain files are skipped.
- **Compiled-in manifests** are `manifest::BUNDLED` (empty until 3025) and
  `Sources::bundled` is the test seam.
- **Method params.** `projects.list {include_archived?}`, `project.get {id}`,
  `tasks.list {project?}` (the other filters of `GET /api/tasks` are not
  offered), `task.get {id}`. Unknown or mistyped params are `usage`. They call
  the same `Store` functions as the handlers and serialise the same types; core
  errors map through the one `Error::code()` that `ApiError` uses too.
  `events.subscribe` and `unsubscribe` do not exist yet (`usage`).
- **Stop reasons.** approve and enable never stop a plugin; revoke says
  `revoked`, disable `disabled`; a rescan says `revoked` to a plugin that was
  removed or now asks for more than it was approved, and `restart` to one whose
  manifest changed and may still run. A rescan leaves an unchanged manifest's
  plugin alone, including a `failed` one.
- **CLI with no serve.** `approve`, `revoke`, `disable`, `enable` write the
  store directly (the same `approval::*` functions the host calls) and report
  `not_running`; `rescan` is `list`; `restart` stays `unavailable`. With a serve
  the request goes to its API and the answer is its record. `list` and `show`
  read manifests and the table themselves and overlay `status`, `pid`,
  `retry_in_ms` and `last_error` from the serve for the ids it knows.
- **Revoke takes effect at once.** A plugin being stopped for good (revoke,
  disable, removed or widened by a rescan) is flagged before the stop sequence
  starts, so `dispatch` answers `forbidden` to its capability calls during the
  up to 3 s the plugin may take to exit.
- **An installed plugin replaces a bundled one with its id even when its
  manifest is invalid.** The person put it there; the record shows `invalid`
  with the reason, and there is one record per id. A second non-bundled
  manifest with an id already seen is `invalid` (duplicate) and never stops or
  takes over the entry that holds the id in a rescan.
- **A changed manifest needs a rescan.** `list` and `show` read the manifest on
  disk, while a running serve acts on its last scan: after editing a manifest
  run `rescan` before `approve`. `naru plugin` ids that are not valid plugin
  ids are `not_found` without any request.
- **Echo plugin.** After the welcome it calls `core.info`, `projects.list` and
  `tasks.list` and prints `projects.list: ok` and `tasks.list: err forbidden:
  ...`; the tests install it with `projects.read` only.
- **Tests.** `host_tests.rs` installs the echo plugin under a temp
  `<home>/plugins/<id>/` with a store on a temp db: needs_approval is never
  spawned, approve, disable, enable, revoke, persistence across a host restart,
  rescan (new, removed, widened, narrowed) and a bundled plugin; the dispatch
  tests count `unapproved_calls_allowed` over every table method.
  `cli-check.sh` and `api-check.sh` cover the CLI with no serve and the
  agent-grade gate of the new routes.

## Built in 3024

Code: `src/core/plugins/ui.rs` (new: the path chokepoint, content type, ETag,
the CSP string, the log tail), `sdk.js` beside it (served as
`/plugins/sdk.js`), `manifest.rs` (`PluginUi` kept on the spec), `host.rs`
(`ui_source`, `log_tail`), four routes in `src/api.rs`; on the frontend
`pluginRoute.ts`, `plugins.ts` (both pure, with vitest), `pluginStore.ts` (the
one poller), `components/PluginFrame.tsx`, `PluginShell.tsx` (also
`PluginPage`), `PluginDockSync.tsx`, and edits to `App.tsx`, `dockLayout.ts`,
`lastView.ts`, `Sidebar.tsx`, `NavDock.tsx`, `DockLayout.tsx`. The echo
fixture is `examples/plugin_echo_ui/` and `scripts/dev-plugin-echo.sh <home>`
installs it (never into the real home).

What exists: everything section 5 lists for the page and the panel, the status
shells of section 3, and the approval prompt of section 4.

Additions and deviations from the text above:

- **The record.** `GET /api/plugins` records gain `entry` (the prompt shows it)
  and `ui` (`{dir, page: {title, path, nav} | null, panel: {title, path} |
  null, rpc_timeout_ms}` or `null`). `PluginStatus`, `PluginState` and the
  three `PluginUi*` types are generated by ts-rs. A changed `ui` section is a
  changed manifest for a rescan.
- **Static files.** `GET /plugins/{id}/ui/{*file}` resolves through
  `files::safe_path` rooted at `<plugin dir>/<ui.dir>`; `..`, an absolute path,
  a symlink leaving the directory, a directory, a file over 32 MiB, an unknown
  id, a plugin with no `ui` and an `invalid` plugin are all 404. Responses also
  carry `X-Content-Type-Options: nosniff`; `If-None-Match` is answered 304.
  The Host header is written into the CSP, so a Host with a character outside
  `[A-Za-z0-9.:[\]-]` is refused (`validation`): under `--lan` any Host passes
  `guard`, and a `;` there would add a directive. The scheme is `https` only
  with `X-Forwarded-Proto: https`.
- **CSP and CORS confirmed in a browser** (headless Chrome through khora, the
  echo page): the path-scoped `script-src`/`style-src` sources load the
  classic `/plugins/sdk.js`, the module `app.js` and `style.css` in the
  opaque-origin frame, and the frame's own `fetch('/api/projects')` is
  blocked. The single-file fallback is not needed.
- **rpc.** `POST /api/plugins/{id}/rpc {method, params?, surface}` answers
  `{"result": …}`. A bad body, an empty method or an unknown surface is
  `validation`; an unknown id or a plugin with no `ui` is `not_found`; down or
  timed out is `unavailable` (503); a code the plugin raises passes through
  (`forbidden` 403, `usage` 400, `conflict`/`cycle` 409, anything else 500).
- **Log.** `GET /api/plugins/{id}/log?tail=N` (agent-grade) answers `{id,
  log}`, N from 1 to 2000, default 200; no file yet is an empty string.
- **The frame protocol.** Messages are as section 5 words them. A method
  starting `naru.` is the page's own; anything else goes to the rpc route with
  the id and surface of the component's props, never of the message.
  `naru.hello {}` → `{surface, route, theme}` is sent by the SDK when it loads
  (and again after a frame reload); `naru.setRoute {route}`,
  `naru.navigate {hash}` (must start `#/`) and `naru.setContext {label?,
  detail?}` answer `null`; an unknown `naru.*` is `usage`. Events are `route
  {route}` and `theme {vars}`. `window.naru` also has `ready`, a promise that
  resolves after the hello: `surface`, `route` and `theme` are undefined
  before it. The SDK sets the `--naru-*` variables on `<html>` as they arrive.
  A document with no `#k=` key rejects every call with `forbidden`. The whole
  contract is the header comment of `sdk.js`.
- **Live context.** `LiveContextKind` gains `plugin` (the id is the plugin
  id), fed by `naru.setContext`.
- **One poller.** `pluginStore.ts` polls `GET /api/plugins` while anything
  subscribes: every 2 s while a mounted shell's plugin is not `running` or any
  plugin is `starting`/`backoff`, else every 20 s; a hidden tab asks nothing; a
  failed request keeps the last list. After an rpc that found the plugin
  down, a Restart or an Allow, it stays at 2 s for 10 s: the call fails a
  moment before the host reports the crash, so one ask can still say
  `running`. A backoff shorter than a poll (the first three) can pass unseen;
  the frame then simply keeps working. Before the first answer the list is
  unknown, which no reader treats as "no such plugin": the not-found page and
  the dropping of a saved `plugin:<id>` tab both wait for it.
- **`unavailable`** (host off on this serve) is shown as a one-line reason,
  like `disabled`.
- **Dock.** As designed; the details are in `docs/dock.md` ("Plugin panel
  tabs"). The nav rail's panel buttons are built-ins only; plugin pages are rows
  in the sidebar and icons in the rail's page list.
- **Not in 3024:** embedding (`surface: "embed"` is accepted by the rpc route
  and the frame, but no core view mounts one until 3025), `events.subscribe`,
  bundled UI files (a bundled manifest has no directory yet; 3025 adds the
  embedded bundle to `ui_source`).

## Built in 3025

The CC Dashboard is split out as the bundled `cc-dashboard` plugin; the eight
dashboard HTTP routes are gone from core.

Code: `src/core/cc_views.rs` (`CcViews`: the dashboard, per-project and
scorecard caches, the sync gate, the usage cache, the `cc_stamp` watch);
`src/core/plugins/host.rs` (the `cc.*` methods, `events.*`, the `cc.changed`
push); `crates/naru-plugin-client` (the wire codec, moved out of core and
re-exported there, plus an async plugin client: connect with the
`NARU_PLUGIN_*` variables, handle `ui.call`, call core methods);
`crates/naru-plugin-cc-dashboard` (the plugin; it never depends on `core`);
`src/cli.rs` (hidden `naru plugin-run <id>`, which starts the bundled plugin
as a separate process of the same executable); `manifest::BUNDLED` (the
bundled manifests) and `UiFiles::Embedded` in `ui.rs` (served by the same
path rules as files on disk); `frontend/src/plugins/cc-dashboard/` (the three
pages, its own Vite build to `frontend/dist-plugins/cc-dashboard`, embedded by
rust-embed); `examples/plugin_cc_dashboard.rs`; `scripts/build.sh` builds both
bundles. In `src/api.rs`, `GET /api/cc`, `/api/cc/scorecard`, `/api/cc/live`,
`/api/cc/sessions/{id}`, `…/graph`, `…/nodes/{node}/text`, `GET`/`PUT
/api/cc/assignments` and `GET /api/projects/{id}/cc` were removed; `/api/cc/usage`,
`/api/cc/reset` and the two chat routes stay.

Methods (capability `cc.read` unless noted; each returns what its removed HTTP
twin returned; params are strict, an unknown or mistyped key is `usage`):

| Method | Params |
| --- | --- |
| `cc.dashboard` | `{window?}` |
| `cc.project_dashboard` | `{project, window?}` (unknown project `not_found`) |
| `cc.scorecard` | `{since?, until?}` (a bad date `validation`) |
| `cc.live` | `{minutes?}` |
| `cc.usage` | none |
| `cc.session` | `{id}` |
| `cc.session_graph` | `{id, limit?}` |
| `cc.node_text` | `{session, node}` (`not_found`, `validation` for the bodyless session node, `unavailable` for a transcript gone from disk) |
| `cc.assignments` | none |
| `cc.assign` (capability `cc.assign`) | `{session_id, agent_id?, project_id}`; `project_id` is required, null removes |
| `events.subscribe`, `events.unsubscribe` (no capability; one per topic) | `{topics}`; topic `cc.changed` needs `cc.read` |

`cc.changed` is pushed as `{stamp}` only when a `CcViews` sync or reset in this
serve sees the `cc_stamp` move; a subscription starts from the current value,
so an idle subscriber is not woken by another process's ingest. A usage
endpoint that is unreachable is `unavailable` over the socket and the rpc
route (503), where the removed HTTP route answered 502.

The plugin. `naru plugin-run cc-dashboard` connects to the socket and answers
`ui.call` by relaying: a method on its allowlist (the nine `cc.*` methods the
pages use, plus `cc.assignments` and `projects.list`) is sent to core with the
same params and core's `ok` or `err` is returned unchanged; anything else (for
example `tasks.list`) is `usage` and never reaches core. It computes nothing
and holds no state; core's per-call capability check is what grants or refuses.
Manifest (embedded in the crate): id `cc-dashboard`, `entry` `["$NARU_EXE",
"plugin-run", "cc-dashboard"]`, permissions `cc.read`, `cc.assign`,
`projects.read`, a page with nav row, `ui.rpc_timeout_ms` **120000**: the first
dashboard call after a long idle period syncs the transcript index under the
store lock, which can outlast the default 10 s. The UI is served from the
embedded bundle (`UiFiles::Embedded`), with no directory on disk.

Web app. `#/cc[/tab]` redirects to `#/p/cc-dashboard[/tab]` and
`#/cc/sessions/<id>[/timeline|/graph]` to `#/p/cc-dashboard/sessions/<id>[/timeline]`
(session ids percent-encoded). `#/` lands on the plugin when `GET /api/plugins`
shows it `running` or `starting`, else on `#/projects`; on the dock tiers,
where `#/projects` is a panel verb that puts the hash back, `#/` stays and the
Projects panel is revealed in place (a redirect there looped). The landing is
decided once per page load. A running plugin page fills the pane: the app's
`main` drops its padding around the frame (the status shells keep it) and the
frame owns its page padding. The project Dashboard
tab embeds it (`<PluginFrame id="cc-dashboard" route="projects/<id>">`, surface
`embed`; the embed has a fixed height, so it scrolls inside the tab). Moves inside the plugin go through `naru.navigate`, so each view is
a history entry and Back returns to the previous one. The header's plan-limit
chips keep reading `/api/cc/usage`.

Tests: `plugins::host_tests` (the `cc.*` methods against fixtures including
`cc_errors_and_params_follow_the_http_twins`, capability refusal, events), a
parity test through the running plugin (`dashboard_json_diff` 0 fields for 7d
and 30d, global and one project), vitest for `route.ts`, and the shell gates
(`docs/gates.md`: `cc-check`, `api-check`, `cli-check`).

Additions and deviations:

- **(a) Three capabilities, not two.** The dashboard declares `cc.read`,
  `cc.assign` and `projects.read`: the session page's project-assignment picker
  lists projects (`projects.list`).
- **(b) Whiteboards.** The session page's Whiteboards section could not run in
  the sandboxed frame; it moved to the core page `#/live/sessions/<N>/boards`,
  linked from the plugin.
- **(c) Live context.** The plugin sets its context as label and detail under
  kind `plugin`; it no longer carries a session or project id.
- **(d) Parity.** The parity test normalises `generated_at_unix`.
- **(e) Packaging.** Built as the recommended form: the same executable,
  `$NARU_EXE plugin-run cc-dashboard`. The person's answer to the packaging
  question was still open when this was written. Switching to a separate binary
  takes little: the plugin crate is already independent of core, so it needs a
  five-line bin target calling the same entry, plus an installed manifest and
  `ui` directory (`entry` is just a command).
- **(f) Windows.** There is no named-pipe client yet: `run_from_env` returns
  `Unsupported` there. Mac and Unix are unchanged.
- **(g) Stale reaping.** `reap_stale` matches an orphan by the executable's
  basename, so a serve started as `mesa` and then as `naru` would not reap an
  orphan left by the other name.
- **Process count.** Every serve with the plugin host on now has a
  `plugin-run cc-dashboard` child, and `naru plugin list` always holds the
  bundled `cc-dashboard`.

## Built in 3029

Code: `crates/naru-desktop/src/plugins.rs` (pure), `plugin_panes.rs` (the panel,
the poll and the bridge on `Main`), `tests/plugins.rs`,
`scripts/desktop-plugin-live.sh`; `serve.rs` (`post_coded`), `whiteboard.rs`
(`Surface::eval`, `Surface::messages`), `panels.rs`, `panes.rs`, `lib.rs` and
`main.rs` take small edits. Nothing in `src/` (core, api, cli) or the frontend
changed, and no dependency was added. `docs/desktop.md` "Plugin panes" is the
native-side reference: the pane keys, ids, shells and visibility rules.

What exists: the bundled `cc-dashboard` (and any other plugin with a `ui`)
appears in the desktop's `⋯` menu and docks as its own panel, with the same
status shells as section 3 (loading, not installed, restarting with a
countdown, failed with Restart and View log, the approval prompt with Allow,
a reason line) and, while `running`, its sandboxed frame in a web view.

Differences from the web host (section 5):

- **Rust is the page.** There is no page script: the pane's task parses what
  the frame posts and answers it. The rules are `plugins.rs`'s port of
  `plugins.ts` (`parse_frame_message` with the same limits, `classify_request`,
  the reply builders), so the frame protocol is the same. `naru.hello` answers
  `{surface, route, theme}` with the `--naru-*` variables built from the
  applied theme, and a theme change reaches every frame that has said hello as
  the `theme` event. An rpc goes to `POST /api/plugins/<id>/rpc` with the
  pane's own plugin and surface, never anything a message names; its answer's
  `error.code` and `error.message` pass through, a transport failure is
  `unavailable` (and refreshes the list). The per-call timeout is the
  manifest's `rpc_timeout_ms` plus 5 s, for that call only.
- **IPC.** The web view is a host document (`about:blank` origin, loaded with
  `load_html`) holding the frame in an `<iframe sandbox="allow-scripts">`; a
  relay forwards a message from that frame, and only from it, to wry's
  `window.ipc`. WKWebView also exposes `webkit.messageHandlers.ipc` to
  subframes, so the sandboxed frame could post to the IPC directly. That is
  acceptable only because the native side implements exactly the frame
  protocol, the per-load key check included, and takes the plugin, surface and
  rpc target from the pane's own state. Keep it that way.
- **A page is a dock panel.** The desktop has no page router for plugins, so a
  manifest's `ui.page` opens as `plugin-page:<id>` beside a `ui.panel`'s
  `plugin:<id>`; the surface the frame is told is `"page"`.
- **Navigation is confined by the handler**, not by the frame's own limits:
  `plugins::navigation_allowed` refuses everything but `about:blank`,
  `about:srcdoc` and the plugin's own UI files, for the sandboxed frame too, so
  the web's limit on a frame navigating itself away does not apply here. A
  manifest path that needs percent-escaping is therefore refused too.
- **`naru.navigate`**: `#/p/<own id>[/<rest>]` records the route (and pushes a
  `route` event when it changed and the frame is ready); a hash naming a route
  the desktop has a screen for (`projects/3`, `projects/3/dashboard`, `inbox`,
  by `route::effective`) opens it through `Main::open`; anything else,
  another plugin's page included, is ignored. The reply is `null` in every
  case.
- **`naru.setContext`** is accepted and kept on the pane; nothing in the
  desktop reads a live context, so it is otherwise unused.
- **No deep link, no route persistence, no embed.** The frame's route lives
  with the pane for the session; a relaunch rebuilds the pane (it is in the
  saved dock) with an empty route. There is no `#/p/<id>` address, no last-view
  memory and no project embed surface.
- **Hidden behind overlays.** A native view covers GPUI content in its bounds,
  so the web view is hidden while the `⋯` menu or the project switcher is open
  and while the pane is not its group's shown tab, and shown again without a
  reload. The layout menu's popover is not counted (the whiteboard's rule).
- The native dashboard (`src/cc.rs`) still exists and is the dashboard route;
  the plugin's page is an additional panel, not a replacement.
