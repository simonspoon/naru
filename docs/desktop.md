# Native desktop app (`crates/naru-desktop`)

The GPUI app that will replace Naru.app (plan:
`~/.naru/workspace/reports/naru-gpui-native-plan.md`). A second workspace
member that the root `cargo build/test/clippy` never compiles
(`default-members`); every command here names it with `-p naru-desktop`.
macOS only.

```bash
scripts/dev-desktop.sh            # build (debug) and run on the dev env: ~/.naru-dev, serve :7771
cargo test -p naru-desktop        # headless; needs `cargo build --bin naru` first
scripts/desktop-check.sh          # the gate (docs/gates.md)
scripts/desktop-live.sh           # loki check of the running app (see Shell below)
scripts/desktop-board-live.sh     # loki check of the board and task panel (see Board below)
scripts/desktop-inbox-live.sh     # loki check of the inbox and the kb (see Inbox and Knowledge base below)
scripts/desktop-live-hub-live.sh  # loki check of the live hub and the mic shortcut (see Live hub below)
scripts/desktop-live-audio-live.sh  # loki check of native live audio, BlackHole 2ch only (see Live audio below)
scripts/desktop-live-board-live.sh  # loki check of the live whiteboard (see Whiteboard below)
```

## Rules

- **The app calls the `core` function the CLI calls**, never HTTP, for
  everything in the db. A write side effect that lives only in an `api.rs`
  handler (seen: `update_task` → `dream_after_close`) moves into `core`, as
  its own task, before a screen relies on it. Recon every write path before
  porting a screen.
- **Only what stays in serve goes over HTTP** (`serve.rs`): live sessions,
  leases, pushes, listen, audio. The URL is `NARU_SERVE_URL`, else
  `http://127.0.0.1:7777`.
- **A debug build never runs on the real install** (`guard.rs`). It exits 1
  before opening anything when the db or the naru home it would open is (or
  is inside) `~/.naru`, `~/.mesa` or `~/Library/Application Support/{naru,mesa}`
  — compared with symlinks resolved (a dangling one included) and case
  ignored — or when the serve URL names port 7777. With nothing set both paths resolve to the real install, so
  that is refused too; so is a throwaway `NARU_DB` with no `NARU_HOME`. The
  data thread runs the same check before it opens the store. A release build
  is the real app and is not guarded.
- **Dependencies must not move naru's tree**: the lockfile is shared, so a
  new desktop dependency keeps `cargo tree -p naru -e normal,build --target
  all` byte-identical (use versions and features naru already has). A
  crate naru's tree does not hold (`global-hotkey`, task 2896) is fine when
  only this crate depends on it: it adds lockfile entries, not naru edges.

## Pieces (phase 2, naru task 2892)

| Module | What |
| --- | --- |
| `guard.rs` | The dev guard above. |
| `data.rs` | One thread (`naru-data`) owns the `Store` (`Store::open_default`); the UI sends it closures with `Data::call` and awaits the answer. It polls `PRAGMA data_version` (`Store::data_version`) every 500 ms and sends on `Changes` when **another** connection committed. The number does not move for the app's own writes: a screen that writes reloads itself. |
| `serve.rs` | `Serve::get` / `Serve::post`: blocking `ureq` (no default features, as `core::audio`), JSON in and out, serve's `error.message` in the error. Call it off the main thread. |
| `layout.rs` | `<naru home>/desktop/layout.json`: the screen to reopen (`dashboard` on the first launch ever), the window bounds, and a free-form `panels` map each screen fills. Missing or damaged = first-launch layout; saved by temp file + rename. The window's position and content size are saved whenever they change while it is windowed (not maximized or fullscreen) and used at the next launch, unless the saved rect is under 200 pt a side or touches no display, which opens it centered. |

## Shell (phase 3, task 2893)

`Main` is the app shell: a gpui-component `DockArea` (left dock = the nav,
center = the current screen), the project switcher over it, and the person's
theme. The center shows the route's name (the project's name for `projects/<id>`)
and, until its screen is built, "Not built yet"; a project shows its board,
`inbox` and `kb` their screens.

