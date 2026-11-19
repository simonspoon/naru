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
  all` byte-identical (use versions and features naru already has).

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
and, until its screen is built, "Not built yet"; a project shows its board.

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

## Tests

Headless tests use GPUI's `TestAppContext`; because the data thread is a real
thread, each calls `cx.executor().allow_parking()` first, and a test that
waits for data polls `run_until_parked` against a deadline. `tests/data.rs`
is the only test in its binary because it sets `NARU_DB` for the process.
`tests/shell.rs` and `tests/board.rs` find elements by the ids above (as GPUI debug selectors, set
beside each AX id) and clicks and types through the test platform.