| Module | What |
| --- | --- |
| `route.rs` | The routes (`dashboard`, `inbox`, `kb`, `library`, `workflows`, `agent-watcher`, `settings`, `projects/<id>`, as the web UI names them), their labels, the saved-route fallback and the switcher's filter. Pure. |
| `panels.rs` | `NavPanel` and `ScreenPanel`, registered with `register_panel` so a saved dock can rebuild them. They only draw what `Main` holds. |
| `theme.rs` | `resolve` (the setting to a `naru::core::Theme`), `colors` (its nine slots and core's derived `--edge-rgb`, `--panel-raised`, `--on-accent` onto gpui-component's `ThemeColor`) and `apply`. Core derives; this only maps. |

- **Nav**: the globals, then the projects from `Store::list_projects` (the call
  `naru project list` makes; archived ones hidden). Reloaded on every `Changes`.
- **Screen**: choosing a row sets `layout.screen` and saves the layout. A
  launch opens the saved screen (`dashboard` when there is no layout file); a
  saved `projects/<id>` whose project is gone opens the dashboard, and the
  saved value is left alone so the project is where it was if it returns.
- **Theme**: read on the data thread with `naru::core::theme::appearance`, at
  startup and on every `Changes`. `custom-<n>` is that theme, a built-in id is
  `Theme::builtin`, `system`, nothing or an unknown id is the built-in dark or
  light following the window (and re-follows when the window's appearance
  changes).
- **Layout**: the dock's `DockAreaState` (serde) is stored at
  `layout.panels["dock"]` and written whenever the dock reports `LayoutChanged`
  (a resize, a moved panel) and no value changed. A missing dock state, one that does not
  parse, is of another `DOCK_VERSION` or lacks either panel opens the default
  layout (nav 240 pt on the left). The panels cannot be closed.

Accessibility ids (`.accessibility_id`, plus `.aria_label` = the visible text;
GPUI builds its AX tree only after the first query, so the live script makes
one throwaway `loki tree` first):

| Id | Element |
| --- | --- |
| `nav-<route>` | A global nav row (`nav-dashboard`, `nav-kb`, …) |
| `nav-project-<id>` | A project's nav row |
| `screen-title` | The center's heading |
| `switcher`, `switcher-input`, `switcher-row-<id>` | The cmd-k overlay, its text input, a matching project |

Keys (GPUI actions bound in `lib.rs::init`, key contexts `Shell` and `Nav`):

| Key | Does |
| --- | --- |
| cmd-k | Open the switcher (again: close it) |
| in the switcher | type to filter by case-insensitive substring of the name; up / down moves the highlight, enter opens the project, escape closes (a capture-phase action on the overlay, since the text input swallows these keys) |
| up / down (nav focused) | Move the nav's selected row through the globals and the projects as one list |
| enter (nav focused) | Open the selected row |

`scripts/desktop-live.sh` (macOS, loki; one UI verifier at a time) expects the
app already running via `scripts/dev-desktop.sh`. It finds the window titled
`Naru`, makes one throwaway `loki tree` query, asserts the number of
`nav-project-*` ids equals the length of `naru project list` on the dev db,
clicks one project row and asserts `screen-title` shows its name; exit 1 on a
mismatch. It is not part of `desktop-check.sh` (it needs a display and the app).

## Board (phase 4, task 2894)

`projects/<id>` shows the project's board (`board.rs`); every other route keeps
its placeholder. The board holds `Store::list_tasks(Some(id))` (the call
`naru task list --project` makes) in four columns, backlog / todo /
in_progress / done, in the store's order (`sort_order`, id). `done` is
newest-`updated_at` first, capped at 20 cards with the full count in its
header; cancelled tasks are in no column (as on the web). A card is `#id`, the
task's `name`, its priority and a `blocked` marker. Columns scroll. The pure
parts (`columns`, `parse_tags`) are unit tested.

Clicking a card opens the task panel beside the board: the description (a
multi-line input, Save), one button per status and per priority (each saves on
click), the tags (a comma-separated input, Save; split, trimmed, empties
dropped, as `parseTags` in `frontend/src/tags.ts`), a close button (escape
closes too, also from inside a field) and the last write's error.

- **Writes**: every edit runs on the data thread as
  `core::receipt::update_task(store, id, &TaskPatch{..})`, the chokepoint the
  CLI and the API call. When it moved the task into `done` from another
  status, `core::project_memory::dream_after_close` follows, best-effort,
  exactly as `naru task update` does (it was already in `core`; nothing
  moved). A failed write shows `<code>: <message>` (e.g. `conflict: task 3 is
  blocked by open task(s) 4; ...`) in the panel.
- **Refresh**: the app's own commits do not move `data_version`, so a write
  reloads the board itself (also on failure, so the board shows what the db
  holds); another process's commit arrives as a `Changes` and reloads the open
  project's tasks, so a `naru task update` shows within the 500 ms poll. A
  reload that fails keeps the board already loaded. A selected task that is
  gone closes the panel; an outside edit to the selected task's description or
  tags shows in its field unless the person has typed over it.

| Id | Element |
| --- | --- |
| `board` | The four columns |
| `board-column-<status>` | A column; label "Todo (3)" |
| `task-card-<id>` | A card; label = the task's name |
| `task-panel` | The open panel |
| `task-panel-status` | Row of status buttons; label = the current status (`in_progress`) |
| `task-status-<status>`, `task-priority-<priority>` | The buttons |
| `task-description`, `task-description-save` | The description field, its Save |
| `task-tags`, `task-tags-save` | The tags field, its Save |
| `task-panel-close`, `task-panel-error` | Close; the last write's error (only while there is one) |

`scripts/desktop-board-live.sh` (macOS, loki, the running dev app) creates a
throwaway project with one task, opens the project and its card, clicks
`task-status-in_progress` and asserts `naru task show` reads it within 2 s, then
runs `naru task update --status backlog` and asserts `task-panel-status`
follows within 2 s (timed); it deletes the project (and task) on exit. Not part of
`desktop-check.sh`.

## Inbox (phase 5, task 2895)

`inbox` shows `Store::list_inbox_items(None)` (the call `naru inbox list`
makes; newest first) in three views, **New**, **Read** and **Archived**, as
the web page slices it (`inbox.rs::view_of`: archived outranks read). The
view is screen state, not a route, and not saved. A row is the item's origin
(`#<task> <task name> · <project>`), its meta line (`#id`, kind, sent,
author, `unread`), an archived line in the Archived view (outcome, the task
it became, the reason) and a 240-character preview of the raw body; unread
rows carry an accent bar.

Clicking a row opens it (again: closes it) to its body (gpui-component's
markdown view) and the actions; the open item stays on the view it was opened
from until it is closed, as on the web. Changing view or leaving the screen
closes it.

- **Read**: an unread item still open after `READ_DWELL` (3 s, the web's
  `READ_DWELL_MS`) is marked with `Store::mark_inbox_item_read`. Every open
  and close starts a new opening, so the timer of an earlier one never
  counts. A failed mark is only logged (ambient, as on the web).
- **Archive / Put back**: `Store::set_inbox_item_archived(id, bool, None,
  None)` (no reason or outcome; those stay on the CLI). **Assign to…** shows
  one button per project; a click is `Store::assign_inbox_item` (the item
  becomes a backlog task there and is archived as converted; hidden once
  converted). **Delete**: `Store::delete_inbox_item`, no confirmation (the
  contract). These are exactly the CLI's calls, none with a side effect
  outside the store. A success closes the item; a failure shows `<code>:
  <message>` in `inbox-error`. Either way the list reloads; another
  process's commit reloads it within the 500 ms poll.
- Not ported: read aloud (`/api/inbox/{id}/speak`, audio over serve) and the
  unread badge on the nav row.

| Id | Element |
| --- | --- |
| `inbox` | The screen |
| `inbox-tab-<new\|read\|archived>` | A view; label "New (3)" |
| `inbox-item-<id>` | A row's header (click to open or close); label = the preview |
| `inbox-body` | The open item's markdown |
| `inbox-archive`, `inbox-assign`, `inbox-delete` | The open item's actions (archive's label is "Put back" when archived) |
| `inbox-assign-<project id>` | A project in the assign picker |
| `inbox-error` | The last write's error |

## Knowledge base (phase 5, task 2895)

`kb` lists every note (`core::kb::list` over `core::kb::kb_dir()`, the call
`naru kb list` makes; read off the main thread), newest `updated` first,
ties by path, with a chip per topic (and All) that filters it. Clicking a
note opens its page (`core::kb::show`, as `naru kb show`): title, topic,
updated, tags, path, sessions and the body; Back returns to the list. The kb
is files, so a `Changes` does not reload it: opening the screen or Refresh
does (and re-reads an open note). Read only: ask, merge, dupes and the front
page's stats and bubble map stay on the CLI and the web page.

The body is cut at its ATX headings (`kb.rs::blocks`; a `#` line inside a
CommonMark code fence is not one, setext headings are left to the markdown
view). Each heading is drawn by the screen as its own element, role heading,
labelled with its text (code and emphasis markers dropped), so a live check
can read it; the text between them is gpui-component's markdown view.

| Id | Element |
| --- | --- |
| `kb` | The list screen |
| `kb-topic-all`, `kb-topic-<topic>`, `kb-refresh` | The chips; label "gpui (4)" |
| `kb-note-<path>` | A note row (`kb-note-topics/t/s.md`); label = its title |
| `kb-note`, `kb-note-title`, `kb-back` | The note page, its title, Back |
| `kb-heading-<n>` | The note's n-th heading (from 1); label = its text |

`scripts/desktop-inbox-live.sh` (macOS, loki, the running dev app) files a
throwaway item, opens Inbox and the item, clicks `inbox-archive` and asserts
`naru inbox list` reads it archived within 2 s and the Archived view shows it;
then writes a throwaway note under the dev kb, opens it and asserts
`kb-heading-1` / `kb-heading-2` carry its two headings and a fenced `#` line is
no `kb-heading-3`. It removes what it made on exit. Not part of
`desktop-check.sh`.

## Live hub (phase 6, task 2896)

`live` (a global route, "Live", after the kb) is the live conversation over
serve (`live.rs`). Everything goes through `serve::Serve` off the main thread,
as the web Live page does; no audio device is opened until Join (native
capture, playback and captions are Live audio below; the whiteboard is a later part).

- **Poll**: `GET /api/live` every 1.5 s (and at once after Start, End or Send),
  with the turn cursor (`?after=<last turn id>`) once a session's turns are
  held; a cursor taken for another session is dropped and the poll repeats from
  the start. Polling starts only when `Main::attach_live(Serve, cx)` is called
  (`main.rs` does, with `Serve::from_env()`), so the headless tests of the other
  screens never reach serve. Serve being unreachable shows in `live-error`
  and clears with the next good poll.
- **Screen**: the session (`Session #5 · live`, or `No live conversation`),
  Start (`POST /api/live`, `{}`: no project, and it spawns the live agent like
  the web page's button) when there is none, End (`DELETE /api/live`) when there
  is one, the turns oldest first (who and text; scrolls and follows the
  bottom; the transcript clears when the session ends) and a typed line with Send (enter sends too): `POST
  /api/live/utterance` with only `{"text"}` (no `client`: a differing client
  id gets a 409 while another browser holds the speaker claim). The last
  failed action shows in `live-error`.
- **Mic switch**: naru-audio owns the mute (`docs/live.md`, "The mic control
  client"). While a session is live the app holds one `role: "control"` socket
  on `<serve>/v1/audio/live`, `conversation` = the session id as a decimal
  string, on its own thread (`MicLink`, tungstenite over a std `TcpStream`),
  reconnecting with 0.5 s..5 s backoff and closed when the session ends. Its
  `start` asks for `live` the first time (joining opens the microphone, as the
  page does), later the last mode the server told. A press sends only
  `{"type":"mode","mode":"muted"|"live"}` (live mutes; any other mode goes
  live); the shown mode changes only on the server's `state`, and a `state`
  whose `seq` is not above the last since `ready` is ignored (`SeqGate`). Until
  the first `state`, and while the socket is down, the switch reads
  "Connecting to naru-audio…", its label is `connecting` and it does nothing.
  An `error` event from naru-audio (a refused join, say) is logged and shown in
  `live-error` until the next `state`. A typed line already on its way blocks a
  second send until serve answers.
- **App-wide indicator**: `live-mic-indicator`, a small chip at the foot of
  the nav (so on every screen, covering no content), shown while a session has a socket, with the same
  label as the switch.
- **Shortcut**: Ctrl-Opt-Cmd-M (naru-mac's), registered with `global-hotkey`
  in `main.rs` on the main thread (a macOS requirement; never in headless
  tests), works while another app is frontmost and does not activate the
  window. It calls `Main::toggle_mic`, the switch's path: with no live session
  or no connected socket it logs a line and does nothing. A chord that cannot
  register (another app holds it) is logged and the app runs without it.

| Id | Element |
| --- | --- |
| `live` | The screen |
| `live-session` | The session line; label = its text |
| `live-start`, `live-end` | Start (no session) / End (a live one) |
| `live-turn-<id>` | A turn; label = `You: <text>` or `Naru: <text>` |
| `live-input`, `live-send` | The typed line and its Send (only while live) |
| `live-mic` | The mic switch; label = `connecting`, `live` or `muted` (the mode name for any other) |
| `live-mic-indicator` | The app-wide chip; same label |
| `live-error` | The last poll's or action's error (only while there is one) |

`cargo run -p naru-desktop --example live-mode` (a dev helper) reads the mode
from outside the app: it joins the live session's conversation on
`$NARU_SERVE_URL/v1/audio/live` as a second control socket and prints
`{"session":N,"mode":"muted"}`, exit 1 when there is no live session or no
`state` within 5 s; it refuses the real install's port.

`scripts/desktop-live-hub-live.sh` (macOS, loki, the running dev app, dev serve
:7771 and dev naru-audio :7871) starts a throwaway session with `naru live
start --no-agent`, opens Live, asserts `live-mic` agrees with the helper, brings
Finder to the front, presses Ctrl-Opt-Cmd-M with `loki key` and asserts the
helper reads the other mode within 2 s, Finder is still frontmost, and
`live-mic` and `live-mic-indicator` read it; a second press must put it back.
It ends the session on exit. The chord is global: do not run it while naru-mac
or another app binds Ctrl-Opt-Cmd-M. Not part of `desktop-check.sh`.

### Live audio (part B)

The app is the audio client the web page and naru-mac are: it joins the live
conversation's audio, captures the microphone, speaks Naru's turns and shows
them as captions. All the mechanics are naru-audio's (`live-protocol.md`).

- **Devices (a hard rule, `devices.rs::choose`).** A debug build opens only the
  device named exactly `BlackHole 2ch`, for input and for output. When either
  is missing, joining fails with `live-error` ("no input device named
  \"BlackHole 2ch\": a debug build opens only that device ...") and nothing is
  opened or dialled: there is no fallback to the default microphone or
  speakers. A release build uses the system defaults. Both devices are decided
  before either is opened, and each opened device is logged to stderr (name,
  rate, channels). cpal (`CpalIo`) captures (any channel count and
  sample format, averaged to mono, linear-resampled to 16 kHz s16) and plays
  (mono, resampled to the device rate); `resample.rs` is the one resampler.
- **Join / Leave (`live-join`, label `joined` / `not joined`).** Join opens the
  devices and a `role: "audio"` socket (`audio.rs`) on `<serve>/v1/audio/live`:
  the session's conversation, `typed_frames: true`, 16 kHz s16le, `mode` = the
  mic's current mode (naru-audio's own, from the control socket; with it unknown Join
  waits, showing an error in `live-error` to press again, rather than guess `live`
  and open a muted conversation); serve fills the listen model. `joined` turns
  true on naru-audio's `ready`, and then the app claims the speaker:
  `POST /api/live/speaker {client}`, `client` = a stable `desktop-<128 random
  bits>` kept in the layout file (key `liveClient` in `panels`). The claim is
  re-sent on `ready`, whenever the mic's state goes `live` (un-muting), and on a
  poll once the last one is `SPEAKER_REFRESH` (4 s) old while serve names this
  client as the speaker. Leave is `POST /api/live/leave {client}` and closes the
  socket and the devices; the session ending does the same. A device or socket
  failure ends the join with the error shown, gives the voice back (a leave), Join again to retry (the audio
  socket does not reconnect by itself; the mic control socket does).
- **Capture**: microphone frames go out as `0x00` + samples, 100 ms each, once
  `ready`. naru-audio's `utterance` events are posted as
  `POST /api/live/utterance {text}` (no `client`, so no 409).
- **Voice**: the due Naru turn is the oldest one with words that is not played,
  not already taken in hand, newer than the page at join (history is never
  spoken) and whose speaker is null or this client (`next_speak`, `may_speak`).
  One at a time: `speak` (id = the turn id; serve fills voice and model), then
  the `speak_audio` chunks are queued to the output device at their rate,
  `agent_speaking` true at the first and false when the device has played all
  of it, the played audio streamed back as `0x01` speaker reference at
  playback pace, then `POST /api/live/turns/<id>/played`. Leaving, the session
  ending, a `cancelled` chunk, or an `error` for the current speak (one for any
  other speak is ignored) stops the playback and sends `agent_speaking: false`,
  so the mic reopens. A cancelled speak is not marked played and the next due
  turn goes on; a speak that ends with no audio at all is marked played (it has
  nothing to say); a refused speak (`unknown_voice`, ...) shows in `live-error`,
  is not retried and its turn shows in full.
- **Captions** (`caption.rs`, a port of `frontend/src/liveCaption.ts`): the turn
  being spoken reveals word by word, the share shown being the samples the
  device has played over the total (the total once the last chunk is in, else
  estimated from the text at 14 characters a second, capped at 95%); a turn this
  client is about to speak is held at nothing; every other turn (history, played,
  another speaker's, not joined) is shown whole, and a finished one in full.
  The transcript rows and `live-caption` (the newest Naru turn with words) both
  show the caption text, so their labels read it.

| Id | Element |
| --- | --- |
| `live-join` | Join / Leave; label `joined` or `not joined` |
| `live-caption` | The newest Naru turn as captioned (label = the text shown so far) |

`scripts/desktop-live-audio-live.sh` (macOS, loki, the running dev app, dev serve
and dev naru-audio, **BlackHole 2ch present** or it FAILs) starts a throwaway
session, presses Join (`live-join` reads `joined`), `naru live say`s a turn and
asserts it gets `played_at` within 40 s and `live-caption` reads its full text,
speaks a sentence into `say -a "BlackHole 2ch"` and asserts a user turn with one
of its words lands, then presses Leave. The dev config (`~/.naru-dev/config.json`)
needs a `speech` section with a non-cloning model (e.g. `kokoro-v1.0`,
`bm_george`): naru-audio's default model has no voices and `speak` fails with
`unknown_voice`. BlackHole is a loopback, so the app's own speech also reaches its
microphone (the echo reference and `agent_speaking` exist for that). Not part of
`desktop-check.sh`.

### Whiteboard (part C)

Boards are what an agent pushes with `naru live board push` (markdown, html, an
image, a template, ...). The Live screen shows them beside the conversation:
`GET /api/live`'s bodiless `boards` (oldest first, up to the newest twenty) and
the one showing loaded from `GET <serve>/api/live/boards/<id>/render`, a document
under the render CSP, in a web view.

- **Which board shows** (`whiteboard.rs`, a port of `frontend/src/liveBoard.ts`,
  unit tested): each push replaces what is showing. A board id the view has not
  seen jumps to the newest, even from a step back; a poll with nothing new keeps
  the step (clamped, as the window slides); an empty list (the session ended,
  boards cleared) resets the view. Prev / next step one board and stop at the
  ends (no wrap).
- **Native parts**: `live-board-prev`, `live-board-next` and the label
  `live-board`, `<n>/<total>: <title, else kind>` (`2/3: Plan`) or `No board`.
  They are drawn by the app and stay observable through the accessibility tree.
- **The web view** is `gpui-webview` 0.10.0 (wry's WKWebView), a native view
  attached to the GPUI window and positioned over the `live-board-web` area
  (it follows the area's bounds on every layout). It is made on the first render
  that needs it (`Main::set_board_surface`, called by `main.rs` with
  `whiteboard::web_factory()`; headless tests never call it, and use a recording
  `Surface` instead). If it cannot be made, `live-error` says so and the rest of
  the screen works.
- **Visibility** (`whiteboard::web_visible`, applied in `Main`'s render): shown
  only on the Live screen with a board and with no overlay open. Leaving the
  screen, the session ending (no board) or opening the cmd-k switcher hides it,
  because a native view stays where it was put and, on gpui-pre, covers GPUI
  content in its bounds, popovers included.
- **Navigation is confined** (`whiteboard::navigation_allowed`, unit tested with
  prefix and dot-segment tricks): an agent-pushed html board is arbitrary markup,
  so the web view's navigation handler allows only `about:blank`, `about:srcdoc`
  and `<serve>/api/live/boards/<digits>/...` (no `..` or escapes). wry gives the
  handler only the URL, so this covers subframes as well as the main frame: a
  board's own iframes may load blank pages and other board routes, nothing else.
  A load the view refuses is shown in `live-error` and retried on the next render.
- **Limitations**: the native view is not clipped by GPUI (only the area's own
  bounds); it covers GPUI tooltips and menus inside its area (none are used there
  today); the board's content is not in the app's accessibility tree (WKWebView
  does not expose it to loki), so the live check compares screenshot crops.
  `gpui-webview` pulls wry and platform crates into `Cargo.lock` only; naru's
  own tree is unchanged (checked with `cargo tree -p naru -e normal,build
  --target all`).

| Id | Element |
| --- | --- |
| `live-board-prev`, `live-board-next` | Step back / forward |
| `live-board` | The label `2/3: Plan` or `No board` |

`scripts/desktop-live-board-live.sh` (macOS, loki, sips, the running dev app and
dev serve) starts a throwaway session, pushes a markdown and an html board, and
asserts the label follows (`2/2: Page`, stepping to `1/2: Notes`, no wrap, a third
push jumping to `3/3: Third` from a step back), that the board area of a window
screenshot holds real content for each board and a different picture per board,
and that the area no longer holds the picture on the Inbox and holds it again on
return. Not part of `desktop-check.sh`.

## Tests

Headless tests use GPUI's `TestAppContext`; because the data thread is a real
thread, each calls `cx.executor().allow_parking()` first, and a test that
waits for data polls `run_until_parked` against a deadline. `tests/data.rs`
is the only test in its binary because it sets `NARU_DB` for the process.
`tests/kb.rs` is alone in its binary too (it sets `NARU_KB_DIR`), and the
inbox tests drive the dwell with `advance_clock`. `tests/live.rs` runs against one loopback stub that is both serve (HTTP) and
naru-audio (a WebSocket), and drives the 1.5 s poll with `advance_clock`.
`tests/shell.rs`, `tests/board.rs`,
`tests/inbox.rs`, `tests/kb.rs` and `tests/live.rs` find elements by the ids above (as GPUI debug selectors, set
beside each AX id) and clicks and types through the test platform.
