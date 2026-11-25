# Native desktop app (`crates/naru-desktop`)

The GPUI app that will replace Naru.app (plan:
`~/.naru/workspace/reports/naru-gpui-native-plan.md`). A second workspace
member that the root `cargo build/test/clippy` never compiles
(`default-members`); every command here names it with `-p naru-desktop`.
macOS only.

```bash
scripts/dev-desktop.sh            # build (debug) and run on the dev env: ~/.naru-dev, serve :7771
scripts/desktop-app.sh [--install [DIR]]  # release build → target/release/Naru Desktop.app; --install puts it in /Applications (the person runs that; see Mac app below)
cargo test -p naru-desktop        # headless; needs `cargo build --bin naru` first
scripts/desktop-check.sh          # the gate (docs/gates.md)
scripts/desktop-live.sh           # loki check of the running app (see Shell below)
scripts/desktop-board-live.sh     # loki check of the board and task panel (see Board below)
scripts/desktop-task-panel-live.sh # loki check of the task panel's sections, column collapse and header description (see Board below)
scripts/desktop-inbox-live.sh     # loki check of the inbox and the kb (see Inbox and Knowledge base below)
scripts/desktop-inbox-speech-live.sh  # loki check of the inbox read-aloud (needs scripts/dev-audio.sh)
scripts/desktop-live-hub-live.sh  # loki check of the live hub and the mic shortcut (see Live hub below)
scripts/desktop-live-audio-live.sh  # loki check of native live audio, BlackHole 2ch only (see Live audio below)
scripts/desktop-live-board-live.sh  # loki check of the live whiteboard (see Whiteboard below)
scripts/desktop-live-pen-live.sh    # loki check of the whiteboard pen (see "The pen" below)
scripts/desktop-chat-live.sh        # loki check of the Chat panel: scroll and jump pill, auto-hiding composer, Auto/Draft, a pasted or attached picture (see "The Chat panel" below)
scripts/desktop-chat-follow-live.sh # loki check: a following Chat transcript keeps its newest turn in view when it shrinks (see "The Chat panel" below)
scripts/desktop-cc-live.sh        # loki check: dashboard totals equal `naru cc summary` (see CC Dashboard below)
scripts/desktop-agent-watcher-live.sh  # loki check: the watcher's jobs and queue equal dev serve's feed (see Agent watcher below)
scripts/desktop-agent-watcher-hover-live.sh  # loki check: hover messages and tool-call chips from a real session (see Agent watcher below)
scripts/desktop-watcher-mark-live.sh  # loki check: the watcher's centre mark is drawn and moves with the nav mark off (see Agent watcher below)
scripts/desktop-ambient-live.sh   # loki check: the Ambient rows equal dev serve's ambient log (see Ambient below)
scripts/desktop-artifacts-live.sh # loki check of the project Artifacts tab (see Artifacts below)
scripts/desktop-files-tree-live.sh # loki check: the project Files tab's tree rows equal tree_level, expand works, a file's first line shows (see Files below)
scripts/desktop-files-editor-live.sh # in-app input (task 3003) check: the Files editor types, marks dirty, Cmd-S writes the file and clears it, Ctrl-G 3 reads 3:1 (see Files below)
scripts/desktop-files-tabs-live.sh   # loki check: three files make three tabs, a close leaves two, Split makes files-pane-right, the tabs survive a tab switch (see Files below)
scripts/desktop-files-find-live.sh   # loki check: Cmd-F ZEBRA reads 1 of 3, Replace all with OKAPI and Cmd-S leave 0 ZEBRA and 3 OKAPI on disk (see Files below)
scripts/desktop-files-search-live.sh # loki check: Cmd-P zeb lists zebra.txt first, Cmd-Shift-F OKAPI-<pid> lists exactly the 2 fixture hits and a click opens the file at its line (see Files below)
scripts/desktop-files-ops-live.sh    # loki check: new a.txt, rename to b.txt, drag into sub/, delete; disk and tree rows agree within 2 s after each (see Files below)
scripts/desktop-git-status-live.sh   # loki check: 1 modified + 1 untracked make 2 git-file rows in Changes / Untracked; Stage shows in git status within 2 s; a confirmed Delete leaves the working tree clean (see Git below)
scripts/desktop-git-worktree-live.sh # loki check: pick a linked worktree in Refs, stage there (main untouched), Tree layout, cmd-click multi-select + Stage selected, files filter (see Git below)
scripts/desktop-git-refs-live.sh     # loki check: create a branch through the form, switch to it, stash a change and pop it back, switch to main and delete the branch; git agrees after each (see Git below)
scripts/desktop-files-watch-live.sh  # loki check: touch new.txt shows its row in 2 s, an outside overwrite reloads a clean file in 2 s, unsaved edits raise the changed-on-disk bar (see Files below)
scripts/desktop-terminal-live.sh     # loki check: the Terminal tab echoes a marker into terminal-grid in 2 s, pwd is the local_path, tput cols follows a window resize, exit shows the closed banner and reconnect restarts (see Terminal below)
scripts/desktop-terminal-panes-live.sh # loki check: split right makes 2 terminal-grid and one more shell, an exported variable survives a trip to the Board tab, close leaves 1 grid and one shell fewer (see Terminal below)
scripts/desktop-fonts-live.sh     # loki check: two bundled launches crop the nav identically, one with NARU_DESKTOP_SYSTEM_FONTS=1 differs (see Styling tokens below)
scripts/desktop-settings-live.sh  # loki check: the project Settings tab's writes reach `naru project show` (see Project settings below)
scripts/desktop-prefs-live.sh     # loki check: the global Settings tabs and their writes reach the dev config and db (see Settings below)
scripts/desktop-library-live.sh   # loki check: the Library's items and scripts reach the db and a run streams from dev serve (see Library below)
scripts/desktop-library-hooks-live.sh # loki check (app started with a throwaway HOME): adopt an orphan hook, its switch and panel write settings.json, export through a save panel, import a bundle through an open panel with a per-item pick (see Library below)
scripts/desktop-workflows-live.sh # loki check: the Workflows screens and canvas drive the db and a run goes through dev serve (see Workflows below)
scripts/desktop-workflows-parity-live.sh # loki check: export and import through the native panels, the typed inspector, History diff and restore (task 2965)
scripts/desktop-create-task-live.sh       # loki check: the create-task form's creates reach `naru task show` (see Create task below)
scripts/desktop-project-dashboard-live.sh # loki check: a project's Dashboard tab equals serve's project-scoped dashboard (see Project dashboard below)
scripts/desktop-nav-custom-live.sh        # loki check: a drag reorders the nav and `naru project list`, a collapsed subtree survives a relaunch, nav-toggle hides and shows the nav (see Nav arrangement below)
scripts/desktop-nav-mark-live.sh          # loki check: the nav mark is drawn and moves by default, Settings > Appearance prefs-nav-mark hides it (config nav-mark off) and shows it again (key removed), see Nav arrangement below
scripts/desktop-dock-toggle-live.sh       # loki check: dock-toggle-right sits at the header's top right, level with nav-toggle, and hides and shows the right dock (see Panes below)
scripts/desktop-plugin-live.sh            # loki check: the bundled cc-dashboard plugin docks from the `⋯` menu, its frame says ready with a call answered, and the web view is drawn (see Plugin panes below)
```

## Mac app (task 2976)

`scripts/desktop-app.sh` builds a release `naru-desktop` and packages it as
`target/release/Naru Desktop.app` (bundle id `com.naru.desktop`, Naru.app's
icon, `crates/naru-desktop/bundle/Info.plist.in`); `--install [DIR]` then
installs `DIR/Naru Desktop.app` (default `/Applications`) by copy-beside and
rename. It installs **beside** Naru.app and never touches it or the web UI.

- **It is the real app.** A release build is not guarded, so opened from
  Finder or the Dock it reads the real install: the default db, `~/.naru`,
  serve `http://127.0.0.1:7777`. Agents never run `--install` to
  `/Applications` or open the bundle without the dev variables; the person
  (or the live voice) runs the install:

  ```bash
  scripts/desktop-app.sh --install      # then open "/Applications/Naru Desktop.app" (Finder, Dock, Spotlight)
  ```

- **PATH**: an app opened from Finder gets `/usr/bin:/bin:/usr/sbin:/sbin`,
  so `Info.plist`'s `LSEnvironment` carries the building user's login-shell
  PATH plus `~/.local/bin`, `/opt/homebrew/bin`, `/usr/local/bin` (as
  `scripts/launchd.sh` does for serve), for `naru`, `claude`, `git` and the
  Terminal tab's shell. It is fixed at build time: rebuild after a PATH
  change. The script re-registers the bundle with LaunchServices, which caches
  `Info.plist` per path. A Finder, Dock or Spotlight launch gets that PATH;
  `open` run from a shell passes the shell's own environment instead (checked
  with a probe bundle, 2026-11-21).
- **Signing**: ad-hoc, with the designated requirement pinned to the bundle id,
  so the microphone grant (`NSMicrophoneUsageDescription`) survives a rebuild.
- **Beside Naru.app**: both can run. Ctrl-Opt-Cmd-M is global, so whichever
  app registers it second goes without it (it logs and carries on).
- **On the dev env** (how an agent checks a bundle): open it with the dev
  variables (`open --env`); a release build does not refuse a wrong one, so
  pass every one. `scripts/desktop-live.sh` then passed against it (10 nav
  rows, a project click, the dashboard), 2026-11-21:

  ```bash
  D=~/.naru-dev; open -n "target/release/Naru Desktop.app" \
    --env NARU_HOME=$D --env NARU_DB=$D/naru.db --env NARU_CONFIG_FILE=$D/config.json \
    --env NARU_KB_DIR=$D/kb --env NARU_HOOKS_FILE=$D/hooks.json \
    --env NARU_ATTACHMENTS_DIR=$D/attachments --env NARU_AUDIO_URL=http://127.0.0.1:7871 \
    --env NARU_SERVE_URL=http://127.0.0.1:7771
  NARU_DESKTOP_PID=$(pgrep -n -f 'target/release/Naru Desktop.app/Contents/MacOS/naru-desktop') scripts/desktop-live.sh
  ```

## Rules

- **The app calls the `core` function the CLI calls**, never HTTP, for
  everything in the db. A write side effect that lives only in an `api.rs`
  handler (seen: `update_task` → `dream_after_close`) moves into `core`, as
  its own task, before a screen relies on it. Recon every write path before
  porting a screen.
- **Only what stays in serve goes over HTTP** (`serve.rs`): live sessions,
  leases, pushes, listen, audio, detached script runs (start, stream, stop). The URL is `NARU_SERVE_URL`, else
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
| `serve.rs` | `Serve::get` / `Serve::post`: blocking `ureq` (no default features, as `core::audio`), JSON in and out, serve's `error.message` in the error; `Serve::stream_lines` reads an NDJSON body line by line as it arrives over a plain `TcpStream` (chunked bodies decoded; a 250 ms read timeout so a stop check runs even while the body is quiet; a script run's log). Call it off the main thread. |
| `layout.rs` | `<naru home>/desktop/layout.json`: the screen to reopen (`dashboard` on the first launch ever), the window bounds, and a free-form `panels` map each screen fills. Missing or damaged = first-launch layout; saved by temp file + rename. The window's position and content size are saved whenever they change while it is windowed (not maximized or fullscreen) and used at the next launch, unless the saved rect is under 200 pt a side or touches no display, which opens it centered. |

## Shell (phase 3, task 2893)

`Main` is the app shell: a gpui-component `DockArea` (left dock = the nav,
center = the current screen), the project switcher over it, and the person's
theme. The center shows the route's name (the project's name for `projects/<id>`)
and, until its screen is built, "Not built yet"; a project shows its board,
`inbox` and `kb` their screens.

| Module | What |
| --- | --- |
| `route.rs` | The routes (`dashboard`, `inbox`, `terminal`, `kb`, `ambient`, `library[/<tab>]`, `library/scripts/runs/<id>`, `workflows`, `agent-watcher`, `settings[/<tab>]`, `workflows/<id>`, `projects/<id>[/<tab>]`, as the web UI names them), their labels, a project's tabs (`PROJECT_TABS`, the web's `PANE_TABS` order: `dashboard`, the board is the bare route, `workflows`, `git`, `files`, `artifacts`, `terminal`, `settings`; `projects/<id>/workflows/<wid>` is still the Workflows tab and `projects/<id>/create-task` the board), Settings' and the Library's tabs, the saved-route fallback and the switcher's filter. Pure. |
| `panels.rs` | `NavPanel` and `ScreenPanel` (Main), registered with `register_panel` so a saved dock can rebuild them. They only draw what `Main` holds. |
| `panes.rs` | The web's other panes (Chat, Whiteboard, Agents, Agent watcher, Projects), the default layout, the `⋯` menu and the shared reveal. See "Panes". |
| `theme.rs` | `resolve` (the setting to a `naru::core::Theme`), `Palette` (every core value as a colour), `colors` (the palette onto gpui-component's `ThemeColor`), `tokens` (spacing, radii, type scale) and `apply`. Core derives; this only maps. See "Styling tokens". |

- **Nav**: the globals, then the projects from `Store::list_projects` (the call
  `naru project list` makes; archived ones hidden), drawn as a tree (a parent,
  then its subtree; see "Nav arrangement"). Reloaded on every `Changes`.
- **Project tabs** (task 2908): every project screen has a tab row above its
  content, `project-tab-dashboard`, `project-tab-board`, `project-tab-workflows`, `project-tab-artifacts` and `project-tab-settings` (label = the tab's
  name, ` (selected)` appended on the open one, as the cc chips do). A click opens
  `projects/<id>` or `projects/<id>/<tab>` through `Main::open`, so it is saved
  like any screen. The nav row of a tab is still the project's
  (`nav-project-<id>`, highlighted on any of its tabs; choosing the row opens the
  board); a saved route with an unknown tab opens the dashboard. The board loads
  and draws only on the board tab, and the Agent watcher's click-through opens
  the bare board route.
- **Project header** (task 2978): beside the name (`screen-title`) on every
  tab, the version of the app in the project's folder (`project-version`,
  `core::version::version_of`, `v`-prefixed unless the manifest already is;
  absent with no folder or no manifest) and the description, muted
  (`project-description`; "no description — click to add" when there is
  none). Clicking it opens a box in place (`project-description-input`, with
  `project-description-save` / `project-description-cancel`, escape cancels;
  task 2990, the web's `InlineEdit`) that saves through
  `Store::update_project` (`naru project update --description`; emptied, it
  clears) and reloads the project list; a refused save keeps the box and shows
  `project-description-error`. A draft is dropped when another project's page
  opens. Not shown for an archived project, which the nav's list does not
  hold.
- **Board scope and toggles** (task 2978): a parent's board also shows its
  non-archived descendants' tasks (`board::board_project_ids`, the web's
  `boardProjectIds`). Above the columns, `board-toggle-board-hide-subtasks`
  and, only while the board holds a child project's task,
  `board-toggle-board-hide-child-projects` (label ends ` (on)` / ` (off)`);
  both are global and kept in `layout.panels` (`board-hide-subtasks`,
  `board-hide-child-projects`), as the web keeps them in `localStorage`.
- **Collapsing a column** (task 2990, `KanbanBoard.tsx`): a column's head
  starts with a muted ▾ (`board-collapse-<status>`, "Collapse queued
  column") that folds it into a 2.5rem strip (`board-column-<status>`, label
  "queued, 3 tasks, collapsed. Expand column": ▸, the count, the status word
  read downwards, its letters stacked as GPUI has no `writing-mode`); clicking
  the strip unfolds it. Kept per project in `layout.panels` under
  `naru-board-collapsed-<id>` (a JSON array of statuses, removed when none is
  folded), the web's `localStorage` key.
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
  (a resize, a moved panel, a closed or reopened panel) and no value changed. A
  missing dock state, one that does not parse, is of another `DOCK_VERSION` or
  lacks the nav opens the default layout. The nav cannot be closed as a panel:
  its tab's × (`nav-close`, "Close Navigate", task 2993) and the header's
  `nav-toggle` close its dock instead, see "Nav arrangement".

### Panes (task 2977)

The center is the web's tiled, tabbed layout (`dockLayout.ts`, `docs/dock.md`)
instead of one "Screen" at a time. `panes.rs` holds the seven panels the app
has (the web's ids and tab labels), each a closable dock panel registered in
`init`, so a saved dock rebuilds them:

| Id | Tab | Registered name | Body |
| --- | --- | --- | --- |
| `main` | Main | `ScreenPanel` (the name older docks saved) | the routed screen (what the center showed before) |
| `chat` | Chat | `ChatPanel` | live's controls, transcript and composer (`live::chat_view`) |
| `board` | Whiteboard | `WhiteboardPanel` | live's board stepper and web view, "No whiteboard yet" with none (`live::board_view`) |
| `agents` | Agents | `AgentsPanel` | the web's live agent cards (`agents_panel::view`, rules in `agent_cards.rs`; see "Agents cards") |
| `terminal` | Terminal | `TerminalPanel` | the global Terminal (see "Terminal") |
| `watcher` | Agent watcher | `WatcherPanel` | the orbit map (`watcher::view`) |
| `projects` | Projects | `ProjectsPanel` | the project tree with Back / Queue / Run / Done per project (`projects_pane.rs`; see "Projects pane") |

- **Default layout** = the web's `talk` preset: the nav on the left (240 pt);
  the center a row of [3: a column of [2: Main, 1: a tab group Agents +
  Terminal, Agents active], 1.6: Whiteboard, 1.4: Chat]. Agent watcher and
  Projects start closed. `DOCK_VERSION` is 2: a dock saved by an older build
  (the nav and "Screen") is not loaded and is replaced by this default once.
  A saved dock needs only the nav; every other panel, Main included, may be
  closed, and a closed panel is simply absent from the saved dock, so it
  stays closed across a relaunch. Tabs, closing and dragging between groups
  come from gpui-component's `DockArea`.
- **The `⋯` menu** (`panels-menu` in the header, left of "Go to"): lists Main,
  Chat, Whiteboard, Agents, Terminal, Agent watcher, Projects
  (`panels-menu-<id>`, label ` (open)` or ` (closed)`). Choosing a closed one
  adds it to the right dock (opened if closed) as the web's root-right;
  choosing an open one selects it. `Main::reveal_pane` is the one path (the
  Terminal's `reveal_terminal` shares `reveal_in_dock`, so the `terminal` verb
  now selects the Terminal tab in the Agents group, and adds the panel to the
  right dock only when it was closed).
- **Dock toggles** (task 3013): the right dock opens and closes from
  `dock-toggle-right` at the shell header's right end ("Hide right panel" /
  "Show right panel", `◨` / `▣`), drawn as the left end's `nav-toggle`; a
  bottom dock, if one is dragged out, gets `dock-toggle-bottom` beside it.
  Each is drawn only while its dock exists. gpui-component's own tab-bar
  toggles (top right of the center's right-top group) are turned off
  (`set_toggle_button_visible(false)`, which hides all three at once). Live:
  `scripts/desktop-dock-toggle-live.sh`.
- **Tabs**: the dock skin draws a tab bar on every group with an X on each
  closable tab (the nav's and a dock's last group cannot close). The active tab
  and the inactive ones are styled alike by `dock_tab` (it has no active flag).
- **Tests**: `tests/panes.rs` (the default, close and reopen from the menu, a v1
  dock replaced, Main back on a nav click, a closed pane across a relaunch);
  `tests/projects_pane.rs` (the Projects pane: pins, recents, filter, archived,
  roll-up, running, needs-you, keyboard).
  Every other headless test opens through `tests/common`'s `open_main`, which
  seeds a layout that has no dock with the one-screen dock (the nav and Main),
  because their clicks assume a full-size screen.
- **Main and the route**: `Main::open` (a nav click, the switcher, a tab) brings
  Main back when it was closed. The `live` and `agent-watcher` routes still
  draw as before inside Main, built from the same functions the panels call.
  The whiteboard's web view is one native surface: while the Whiteboard panel
  is in the dock it has it (the `live` route then draws no web view), and the
  view shows whenever that panel is in the dock, even behind another tab.
- **Agent watcher / Agents data**: the watcher's poller runs while the route is
  open or either panel is in the dock. Projects reads `Store::project_counts`
  (the four counts, a project's own tasks, subtasks included) on the data
  thread at launch, on every `Changes`, on opening a route and on revealing the
  panel, and `Store::list_projects_all` beside it (the pane lists archived
  projects too); its collapse caret shares the nav's saved collapsed set. The
  rest is "Projects pane".
- **Projects pane** (task 2983, `projects_pane.rs`, `docs/projects-panel.md`):
  the model is `projectsPanel.ts` ported (`panel_model`, `row_counts`,
  `parent_row_id`, over `nav_order`'s tree), unit tested case for case with
  `projectsPanel.test.ts`. A **Pinned and recent** section sits above **All
  projects** (pins in pin order, then up to 3 recents not pinned, the open
  project first; no caret; hidden while filtering); the star (☆/★) pins.
  Pins, recents (capped at 12, recorded in `Main::open` for a project route)
  and the "Show archived" switch are saved in `layout.panels["projects"]`;
  collapsed parents stay the nav's `layout.panels["nav"].collapsed`, so the nav
  and the pane share them (the web keeps separate sets). The **Filter** input
  (case-insensitive substring; matches and ancestors, all expanded, own
  counts; "No match" / "No projects") and the footer switch with "N hidden"
  while off (archived = itself or any ancestor archived; shown ones are muted
  and italic) as the web. A collapsed parent shows its own plus every shown
  descendant, in italics. A running project has a pulsing amber dot (rolled up
  while collapsed). **Needs you** is a red pill, a red "!" when the pane is
  under 480px wide (a `canvas` measures the pane and hands the width to
  `Main`, so the first frame is drawn wide). Names wrap to two lines
  (`line_clamp(2)`); indent is 14.4px a level, count columns 33.6px. The
  tooltip with the full name shows only for a name `name_clipped` judges
  cut: **an estimate** (0.55em per character against the room left of the
  width), where the web measures the laid-out text. **Keyboard**: the tree is
  one focus stop (key context `ProjectsTree`) with a roving cursor; Up / Down
  or k / j, Left / h collapses an open parent else goes to the parent, Right /
  l expands or goes to the first child, Enter / Space opens (as a click),
  `p` pins, `/` goes to the filter, Home / End; Up from the first row goes to
  the filter. In the filter Down goes to the first row, Enter opens the first
  row (the tree's, else the top's) and Escape clears it (`clean_on_escape`);
  the filter is a single-line `Input`, whose Down and Enter are caught on its
  wrapper because it swallows Down and only emits Enter. Not ported: the
  "Counts unavailable" notice (a failed read keeps the last counts) and the 5 s
  poll (counts reload on `Changes`, as the rest of the pane).
  Colours follow `.projects-panel*`: counts and headers text / cyan / amber /
  green in the mono face (zeros muted at 55%), a pinned star violet, a running
  row an amber wash and a 3px amber left bar. **Italics do not render**
  (archived names, rolled-up counts): the app bundles no italic face and
  GPUI does not synthesize an oblique as a browser does, so the flag is set
  but invisible; the muted colour still marks an archived row.
- **Agents cards** (task 2982): the web's docked Agents panel from
  `watcher.data.sessions` (the `/api/agents` list). `agent_cards.rs` is the
  pure port (unit tested) of `agentRow.ts`, `agentCard.ts`, `agentLive.ts`,
  `agentChild.ts`, `agentProject.ts`: `bucketOf`/`BUCKETS`, `agentLabel`,
  `agentTint`, `agentChips` + `projectForCwd`, `agentColor` (the card's left
  edge, `--k`), `formatContextTokens`, `elapsedSince`, `agentHeadline` +
  `headlineSince` (the `· 4s` step age), `isStalledRow`, `waitingFor` and
  `liveCardWait`, `modelTag`, `agentKindOf` (the `run` tag), the interactive
  row's note, `pinLiveAgent`/`liveAgentId` (the live conversation's agent,
  `live::Session.agent_id`, pinned above the sections in violet with no state
  of its own and its parked `naru live listen` left out), and
  `visibleChildren`/`orderedChildren`/`childCard`/`childElapsed` for the
  sub-cards. Sections are BLOCKED / ACTIVE / DONE with a caret and a count,
  folded in memory only; "Loading…" and "No agents running." as the web.
  While only this pane shows the feed the poller reads every 3 s
  (`AGENTS_TICK`, the web's poll), 5 s with the orbit up; the extra ticks re-read only the sessions (stats and the hover chat keep 5 s). Cards sort newest start first. AX ids:
  `agents-card-<sessionId>`, `agents-subcard-<sessionId>-<n>`,
  `agents-section-<blocked|active|done>`, `agents-live-card`, the list
  `agents-list`. Task 2992 added: the `▸ N`/`▾ N` recent-steps toggle
  (`stepTrail`, open state per session in memory like the web's `trailOpen`)
  and the trail under it (each step with its age, full text on hover); the
  live card's activity mark (`liveActivity`: the web's mic SVG while a
  `naru live listen` child runs, else an amber dot pulsing); and the alarm
  attribution (`agentAlarm.ts`: `timerSeconds`, `attributeAlarms`,
  `remainingMs`, `formatCountdown`): a timer shell attributed to a subagent is
  not a card, and the subagent's card shows the alarm SVG and the time left
  while it runs, repainted every second (`tick_alarms`, only while a countdown
  is left and the feed is shown). AX ids: `agents-trail-toggle-<sessionId>`,
  `agents-trail-<sessionId>`, `agents-live-activity` (label `listening` or
  `working`), `agents-subcard-alarm-<sessionId>-<n>` (label `alarm: m:ss
  left`). Not ported: opening a card as a dock tab (and the sub-card's
  read-only pane), the stop ■ button, the enter/leave animations and the
  lingering of a departed card, the glow and hatching washes, the card's
  headline-plus-trail tooltip. The web's list rail (‹ › collapse, maximize /
  restore) belongs to the undocked sidebar only, not the docked panel this
  ports, so it has no counterpart.
- AX ids: every panel body is `dock-panel-<id>` (`dock-panel-main`,
  `dock-panel-chat`, `dock-panel-board`, `dock-panel-agents`,
  `dock-panel-terminal`, `dock-panel-watcher`, `dock-panel-projects`);
  Projects rows are `projects-row-<id>` and carets `projects-collapse-<id>`;
  the pane adds `projects-filter`, `projects-pin-<id>`,
  `projects-running-<id>`, `projects-needs-<id>`, `projects-archived-switch`,
  `projects-archived-hidden`, `projects-section-pinned` / `-all`, and the same
  `projects-top-row-<id>` / `-pin-` / `-running-` / `-needs-` for the pinned
  and recent section's rows.

### Plugin panes (task 3029)

A plugin's UI (`docs/plugins.md`, "Built in 3029") is a dock panel of its own.
The plugin host runs only inside `naru serve`, so the app reaches it over HTTP
(what stays in serve goes over HTTP): `GET /api/plugins` polled by `Main`, and
`POST /api/plugins/<id>/rpc`, `approve`, `restart` and `GET .../log`. No serve
route or `src/` code changed. The native views, `src/cc.rs`'s dashboard
included, are untouched: the plugin's page is one more panel, not a
replacement.

| Pane key | Panel body / `⋯` item (`panels-menu-<tag>`) | Surface | Tab title |
| --- | --- | --- | --- |
| `plugin:<id>` | `dock-panel-plugin-<id>` | manifest `ui.panel`, told `"panel"` | `ui.panel.title`, else the plugin's name |
| `plugin-page:<id>` | `dock-panel-plugin-page-<id>` | manifest `ui.page`, told `"page"` (no page router for plugins) | `ui.page.title`, else the name |

- **One registered panel**, `PluginPanel` (`plugin_panes.rs`), for every
  plugin: its plugin id and surface are in its `Panel::dump` state
  (`PanelInfo::Panel({"id", "surface"})`), so a saved dock rebuilds it by name
  and `Main` finds the pane again by key. Plugin panes are tracked beside the
  built-in `Pane` enum, `docked` and `active_panels` (which are keyed by panel
  name): `Plugins` holds, per key, the docked, closed-dock and shown-tab sets.
- **`⋯` menu**: after the seven built-ins, one item per plugin surface in
  plugin-name order (`panels-menu-plugin-<id>`, `panels-menu-plugin-page-<id>`,
  label `<title> (open|closed)`), through the same `reveal_in_dock` path
  (select if docked, else add to the right dock, 640 wide). Not in the default
  layout, `DOCK_VERSION` unchanged.
- **The list**: `Main::attach_plugins` starts the poller (`main.rs`). `None`
  until the first answer, which is "Loading…", never "This plugin is not
  installed."; a failed poll keeps the last list. 2 s while a docked pane's
  plugin is not `running` or any plugin is `starting`/`backoff` (and for 10 s
  after a refresh: a pane opening, an `unavailable` rpc, an approve or a
  restart), else 20 s. The pure rules are `plugins.rs`, a port of
  `frontend/src/plugins.ts` with its tests.
- **Shell by state** (ids `plugin-shell-<id>`, labelled with the kind
  `loading|not-found|frame|restarting|failed|approval|reason`): "Loading…",
  "This plugin is not installed.", "<name> is restarting…" with "Retrying in N
  s" (repainted each second), "<name> stopped after repeated crashes" with
  `plugin-restart-<id>` and `plugin-log-<id>` (View log / Hide log, text in
  `plugin-log-text-<id>`), the approval prompt with `plugin-allow-<id>`, a
  reason line, or the frame. An action's error is `plugin-error-<id>`. Names
  and errors are manifest text, drawn as text only. A plugin with both a panel
  and a page open at once shares these ids (one `plugin-shell-<id>` each).
- **The frame** (`plugin-frame-<id>`): a web view of its own per pane, made on
  the first render that needs it, loading a small host document
  (`plugins::host_document`): one full-size `<iframe sandbox="allow-scripts">`
  of `<serve>/plugins/<id>/ui/<path>#k=<key>` and a relay (a message whose
  `e.source` is the iframe goes to `window.ipc`; `window.__naruPost` posts to
  the iframe). The key is fresh for every load: when the pane first shows a
  running plugin, when its `pid` changes, and when it returns to `running`.
  The web view's content is not in the AX tree, so the area's label is the
  proof a live check reads: `<name>: loading` until the frame's `naru.hello`,
  then `<name>: ready, <n> calls answered` (rpc calls that got an ok reply).
- **Visibility**: the view is shown only while the plugin is `running` and the
  pane is in the dock, its dock open, its group's shown tab, and neither the
  project switcher nor the `⋯` menu is open (`sync_plugin_panes`, called from
  `Main`'s render beside the whiteboard's and artifacts'). A view that cannot be
  made shows the error in the shell; the rest of the app works.
- **Navigation** is confined by the handler (`plugins::navigation_allowed`:
  `about:blank`, `about:srcdoc`, or `<serve>/plugins/<id>/ui/<path>`, no dot
  segments, `%` or `\`). wry gives the handler only the URL, so it covers the
  sandboxed frame's own navigations too.
- **Tests**: `tests/plugins.rs` (a loopback stub for serve's plugin routes and a
  recording surface the test feeds: the menu, docking, the host document's
  `src` and key, hello, rpc with its pane's plugin and surface, a wrong key
  dropped, an error's code passed through, navigate, hidden behind the menu and
  another tab, approval, failed, a saved pane rebuilt on relaunch) and the unit
  tests in `plugins.rs`. Live: `scripts/desktop-plugin-live.sh` (the bundled
  `cc-dashboard` page; the VMs run it, `docs/vm.md`).

### Saved layouts (task 2981)

The header's centre is the web's layout bar (`DockBar`, `dockLayout.ts`,
`docs/dock.md`), in `dock_layouts.rs`: a pill group with one button per saved
layout (the built-ins Talk / Review / Build, the active one cyan on
`--surface-hover` with the focus ring, as `.dock-preset.on`), `+`, `↺` and
`⋮`, then the `⋯` panels button (moved out of the right cluster, as the web
puts it after the bar).

- **Presets**: `panes::preset_center` builds the web's `PRESETS` with the same
  panels and ratios: `talk` (above), `review` (a row of [1.5 Main, 1 a column
  of Whiteboard over Chat]) and `build` (a row of [2 Main, 1.2 a column of
  Agents over Terminal, 1 Chat]); only the panels a preset holds are built.
- **Store** (`dock_layouts::Store`, pure, unit tested; the web's `parseStore`,
  `selectLayout`, `saveAs`, `resetLayout`, `deleteLayout`, `renameLayout`,
  `moveLayout`, `missingBuiltins`, `restoreDefaultLayouts`): names, order, the
  active id and each layout's dumped `DockAreaState` (`null` for a built-in
  still in its preset), under `dock_layouts` in `layout.json` beside `dock`
  (`dock` still mirrors the active layout's arrangement). A saved dock from
  before layouts becomes Talk's arrangement, so the person's current dock is
  kept. A built-in is tracked by id (renameable, deletable, restorable); the
  last layout cannot be deleted; a new name is trimmed and made unique
  (`Mine 2`); an empty or taken rename keeps its input open, red.
- **Behaviour**: selecting a layout loads its saved arrangement into the
  `DockArea` (its preset when it holds none); every dock change (drag, close,
  resize, reveal) is saved into the active layout on `LayoutChanged`, as the
  web's `updateActive`. `+` shows an inline name input (Enter saves the live
  arrangement as a new active layout, Escape or losing focus cancels). `↺`
  (only while the active layout is a built-in) resets it to its preset. `⋮`
  (or a right-click on a layout button) opens that layout's menu: Rename
  (inline), Delete (disabled with one layout), Move left / Move right
  (disabled at the ends), Restore default layouts (disabled when no built-in
  is missing). The nav's hidden flag is the person's own, so a switch keeps it.
- **Not ported**: the web's "frozen" lock (unsent ink pins the board and
  disables the bar): the pen freezes only the whiteboard's own controls (see
  "The pen").
- AX ids: `layout-<id>` per layout (`layout-talk`, `layout-review`,
  `layout-build`, `layout-u-<n>` for a saved one; the active one's label ends
  ` (on)`), `layout-add`,
  `layout-name-input` (the `+` and the rename input), `layout-reset`,
  `layout-menu`, `layout-menu-rename`, `layout-menu-delete`,
  `layout-menu-move-left`, `layout-menu-move-right`, `layout-menu-restore`.
- **Tests**: `dock_layouts.rs` unit tests (the store ops) and
  `tests/dock_layouts.rs` (the bar, switching and edits landing in the active
  layout, reset, `+` with Escape, the menu's rename / move / delete / restore
  across a relaunch, an old dock becoming Talk's).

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

`scripts/desktop-live.sh` (macOS, loki) expects the app already running via
`scripts/dev-desktop.sh`. It finds the window titled
`Naru`, makes one throwaway `loki tree` query, asserts the number of
`nav-project-*` ids equals the length of `naru project list` on the dev db,
clicks one project row and asserts `screen-title` shows its name; exit 1 on a
mismatch. It is not part of `desktop-check.sh` (it needs a display and the app).

**Agents: run live checks in the VMs first** (`scripts/vm/live.sh`,
docs/vm.md "The default for agents' desktop live checks", task 3007); the
host recipe below is the fallback when the VMs are unavailable or cannot run
the test, with `NARU_DESKTOP_INPUT=app` where the script supports it.

**Live checks in parallel (task 2956).** Every `scripts/desktop-*-live.sh` and
`scripts/desktop-visual-audit.sh` sources `scripts/desktop-live-lib.sh`, so
several worktrees can live-test their own builds at once. Per run:

1. Pick a dev dir and a free port: `NARU_DEV_DIR=$HOME/.naru-dev-<task>` and a
   port with nothing listening (`lsof -iTCP:<port> -sTCP:LISTEN` empty), e.g.
   7772-7790. Never 7777 (the real install), 7770/7870 or 7871 (audio).
2. From the worktree, with both variables set: `scripts/dev-env.sh` (serve;
   needs `target/release/naru`) and `scripts/dev-desktop.sh` (the app; it
   keeps a preset `NARU_AUDIO_URL`, else dev naru-audio :7871, so a run with
   its own stub daemon sets it).
3. Run the live script from the same worktree with the same two variables.

The script then works on that dir's db, config (theme), kb and attachments,
and drives the `target/debug/naru-desktop` whose working directory is its own
checkout (`NARU_DESKTOP_PID` overrides), never another worktree's app, and
first sizes that app's window to `NARU_DESKTOP_SIZE` (default `1440x900`,
shrunk to fit the screen below the menu bar; task 2960: a fresh dev dir
opens at the app's 1000x680 default, which pushed content below the fold)
and moves it to a screen corner no other dev app's window covers entirely
(`desktop_place`, which prints the frame): a GPUI window covered entirely is
not redrawn, so its accessibility tree is neither built nor updated (a check
then waits for rows that never come). Up to four runs keep a strip in view
each (at 1440x900 on a 1728x1117 screen, 288 points beside or 184 below the
window on top); a window of another app on top still freezes one. The visual
audit sizes its web viewport from that frame, and the app saves it to the
dev dir's layout.json like any resize. A fresh
dev dir has an empty db; the scripts create what they assert on. Reads
(`windows`, `tree`, `find`, window screenshots) run in parallel; input cannot,
since loki activates the app and posts real mouse events and keystrokes to the
frontmost app, so the lib's `loki` wrapper takes a machine-wide lock
(`/tmp/naru-desktop-ui.lock`, a `mkdir` lock with the holder's pid) for each
input command and gives it `--pid` of the run's app when it names no target.
After the command the run keeps the lock on a lease of `NARU_UI_LEASE`
seconds (default 3), renewed by its next input, so steps that follow closely
(Ctrl-G, the line number, Return) are never split by another run: activating
another app in between closes a GPUI prompt or menu. Other runs get the lock
in the gaps (waits, setup, screenshots). A dead holder or an ended lease is
reclaimed; otherwise a waiter gives up after `NARU_UI_LOCK_WAIT` seconds
(default 300), naming the holder; a run whose input never pauses 3 s could
starve the others that long. A sequence with longer gaps that must not
interleave holds the lock with `ui_lock_hold` /
`ui_lock_release` (the clipboard paste and copy in the terminal check, Finder
kept frontmost in the live-hub check). `desktop-live-audio-live.sh` and
`desktop-live-hub-live.sh` share naru-audio (:7871) and the audio devices, so
each holds `/tmp/naru-desktop-audio.lock` for its whole run (wait up to
900 s). Never wait for another run with `pgrep -f` on a script name: the
pattern also matches the waiting shell's own command line, so it never ends.

### In-app simulated input (task 3003)

loki's input is real OS input: it activates the app, moves the person's
cursor and posts keystrokes to the frontmost app, so a live check takes over
the Mac. A debug build started with `NARU_DESKTOP_INPUT_SOCKET=<path>`
(`scripts/dev-desktop.sh` sets `$NARU_DEV_DIR/desktop-input.sock`) instead
listens on that Unix socket (mode 0600) and delivers input to its own window
through GPUI's `Window::dispatch_event` / `dispatch_keystroke`, the path a
real event takes once AppKit hands it over (`src/sim_input.rs`). The app is
never activated and the cursor never moves. A release build (the real app)
does not compile the listener in (`#[cfg(debug_assertions)]` in `main.rs`).

Protocol: one JSON object per line, answered by one line, `{"ok":true}` or
`{"error":"..."}`. Coordinates are screen points as `loki find` reports them,
converted to the window's content (frame minus title bar; primary display
only, since GPUI's mac `bounds()` is relative to the window's own screen):
`ping` (answers `pid`), `click` (`x`, `y`, `button` left|right, `count`,
`modifiers` `cmd+shift`), `move`, `drag` (`x1 y1 x2 y2 steps`), `wheel`
(`x y dx dy`, loki's sign: +dy shows what is below), `key` (`combo` in loki's
spelling, `return` = GPUI's `enter`), `type` (`text`, one keystroke per
character, 16 ms apart).

`scripts/desktop-sim-input.py <socket> <loki subcommand> <loki args>` is the
client: it takes loki's own arguments, and `click-element` finds the element
with `loki find` (a read) and clicks its centre. With `NARU_DESKTOP_INPUT=app`,
the lib's `loki()` wrapper hands `click`, `click-element`, `drag`, `wheel`,
`key` and `type` aimed at the run's own app (`$PID`, or its window `$W`, or no
target) to it, takes no input lock, and first checks the socket's `ping` pid
is `$PID` (a run whose app was started without the socket fails there rather
than driving another app). `menu`, `click --relative` and input aimed at
another process (a native save panel) still go to real loki under the lock.
`scripts/desktop-files-editor-live.sh` defaults to `NARU_DESKTOP_INPUT=app`
(`=os` for real input); every other script opts in with the variable.

Reads are unchanged: loki still reads the AX tree, so the window must stay
uncovered (`desktop_place`) or GPUI stops redrawing it. Covered windows and
real OS input are what the VMs in the "Isolated live testing" chain are for.
The VM tooling is `scripts/vm/` (`docs/vm.md`).

Proof (2026-11-22, one dev app, Finder frontmost, cursor and frontmost app
sampled every 0.2 s): `files-editor`, `files-ops` (includes a drag),
`files-find`, `files-search`, `git-keys`, `board`, `inbox` and `files-tabs`
passed with `NARU_DESKTOP_INPUT=app`, the cursor at one position and Finder
frontmost throughout each run; wheel scrolled `cc-body` 250 points each way.
`files-tabs` needs `NARU_DESKTOP_SIZE=1728x1080` when the dev layout docks
Whiteboard and Chat beside Main (the default Talk layout): at 1440x900 the
Files pane has no room to split (`can_split`), so `files-split` never shows,
whatever the input.

Which scripts can switch (by what they use; the eight above are verified,
the rest are not yet run in app mode):

- Likely as is (GPUI-only clicks, keys, typing, wheel, drag): agent-watcher,
  ambient, files-tree/-watch, git-commit/-diff/-history/
  -hunks/-list-keys/-refs/-status, header, library, nav-custom (its relaunch
  needs the new pid), the polish-* scripts, prefs, prefs-chords/-clips/
  -tiers/-voices, settings, task-panel, terminal, terminal-dock/-panes,
  theme, theme-editor, workflows, phase9-scaffold, inbox-speech, live-audio
  (audio itself unaffected), fonts (reads only).
- Start their own app, so they must pass `NARU_DESKTOP_INPUT_SOCKET` to it
  first: cc, create-task, project-dashboard, live-hub.
- Need real OS input (the VMs): native open/save panels (chat's attach,
  create-task, library-hooks, prefs-mark, workflows-parity), the global
  Ctrl-Opt-Cmd-M hotkey (live-hub, registered with Carbon, outside GPUI),
  anything inside a wry web view (whiteboard and pen: live-board, live-pen;
  artifacts; the Files preview's web view, so files-preview and
  files-media where they click inside it), which is a native WKWebView GPUI
  events never reach, a raw `command loki` click used to park the real
  cursor for hover (agent-watcher-hover; the in-app `move` could replace it),
  and the held-Cmd click through System Events in git-worktree (`click` with
  `modifiers` could replace it). Clipboard steps (chat, terminal-select,
  live-pen) read the real pasteboard, so in-app Cmd-V should work but is
  unverified.

### Nav arrangement (task 2943)

The web's nav customization, in `nav_order.rs` (pure: `zone_for_offset` and
`drop_intent_for` ported from `navOrder.ts`, `tree_rows` / `visible_rows` /
`ancestor_ids` from `projectTree.ts`, the collapsed-set helpers from
`navCollapse.ts`; unit tests mirror `navOrder.test.ts`), `Main` (`nav`,
`nav_drop`, `toggle_subtree`, `toggle_nav`) and `panels.rs` (`NavPanel`).

- **Drag to reorder or nest.** A project row is the drag handle and a drop
  target. Where in the hovered row the pointer sits (`on_drag_move`'s bounds
  and position) picks the zone: the top quarter is before, the bottom quarter
  after, the middle half into. Feedback while dragging: a 2 px `--cyan` line
  on the top (`nav-drop-before-<id>`) or bottom (`nav-drop-after-<id>`) edge
  for the sibling zones, a cyan wash on the row for into. A drop is ONE
  `Store::update_project(id, &ProjectPatch { parent_id, sort_order, .. })`
  through `Data::call` (the call the web's `PATCH /api/projects/{id}` and
  `naru project update` make), then the list is read again (the data thread's
  `Changes` does not fire for the app's own write). A drop on itself, on its
  own descendant or on the position it already holds writes nothing; a write
  the store refuses shows its message in `nav-error` under the list (cleared
  by the next write that succeeds). Nesting into a collapsed row expands it
  first.
- **Collapse a subtree.** A project with children has a caret
  (`nav-collapse-<id>`, label "Collapse <name>'s subprojects" / "Expand
  <name>'s subprojects", as the web's); its descendants are neither drawn nor
  in the keyboard up/down list. Opening a project inside a collapsed subtree
  (a row, the switcher, a saved screen at launch) expands its ancestors
  (`expandAncestors`).
- **The nav mark** (`nav-mark`, task 3008): the web's `.nav-orb`, a 112 pt box
  (`--panel`, ring, `--r-md`) pinned above the scrolling list with the animated
  mark centred in an 80 pt square, drawn by `prefs/mark.rs` (`mark_in`). It is
  shown iff config `appearance.nav-mark` is not `off`. `Main::reload`
  re-reads `nav_mark` and `mark_skin` with the theme, so the Settings switch
  hides or shows it without a relaunch; a change made outside the app (the
  web, `config.json`) shows at the next reload, as the theme does (reloads
  follow db changes, not the config file). Only a shown mark repaints, every
  `MARK_TICK` (33 ms), by notifying `Main`, never the nav alone: a frame that
  re-renders one view reuses the other panels' cached prepaint, which pushes
  no accessibility nodes, and they drop out of the AX tree (loki then finds
  only the nav and header). The skin is `appearance.mark-skin` when built-in,
  else `waveform` (a custom skin is an HTML document the app cannot run). The
  mode is paused while the live conversation is paused, speak while it speaks,
  else idle (`mark::nav_mode`; hear / think have no desktop source). Tests:
  `tests/nav_mark.rs`.
- **The "Projects" header** (`nav-projects-toggle`, "Collapse Projects" /
  "Expand Projects") folds the whole project list. Ephemeral, as the web's
  `useState`: not saved, open at every launch.
- **Show or hide the nav.** `nav-toggle` in the shell header ("Hide sidebar" /
  "Show sidebar", the web's palette command labels) closes or opens the dock
  that holds the nav, so no `nav-*` row is in the AX tree while it is hidden;
  its width is the dock's and comes back as it was. The cmd-k switcher and the
  toggle stay available (focus moves to the shell while the nav is not drawn).
- **Persistence**: `layout.panels["nav"]` = `{"collapsed": [ids], "hidden":
  bool}`, written with the layout. `hidden` is kept equal to "the left dock is
  closed" on every dock change, and wins over the dock's own saved open flag at
  launch (a dock saved closed with no `hidden` still opens, so the nav is never
  lost). A value that is not an object, or a field of the wrong type, reads as
  nothing collapsed / not hidden.
- **The nav width** was already saved: it is the dock's (`layout.panels["dock"]`,
  `store_dock`), tested in `shell.rs` and, through a hide / relaunch / show, in
  `nav_custom.rs`.

Two deliberate divergences from the web:

- **Native default is shown.** The web's `navHidden.ts` hides unless a
  literal "shown" is saved; here an absent value is shown, because the first
  launch has no other way to move around and every live script relies on the
  nav.
- **`mainCollapse.ts` is not ported.** The web honours it only in the
  non-docked shell (`mainCollapsed && !docked`, `App.tsx`); the native shell is
  always a dock, where the web ignores it.

Accessibility ids:

| Id | Element |
| --- | --- |
| `nav-collapse-<id>` | A project's collapse / expand caret (only with children) |
| `nav-projects-toggle` | The Projects section header |
| `nav-toggle` | The shell header's show / hide nav button |
| `nav-close` | The Navigate tab's ×: hides the nav as `nav-toggle` does (only while the nav is in the left dock) |
| `nav-mark` | The animated Naru mark pinned above the nav's list (label "Naru"), only while Settings > Appearance "Show the mark at the top of the nav" is on |
| `nav-error` | The message of a refused drop |
| `nav-drop-before-<id>`, `nav-drop-after-<id>` | The drop line, only while a drag hovers that edge |

`scripts/desktop-nav-custom-live.sh` (macOS, loki; honours `NARU_DESKTOP_PID`)
creates dev projects A, B (top level, A first) and C (under A), drags B onto
the top quarter of A's row and asserts B is above A in the nav and in `naru
project list` with B still top level; collapses A (C leaves the tree), quits
the app and relaunches this worktree's own dev build (`scripts/dev-desktop.sh`)
and asserts A is still collapsed, then expands it; hides the nav (no
`nav-project-*`, no `nav-dashboard`) and shows it. It deletes the projects on
exit, leaves the nav shown and expanded and the app running (the relaunched
one). Because the relaunch shares the dev layout file, do not run it beside
another desktop app on the same dev env.

### Header controls (task 2981, part B)

`header.rs` holds the rest of the web header (App.tsx, `ProjectSwitcher`,
`ProjectChips`, `LiveOrb`'s `OrbHeaderControls`); `lib.rs::render_header` only
wires it in. Right cluster, left to right: `⋯`, Inbox, Go to, live controls,
usage chips.

- **Version.** `v<version>` under the wordmark, from `core::version` through
  `GET /api/version` (`shell-version`); nothing until serve answers.
- **Project switcher.** The open project's name (or "Projects") with its status
  chips (`ProjectChips`: an amber dot for a dirty or unpushed tree, the
  branch when it is not `main`/`master`, then queued / running from the
  counts; task 2993) and a caret. The git half is serve's `/api/git-status`,
  polled every 10 s like the web's; a failed read keeps the last one. The menu has a RECENT
  heading, up to five remembered non-archived projects (`recentProjects.ts`:
  newest first, capped at 12, kept in `layout.panels["recent-projects"]`,
  updated on every project open) and a last row "Search all… ⌘K" that opens the
  cmd-k switcher. Esc or a click outside closes it.
- **Inbox.** Opens the Inbox route; unread badge counted as the web does (not
  read, not archived); active style on that route; fresh through `Changes`.
- **Live controls.** The press that starts a session also joins it, as the
  web's does (`startLive` then `claimVoice`): `start_live` sets
  `join_on_ready`, and `join_if_started` joins once the session and naru-audio's
  mic mode are known (a failed or ended start clears it; task 2999). Not live, or live but not joined: LiveHub's buttons
  (Attach / Detach / Restart agent / Pause / Resume, `liveControls`, pure Rust
  in `header::controls`). Live and joined: the Naru mark (a static seven-bar
  mark, not the animated one), a "voice guard" chip while the guard is live, the
  context readout (`78.2k ctx`) and 16px icon buttons with a red off state: mic
  (slashed when muted), ambient/live, pause/resume, speech mute, end/detach.
  Pause cuts what is being said and shuts a live mic (resume gives it back and
  claims the voice); speech mute cancels the desktop's own playback and marks
  due turns heard. The Chat panel keeps its own controls.
- **Usage chips.** `5h N%` / `7d N%` from `/api/cc/usage`, polled every 60 s,
  coloured by `cc::usage_severity`; nothing while loading or on error.

| Id | Element |
| --- | --- |
| `shell-version` | The brand version |
| `project-switcher`, `project-switcher-row-<id>`, `project-switcher-search` | The chip, a RECENT row, the "Search all…" row |
| `<chip or row id>-dirty`, `<chip or row id>-branch` | Its dirty dot and branch tag |
| `header-inbox`, `header-inbox-badge` | The Inbox link and its unread count |
| `header-live-primary`, `header-live-secondary` | LiveHub's buttons |
| `header-live-mark`, `header-voice-guard`, `header-live-ctx` | The orb cluster's mark, guard chip and ctx readout |
| `header-mic`, `header-ambient`, `header-pause`, `header-speech`, `header-end` | The cluster's icon buttons |
| `header-usage-5h`, `header-usage-7d` | The usage chips |

Tests: unit tests in `header.rs`, headless `tests/header.rs` and the header
section of `tests/live.rs`; live, `scripts/desktop-header-live.sh` (the parts
shown when not live). Not ported: the animated mark.

### Styling tokens (task 2940)

Every web token, natively, in `theme.rs`. A screen reads colours from
`theme::palette(cx)` (or gpui-component's `cx.theme()`), and sizes from
`theme::tokens`; it never writes a hex or a pixel size of its own.

- **`Palette`** (a GPUI global set by `apply`; the dark built-in's before the
  first apply): every slot and every variable `core::theme::derive` produces,
  as an `Hsla` named after its web variable (`cyan` is the accent slot,
  `violet` accent2, `green`/`amber`/`red` good/warn/bad; `text_h`,
  `panel_raised`, `magenta`, `magenta_soft`, `violet_deep`, `stderr_text`,
  `on_accent(_alt)`, `edge`, `shadow`, `white`, `surface_field`, `wf.*` the
  `--wf-*` tints), `dark` (`color-scheme`) and `glow` (`--text-glow*` not
  `none`). Plus the tints `index.css` mixes from core's triplets at fixed
  alphas: `surface` / `surface_raised` / `surface_hover` (cyan 0.04 / 0.07 /
  0.11), `border` / `border_bright` / `hairline` / `ring` (edge 0.28 / 0.55 /
  0.16 / 0.45; the built-in contrast theme's 0.7 / 0.95 / 0.4 / 0.8, as
  `themes.css`), `ring_focus` (cyan 0.6) and its `ring_glow` (0.08),
  `edge_cyan` (0.55), `cyan_dim` (0.35), `violet_dim` (0.12), `violet_edge`
  (0.4). Core derives every colour; `theme.rs` only parses core's values
  (`#hex`, `r, g, b`, `rgba(… | var(--x), a)`) and applies the stylesheet's alphas.
- **`colors`** lays the palette on gpui-component's `ThemeColor`: `bg` the
  background; `panel` the sidebar, popovers, lists, title/status/tab bars,
  tabs and tables; `panel_raised` muted fills and the active tab (`text_h` its
  ink); `surface_hover` list/table/sidebar hover and the secondary button's
  hover, `surface_raised` the active row and secondary button; `cyan` the
  primary and primary button, accent, links, the active row's border,
  `chart_1`; `on_accent` their ink; violet / green / amber / red the info /
  success / warning / danger families, `chart_2`-`chart_4` and
  `chart_bearish`, magenta `chart_5`; `border` the borders and scrollbar
  thumb (`border_bright` on hover, the track transparent); `hairline` table
  row borders and the chart grid; `ring` the input's edge, `ring_focus` the
  focus ring; the selection cyan at 0.3.
- **`tokens`**: spacing `SPACE_0_25` … `SPACE_2_5` (the ladder 0.25 / 0.35 /
  0.5 / 0.75 / 1 / 1.5 / 2.5 rem at 16 px, also `SPACING`); radii
  `RADIUS_SM` 8 / `RADIUS_MD` 12 / `RADIUS_LG` 16 / `RADIUS_PILL`; type
  `TEXT_META` 10.5, `TEXT_XS` 12, `TEXT_SM` 13.6, `TEXT_CHAT` 14, `TEXT_BODY`
  14.5, `TEXT_CONTROL` 15.2, `TEXT_H2` 16, `TEXT_H1` 24 (docs/style-guide.md
  "Type scale", a range at its top); weights `WEIGHT_BODY` 400,
  `WEIGHT_BUTTON` 500, `WEIGHT_HEADING` 600, `WEIGHT_STRONG` 700.
- **Shared styles** (task 2953), in `theme.rs`, so a screen never hand-rolls them:
  `button(el, on, enabled, cx)` is the web `button` (cyan text on `Palette::button`
  cyan 0.08, transparent 1px border, `RADIUS_SM`, `.3rem .9rem` padding,
  `TEXT_BUTTON` 14.4 / 500; hover `button_hover` 0.16 plus a 12px `button_glow`
  cyan 0.15 shadow; `enabled` false is muted text on `button_off`, no hover;
  `on` holds the hover fill with a 1px `edge_cyan` border; no fixed height, the
  padding sets it). Every screen's `button`/`chip` helper, the project tab row
  and Add task delegate to it. `surface` is a card (`surface` fill, `border`,
  `RADIUS_MD`; board cards and the CC panels); inputs are gpui-component's,
  focused with `ring` = `ring_focus`; `selected_row` the `edge_cyan` inset 2px
  left line over `surface_raised` (the nav's open screen); `h1` (24 / 600 /
  `text_h` / 1.25, the screen title), `h2_scale` (16 / 600, prefs' `heading`)
  and `mono_meta` (Share Tech Mono, `TEXT_XS`, muted; a board card's id line).
  Box-shadow glows are not dropped in light themes (`themes.css` only turns off
  the `--text-glow*` shadows). `grid_backdrop` paints `grid_line` (cyan 0.05)
  1px lines every `GRID_CELL` 32 px once at the shell root, behind the dock;
  the true backdrops are translucent (`background` `bg_glass` bg 0.6; sidebar,
  lists, tab bars, tables `panel_glass` panel 0.85) so it shows faintly, while
  `popover` (dropdowns, menus, the switcher) stays opaque `panel`.
- **`apply`** also sets gpui-component's `radius` to `RADIUS_SM`, `radius_lg`
  to `RADIUS_LG` and `font_size` to `TEXT_BODY`, and (`set_fonts`)
  `font_family` to `FONT_SANS` (Inter) and `mono_font_family` to `FONT_MONO`
  (Share Tech Mono); `Theme::change` reloads gpui-component's config, so
  every reload names them again.
- **Fonts** (task 2941): the web's @fontsource families as the upstream OFL
  TTFs in `crates/naru-desktop/assets/fonts` (each with its licence): Inter
  400/500/600 (rsms/inter 4.1 static), Share Tech Mono 400 and Orbitron's
  unmodified variable font (google/fonts; its Reserved Font Name rules out
  cutting static weights). `theme::register_fonts` embeds and adds them to
  the text system in `main.rs` before the first window;
  `NARU_DESKTOP_SYSTEM_FONTS=1` skips that (the live check's fallback run).
  `FONT_BRAND` (Orbitron) is registered for the wordmark. `tests/fonts.rs`
  uses the real macOS text system (the test platform's is a no-op): the three
  families are listed and resolve to themselves, and the families hold after
  each reload. `scripts/desktop-fonts-live.sh` starts three copies of the
  running app's binary, each under a throwaway `HOME` (a first launch, the
  person's layout untouched), crops each one's nav below the title bar, and
  asserts the two bundled crops are identical and the
  `NARU_DESKTOP_SYSTEM_FONTS=1` one differs.

`tests/theme.rs` checks, for each built-in, that every slot and derived
variable core produces is consumed by at least one palette or `ThemeColor`
field and equals core's value (a new core variable with no consumer fails it),
and the web-only tints' alphas. `scripts/desktop-theme-live.sh` (loki, the app
running via `scripts/dev-desktop.sh`, `NARU_DESKTOP_PID` when several run)
switches the dev config to dark then light (`naru theme use`, then a write to a
throwaway project so `Changes` fires) and asserts the window's background pixel
equals core's `bg` for each; it restores the prior theme and deletes the
project on exit.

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
click; the web's two selects stay button rows here), the project chooser, the
tags (a comma-separated input, Save; split, trimmed, empties dropped, as
`parseTags` in `frontend/src/tags.ts`), Acceptance, Artifact and Result,
Notes, delete task and Subtasks (task 2990, `TaskPanel.tsx`), a close button
and the last write's error. Escape cancels the in-place editor it is typed in,
else closes an open chooser or an armed delete, else closes the panel (also
from inside the description, tags, note or subtask box).

- **Project chooser** (`task-project`, label "Project: <name>"): opens a list
  of the nav's projects (`task-project-<id>`, the current one marked);
  choosing one runs `Store::move_task` (`naru task move`, the whole subtree)
  and follows the task to that project's board with its panel open, as the
  web follows its hash. Off for a subtask ("A subtask moves with its parent");
  an in_progress task's refusal shows as the panel's error.
- **Acceptance, Artifact, Result**: each a heading over its value or a muted
  "no … — click to add" (`task-<field>`); a click opens an editor in place
  (`task-<field>-input`, multi-line, Artifact one line where Enter saves) with
  `task-<field>-save` / `task-<field>-cancel`. Saving runs
  `receipt::update_task`; an emptied field clears (`a === '' ? null : a`).
  Shown as plain text (the web renders markdown).
- **Notes**: oldest first (`task-note-<id>`: its age, ` · session <8 chars>`,
  the body), "no notes" with none, then the append-only box
  (`task-note-input`) and `task-note-add`, dimmed while the draft is blank or
  over `Store::TASK_NOTE_MAX` bytes (`noteToSubmit`). Adding runs
  `Store::add_task_note` (no session, as the web). Notes are re-read on every
  board reload, so another process's note shows.
- **Delete task** (`task-delete`, red): the web's `ConfirmDelete`, armed in
  place: "Deletes this task and N subtask(s)." (`task-delete-message`) with
  `task-delete-confirm` and `task-delete-cancel`; no dialog. Confirming runs
  `Store::delete_task` (the cascade `naru task delete` does) and closes the
  panel.
- **Subtasks**: the box (`task-subtask-input`) and `task-subtask-add`, which
  creates a `todo` subtask through `receipt::create_task` (the web's form;
  only top-level adds default to backlog), then each direct subtask
  (`task-subtask-<id>`: name, status, priority, blocked) that opens it in the
  panel, or "None.".
- Not ported from the modal: the claim line, "Subtask of", Receipt, Blocked
  by and Attachments.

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
| `board-collapse-<status>` | A column's ▾ (folds it) |
| `task-project`, `task-project-list`, `task-project-<id>` | The project chooser, its list, a project in it |
| `task-<field>`, `task-<field>-input`, `-save`, `-cancel` | Acceptance / Artifact / Result (`acceptance`, `artifact`, `result`) |
| `task-note-<id>`, `task-note-input`, `task-note-add` | A note, the add-note box, its button |
| `task-delete`, `task-delete-message`, `task-delete-confirm`, `task-delete-cancel` | Delete task, armed |
| `task-subtask-<id>`, `task-subtask-input`, `task-subtask-add` | A subtask row, the add-subtask box, its button |
| `project-description`, `project-description-input`, `-save`, `-cancel`, `-error` | The header's description and its editor |

`scripts/desktop-board-live.sh` (macOS, loki, the running dev app) creates a
throwaway project with one task, opens the project and its card, clicks
`task-status-in_progress` and asserts `naru task show` reads it within 2 s, then
runs `naru task update --status backlog` and asserts `task-panel-status`
follows within 2 s (timed); it deletes the project (and task) on exit. Not part of
`desktop-check.sh`.

`scripts/desktop-task-panel-live.sh` (task 2990; same setup, two throwaway
projects A and B) saves A's header description, folds and unfolds the todo
column, saves Acceptance and Artifact (Enter), adds a note and a subtask,
arms and confirms delete task on the subtask, then moves the task to B and
waits for B's board to show it; every write is asserted through the CLI's
read of the db. It wheel-scrolls the task panel to reach a section below its
fold, and holds the input lock across each click and the typing that
follows. Typing is real System Events input: another run typing outside the
lock at the same moment corrupts it.

### Create task (task 2913)

`projects/<id>/create-task` (the web's `CreateTaskPanel.tsx` in
`CreateTaskModal.tsx`) is the board with the create-task form in the task
panel's place (`board.rs`); the route is the board tab (`route::project_tab`
reads `""`, as `lastView.ts`), so the tab row shows Board selected. Every
project tab row ends with **Add task** (`project-add-task`, the web's
`tabs-action`), which opens the route.

- **Form**: the description (a multi-line input with the focus on arrival;
  its first line becomes the name), priority buttons (`medium` to start), tags
  (comma separated, `parse_tags`), **Create** and **Create + send to
  queued**. Both do nothing on a blank description (`board::can_create`,
  unit tested; the web's `required` field) or while a create is on its way.
- **Write**: `core::receipt::create_task(project, description, priority,
  tags, None, None, None, Some(status))`, the call `naru task create` and
  `POST /api/tasks` make, `status` `backlog` for Create (the API's default)
  and `todo` for send to queued. A success opens `projects/<id>` (the form
  closes, the board reloads with the card); a failure keeps the form and shows
  `<code>: <message>` in `create-task-error`.
- **Close**: Close or Escape (also from inside a field) opens `projects/<id>`
  without saving. Leaving the route any other way drops the form. A create that
  answers after its form was closed changes nothing but the board. The route
  is saved like any screen, so a relaunch on it reopens an empty form (as a
  web reload of the URL does).
- **Attachments** (`board_attach.rs`, `CreateTaskPanel.tsx` +
  `clipboardFiles.ts`): **Attach files** (`create-task-attach`) opens the open
  panel (multiple files); each pick stages a chip row `create-task-staged-<i>`
  with its `remove` (`create-task-unstage-<i>`). cmd+v (ctrl+v elsewhere) with
  an image on the clipboard stages it as `pasted-<ms>[-<i>].<ext>` (the
  extension types it server-side; a text paste is left to the focused field;
  the binding on the `CreateTask` context makes it work with no field
  focused). After the create, every staged file goes through
  `Store::create_attachment` (the call the API upload and `naru attachment add`
  make; a picked file is read then, so a vanished file is one failed upload).
  If some fail the task stays: the form keeps only the failed chips, shows
  `task created; N attachment(s) failed to upload — remove or retry`, locks the
  fields and hides Create + send to queued, and the primary button reads
  `retry N attachment(s)` (`done` when none are left); the next submit retries
  just those, never a second task. Adding, pasting and removing are dropped
  while a create is on its way or once the task exists; a pick answering after
  its form was closed is dropped (the form's `seq`). Tests:
  `tests/board.rs` (stage, remove, paste, upload, retry-only-failed);
  `scripts/desktop-create-task-live.sh` step 4 (real open panel and clipboard,
  `naru attachment list`).
- **Not ported**: the board's `a` shortcut and the command palette's entry,
  and dragging the form by its head (it is a side panel, not a modal).

| Id | Element |
| --- | --- |
| `project-add-task` | Add task, in the project tab row |
| `create-task` | The form |
| `create-task-description`, `create-task-tags` | The inputs |
| `create-task-priority-<low\|medium\|high>` | Priority; the chosen one is highlighted |
| `create-task-submit`, `create-task-submit-todo` | Create (backlog), Create + send to queued (todo) |
| `create-task-close`, `create-task-error` | Close; the last create's error |

`tests/board.rs` opens the form from Add task and from the route, checks a
blank create makes nothing, that Create and send to queued land backlog and
todo tasks with the chosen priority and tags and return to the board with the
card, and that Escape and Close save nothing. `scripts/desktop-create-task-live.sh`
(macOS, loki, jq) launches its own debug app on a throwaway home with one
project, opens the form from `project-add-task`, creates a todo/high/tagged task
and a backlog one (each in `naru task show` within 2 s, the form closed and the
card drawn) and checks Escape creates nothing. Not part of `desktop-check.sh`.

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
- **Read aloud** (task 2994, `inbox_speech.rs`), the web's transport: each
  row's button plays (`inbox-speak-<id>`, "read this item aloud"), shows
  pending while serve synthesises and stops ("stop reading this item");
  once it sounds, `inbox-rewind` ("go back 10 seconds") and `inbox-pause`
  ("pause reading" / "resume reading") appear. New's `inbox-readall` reads
  every unread item oldest first ("read every new item aloud, oldest
  first" / "stop reading the inbox"). The audio is serve's
  `GET /api/inbox/{id}/speak` (the configured voice), decoded with
  `voice_audio::WavDecoder` into a tape the output stream plays from (pause
  holds the head, rewind moves it back over kept samples), on
  `voice_audio::output_device` (a debug build: `BlackHole 2ch` only). Hearing
  an item marks it read; the item being heard stays on its view until it
  stops; a vanished item ends (the run moves on); leaving the screen stops
  it, and leaving New stops a run. A refusal is serve's message in
  `inbox-speak-error`. The speech speed is not applied (no stretcher, as
  `voice_audio.rs`). Live: `scripts/desktop-inbox-speech-live.sh` (needs the
  dev audio daemon, `scripts/dev-audio.sh`).
- Not ported: the unread badge on the nav row.

| Id | Element |
| --- | --- |
| `inbox` | The screen |
| `inbox-tab-<new\|read\|archived>` | A view; label "New (3)" |
| `inbox-item-<id>` | A row's header (click to open or close); label = the preview |
| `inbox-body` | The open item's markdown |
| `inbox-archive`, `inbox-assign`, `inbox-delete` | The open item's actions (archive's label is "Put back" when archived) |
| `inbox-assign-<project id>` | A project in the assign picker |
| `inbox-error` | The last write's error |
| `inbox-speak-<id>`, `inbox-rewind`, `inbox-pause` | A row's read-aloud button and, while it sounds, its transport |
| `inbox-readall` | New's read-all button |
| `inbox-speak-error` | Why a press did not sound, on its row |

## Knowledge base (phase 5, task 2895; front page task 2995)

`kb` is the web's front page (`KbView.tsx`, `kbFront.ts`) in its order, plus a
note's page. Reads are `core::kb::list` over `core::kb::kb_dir()` (the call
`naru kb list` makes), `core::kb_lookup::usage` (28 days) and `core::kb::dupes`
(`kb::DUPES_THRESHOLD`), all off the main thread. The kb is files, so a
`Changes` does not reload it: opening the screen or Refresh does (notes, usage
and dupes, and it re-reads an open note). The pure logic (`topicStats`,
`freshness`, `bubbleRadius`, `packBubbles`, `bubbleBounds`, `labelSize`,
`recentNotes`, `hitRate`) is `kb_front.rs`, unit-tested with the web's vectors.

1. **Stats row**: notes, added or updated this week, and the lookup hit-rate
   card (`NN%`, `—` with no lookups, `…` while loading; label `lookup hit rate:
   {hits} of {lookups} lookups found notes, {useful} used ({days} days)`).
2. **Ask**: a text box and an Ask button (Enter submits; disabled when empty or
   asking, label "Asking…"). The call is exactly `naru kb ask`'s and `POST
   /api/kb/ask`'s: `library::prompts(store)` off the data thread, then
   `kb::ask_with(.., llm::complete_structured(config::KB, .., kb::MODEL, .., 120
   s))` off the main thread, so the `kb` spawn template, the `NARU_CLAUDE_BIN`
   seam and the prompts apply. The answer is markdown in an info callout (a
   neutral "The notes do not answer that." when empty), the sources are chips
   (`{title} · {path}`) that open the note, Raw JSON is a toggle closed for each
   answer, an error is a red callout.
3. **Topics**: the freshness legend, the bubble map and a chip per topic (no
   All chip; biggest topic first). Picking (a bubble or a chip; the picked one
   again unpicks) shows `{topic} · {n} notes`, Close and that topic's notes,
   newest first. The map is circles placed as fractions of one aspect-ratio box
   (the web scales its SVG viewBox to the panel's width), at most 880 x 560 px;
   label sizes scale with that cap, so a panel narrower than it clips labels
   a little earlier than the web would. Bubble hit boxes are squares (later,
   smaller bubbles paint over a bigger one's corner). A merge that empties the
   picked topic reads as no pick.
4. **Recent notes** (10, with their topic) beside **Duplicates to merge**
   (wrapping when narrow): a cluster is `{n} notes, similarity {score}`, a radio
   per note (the first kept by default), the title opening its page, and Merge
   armed in place (`Keep “{title}” and delete {n} note(s)?`, confirm / cancel)
   before `kb::merge` runs off the main thread and notes and dupes reload; an
   error shows on its cluster. The web has no add, so there is none here.

A note's page (`core::kb::show`, as `naru kb show`): title, topic, updated,
tags, path, sessions and the body; Back returns to the list.

The body is cut at its ATX headings (`kb.rs::blocks`; a `#` line inside a
CommonMark code fence is not one, setext headings are left to the markdown
view). Each heading is drawn by the screen as its own element, role heading,
labelled with its text (code and emphasis markers dropped), so a live check
can read it; the text between them is gpui-component's markdown view.

| Id | Element |
| --- | --- |
| `kb` | The front page |
| `kb-stat-notes`, `kb-stat-week`, `kb-stat-hit` | The stat cards; label = value then label |
| `kb-ask-input`, `kb-ask` | The question box and the Ask button (label "Asking…" while asking) |
| `kb-asking`, `kb-answer`, `kb-ask-error` | The in-flight line, the answer callout, the error callout |
| `kb-source-<path>`, `kb-raw`, `kb-raw-json` | A source chip (opens the note), the Raw JSON toggle and its body |
| `kb-map`, `kb-bubble-<topic>` | The bubble map; a bubble (label `gpui: 4 notes, updated this week`) |
| `kb-topic-<topic>`, `kb-refresh` | The chips; label "gpui (4)" |
| `kb-drill-head`, `kb-drill-close`, `kb-drill-note-<path>` | The picked topic's heading, Close and its note rows |
| `kb-note-<path>` | A Recent notes row (`kb-note-topics/t/s.md`); label = its title |
| `kb-dupe-<first path>` | A duplicate cluster (`<first path>` is its first note) |
| `kb-keep-<path>`, `kb-dupe-note-<path>` | A cluster's keep radio (label "Keep {title}"), its title link |
| `kb-merge-<first>`, `kb-merge-message-<first>`, `kb-merge-confirm-<first>`, `kb-merge-cancel-<first>`, `kb-merge-error-<first>` | The cluster's Merge and its armed state |
| `kb-note`, `kb-note-title`, `kb-back` | The note page, its title, Back |
| `kb-heading-<n>` | The note's n-th heading (from 1); label = its text |

`tests/kb.rs` runs Ask over a stub `claude` (`NARU_CLAUDE_BIN`,
`NARU_CONFIG_FILE` at a missing file) headlessly.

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
  is one, the turns oldest first as the web's `.live-turn` bubbles (task 2980: the
  person's on the right in violet, Naru's on the left in cyan with a cyan left
  edge, no speaker line; a turn carrying a pasted picture or board ink shows it
  as a thumbnail, at most 192x144, fetched once per turn from serve's
  `GET /api/live/turns/<id>/ink` off the main thread; scrolls and follows the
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
| `live-turn-image-<id>` | A turn's picture thumbnail (only once its bytes are in) |
| `live-input`, `live-send` | The typed line and its Send (only while live) |
| `live-turns`, `live-jump-latest` | The transcript scroller; the "Jump to latest" pill (The Chat panel below) |
| `live-auto-send`, `live-composer-mic`, `live-attach`, `live-device-input`, `live-device-output`, `live-device-hint` | The composer's other controls |
| `live-staged-image`, `live-staged-image-remove` | The staged picture's chip and its × |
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

### The Chat panel (task 2987)

The Chat dock panel (`live::chat_view`, built from `parts()`; its logic is
`live/chat.rs`) works like the web's live chat (`LiveHub.tsx`, with the pure
rules of `liveScroll.ts`, `liveComposerReveal.ts`, `liveDraftMode.ts`,
`livePastedImage.ts` ported and unit tested). The Live route draws the same
transcript and composer, but its composer is always shown (only the docked
panel auto-hides it).

- **Scrolling.** The transcript (`live-turns`) is the one scroller: its
  column (`left`) carries `min_h(0)`, because as a flex item of the panel's
  column it otherwise grew to its content (3222 px in a 593 px panel, found by
  the headless test) and nothing scrolled. Wheel, trackpad and, while the
  transcript has focus (a click focuses it), PageUp / PageDown / Home / End /
  Up / Down scroll it. It **follows** new turns only while within 48 px of the
  bottom (`NEAR_BOTTOM_PX`); the person's own new turn (role `user`, id above
  the highest seen) always forces follow; a picture arriving, the composer
  showing or hiding, or anything else that moves the end (the scroller's
  `max_offset` changed since the last frame: a caption revealing its words, the
  error line, a window or dock resize) keeps a following transcript pinned
  (task 3009; the web's ResizeObserver and caption follow). Scrolled away, a
  "Jump to latest" pill (`live-jump-latest`, label `Jump to latest` or
  `Jump to latest (N new)`, N = turns since leaving) sits centred at the foot
  of the transcript; clicking it scrolls to the bottom and follows again.
- **Composer.** Shown iff the pointer is in the bottom 72 px of the chat body
  (or, while shown, anywhere over the composer), the input has focus, the
  draft is non-empty or a picture is staged. It leaves 1000 ms after the
  pointer does (a timer, cancelled when the pointer returns), and a blur with
  the pointer away waits that delay too. Hidden it takes no height. A mouse
  press counts as the pointer arriving (loki's click moves the pointer without
  a move event). It needs a session, as before.
- **Row.** The input (Enter sends), `live-device-input` / `live-device-output`
  (the choosers), `live-auto-send` (label `Auto` / `Draft`), `live-composer-mic`
  (the mic switch's `toggle_mic`; label = the mode, `connecting`, `live` or
  `muted`), `live-attach` (an open panel) and `live-send`, then the quiet line
  `live-device-hint` ("Microphone: ... · Speaker: ...").
- **Auto / Draft.** Auto posts each heard utterance (as before). Draft appends
  it to the box (`appendHeard`: one space, trimmed; every utterance lands
  however short) unless it ends with "send it" (`stripSendIt`, case and
  punctuation ignored, not inside a word): then the stripped piece is appended
  and the whole box is sent. The placeholder reads `draft — say "send it" or
  press Enter to send`. Remembered in the layout file (`panels.liveAutoSend`,
  `false` = Draft, absent = Auto).
- **Devices.** The choosers list the cpal input and output devices ("Default"
  first); the pick is saved in the layout file (`liveInputDevice`,
  `liveOutputDevice`, absent = Default), is what `devices::open_chosen` opens
  at the next join, and changing it while joined stops the audio link and
  joins again. The hard rule is unchanged and lives in `devices::choose_named`:
  a debug build opens only `BlackHole 2ch` (the lists offer only that, and any
  other pick is an error that opens nothing, with no fallback); a release
  build opens the named device, or logs that it is gone and uses the system
  default. AX ids of the open menu's rows: `live-device-option-<input|output>-<n>`
  (0 = Default).
- **Pictures.** Three ways to stage one: `live-attach` (an open panel), ⌘V into
  the focused input when the clipboard holds an image (a text paste still
  pastes text; the board's own ⌘V is a separate focus), and a drop of files on
  the panel. A picture is kept as a PNG, or re-encoded to one when it is a TIFF
  (the `image` crate is built with `png` and `tiff` only): anything else is
  "not a picture this app can read" for a paste, and for a picked or dropped
  **file** its absolute path is added to the draft instead (serve takes only
  pictures); over serve's cap (`LIVE_INK_MAX`, 8 MB) it is an error in
  `live-error` saying so. One picture is staged at a time, as a chip with a
  thumbnail (`live-staged-image`) and an ×
  (`live-staged-image-remove`) above the input. It rides the next turn, typed
  or heard (Auto), as `{"text", "image": {"png_base64"}}`; the text may be
  empty. A turn carries ink or a picture, not both: `media_for_turn` lets the
  picture win and the ink stays pending. The chip clears on success and stays
  on failure.

`scripts/desktop-chat-live.sh` (macOS, loki, the running dev app and dev serve
:7771; no audio device is opened) starts a throwaway session, posts 40 turns,
and asserts the newest turn is inside the transcript's frame, the pill appears
after a wheel scroll up and reads `(1 new)` after one more Naru turn, a click on
it shows the newest turn, the composer is absent with the pointer away, present
after a click in the bottom strip and gone about a second after the pointer
leaves, `live-auto-send` flips and the layout file remembers Draft, and a PNG
pasted with ⌘V stages a chip whose turn carries the picture (skipped when the
clipboard already holds an image or files, so the person's is never
overwritten), and a JPEG picked through Attach's open panel stages a chip and
an empty-text turn carries it as a PNG (`NARU_CHAT_SHOT=<path>` keeps a
screenshot). Not part of `desktop-check.sh`. `scripts/desktop-chat-follow-live.sh` (task
3009, same setup, runs in the VMs) posts 24 long turns, then makes the window
250 points shorter and asserts the newest turn stays inside the transcript
with no pill. Not driven live: speech into the
box in Draft mode and the composer's mic button (they need the dev naru-audio
on :7871; headless tests in `tests/live.rs` cover Draft), drag and drop (the
drop and Attach share `stage_paths`).

### Live audio (part B)

The app is the audio client the web page and naru-mac are: it joins the live
conversation's audio, captures the microphone, speaks Naru's turns and shows
them as captions. All the mechanics are naru-audio's (`live-protocol.md`).

- **Devices (a hard rule, `devices.rs::choose` / `choose_named`, which also takes the Chat panel's pick).** A debug build opens only the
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
  `POST /api/live/utterance {text}` (no `client`, so no 409). In Draft mode (the Chat
  panel's switch) they are appended to the input instead.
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
  The transcript rows show the caption text, so their labels read it. There
  is no separate caption line under the transcript (it repeated the last Naru
  turn; the web page has none, task 2980).

| Id | Element |
| --- | --- |
| `live-join` | Join / Leave; label `joined` or `not joined` |

`scripts/desktop-live-audio-live.sh` (macOS, loki, the running dev app, dev serve
and dev naru-audio, **BlackHole 2ch present** or it FAILs) starts a throwaway
session, presses Join (`live-join` reads `joined`), `naru live say`s a turn and
asserts it gets `played_at` within 40 s and its `live-turn-<id>` reads its full text,
speaks a sentence into `say -a "BlackHole 2ch"` and asserts a user turn with one
of its words lands, then presses Leave. The dev config (`~/.naru-dev/config.json`)
needs a `speech` section with a non-cloning model (e.g. `kokoro-v1.0`,
`bm_george`): naru-audio's default model has no voices and `speak` fails with
`unknown_voice`. BlackHole is a loopback, so the app's own speech also reaches its
microphone (the echo reference and `agent_speaking` exist for that). Not part of
`desktop-check.sh`.

### Whiteboard (part C)

Boards are what an agent pushes with `naru live board push` (markdown, html, an
image, a template, ...). The Live screen shows them beside the conversation (and
after it ends, while any board exists): what it steps through is, as in the web
panel (`LiveHub.tsx` `mergeBoards`), `GET /api/live`'s bodiless `boards` (the
session's newest twenty) merged by id with the global history `GET
/api/live/boards` (ten newest of every session plus every pinned board; task
2979: without it the app read one board behind the web, `20/20` vs `21/21`).
The first history page is refetched when the poll's newest board changes or a
session starts or ends, and after a pin; "more" adds the page below the oldest
loaded or polled board (`whiteboard::fold_first_page` / `fold_older_page` /
`older_cursor`, ports of `liveBoard.ts`); a failed history fetch keeps what was
loaded. A **markdown** board is drawn natively (task 2979): its text is read
once from `GET <serve>/api/live/boards/<id>/render` (`text/markdown`, which a
web view showed raw, asterisks and `#` included) into gpui-component's
markdown view on a `--panel` sheet at `.markdown-doc`'s 0.92rem; every other
kind is that route loaded in a web view (a document under the render CSP).

- **Which board shows** (`whiteboard.rs`, a port of `frontend/src/liveBoard.ts`,
  unit tested): each push replaces what is showing. A board id the view has not
  seen jumps to the newest, even from a step back; a poll with nothing new keeps
  the step (clamped, as the window slides); an empty list (the session ended,
  boards cleared) resets the view. Prev / next step one board and stop at the
  ends (no wrap).
- **The tools strip** (task 2979, a port of `.live-board-tools`, right-aligned
  28px buttons with a `--border` outline): `‹ n/N ›` (two boards or more),
  `more` (older boards remain), pin (amber when pinned; `POST
  /api/live/boards/<id>/pin`), new blank board (a live session only; `POST
  /api/live/boards`), zoom out / the zoom (`100%`, pressed: back to 100%) /
  zoom in (`liveBoardZoom.ts`'s 25%-400% in ×1.25 steps snapping through
  100%, back to 100% when another board shows; the markdown's text scales, a
  web view gets WKWebView's page zoom), and fill / restore (the whiteboard
  alone takes the screen). The pin, plus and corner glyphs are the web's
  24-unit SVG marks painted as paths. The label `live-board` (accessibility
  only beyond the visible `n/N`) reads `<n>/<total>: <title, else kind>`
  (`2/3: Plan`) or `No board`. The pen sits after new board and before the
  zoom (see "The pen" below). **Not ported**: Escape to restore from fill,
  wheel / pinch zoom and drag-to-pan.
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
| `live-board-more` | Load older boards |
| `live-board-pin` | Pin / unpin the board showing (label `pin this board` / `unpin this board`) |
| `live-board-new` | Start a new blank board |
| `live-board-zoom-out`, `live-board-zoom-reset`, `live-board-zoom-in` | Zoom out, back to 100%, zoom in |
| `live-board-maximize` | Fill the screen / restore (label says which) |
| `live-board-markdown` | A markdown board's native view (group) |
| `live-board-pen` | The pen (label `draw on the whiteboard` / `put the pen down`) |
| `live-board-undo`, `live-board-clear` | Undo the last stroke / clear the ink (only while the pen is on) |
| `live-board-ink` | The ink over the board; label `ink: <n> strokes, <m> pictures` (`, unsent` while new) |
| `live-board-still` | A web board's still, shown instead of the web view while the pen is on or it has ink |
| `live-board-ink-image-<id>`, `-remove-<id>`, `-handle-<id>` | A pasted picture, its × and its resize handle |

#### The pen (task 2984)

The web whiteboard's pen (`LiveBoardPanel.tsx`, `liveInk.ts`,
`liveBoardImages.ts`), in `live/pen.rs` over the pure port `ink.rs` (unit
tested case for case with `liveInk.test.ts` / `liveBoardImages.test.ts`).

- **Draw, undo, clear**: the pen button (magenta while on) turns a left drag on
  the board into a stroke (`#ff2bd6`, 3px, round; a click is a dot); undo and
  clear show while it is on. A board this client makes with new board opens
  with the pen on. Ink is per board id; points are the board's content
  coordinates, unzoomed, in the web's saved shape.
- **Over a web board**: the WKWebView covers GPUI content in its bounds, so a
  non-markdown board shows a **still** while the pen is on or the board holds
  ink: WebKit's `takeSnapshotWithConfiguration:` of the view (with the page's
  scroll and the zoom as its frame, `capture::web_snapshot`), drawn at its own
  size with the ink over it, the web view hidden. The still is taken once the
  page has finished loading (`with_on_page_load_handler`) and dropped when the
  board has no ink and the pen is off (the live view returns). A still does not
  follow the zoom, so the zoom is disabled while one shows, nor a resize (fill,
  restore, a dock or window change leave it at its size, top left); a snapshot that
  fails shows in `live-error` and is not retried until the page or the pen
  changes. A markdown board is GPUI's own: the ink sits inside its scrolled
  content and scrolls with it.
- **Pictures**: ⌘V with the board focused (a click focuses it; key context
  `LiveBoard`) or a dropped image file places each picture as the web does
  (`placeImage`: at most 60% of the visible box, centred, cascaded), then the
  pen goes up; with the pen up a picture is dragged to move, its magenta corner
  resizes, × removes. On a web board pictures need its still (the pen on).
- **Saved**: a board's ink is read from `GET /api/live/boards/<id>/ink-state`
  the first time it shows (merged under anything drawn meanwhile,
  `hydrateInk`) and written with `PUT` 500 ms after an edit, one at a time per
  board, retried after 5 s, never before its read settled; the shape is the
  web's (`{v:1, strokes, images, dirty}`), so the web page and the app share
  it. Restored unsent ink takes the frame the board shows at.
- **Sent**: the next turn this client sends (a typed line, or naru-audio's
  utterance) carries new ink as `ink: {board_id, png_base64}`, then the ink is
  marked sent and stays on the board. The PNG is, for a web board, the still
  with the pictures and strokes composed over it (`ink::flatten_png`: an SVG
  rendered by resvg at 2x, 1x past 8 MiB); for a markdown board on screen, the
  window's own pixels under the board, ink included, read on the next render
  (`capture::window_area_png`, `CGWindowListCreateImage` of this process's
  window looked up at run time: the SDK marks it obsolete) when every stroke
  and picture is scrolled into view; otherwise the web's caption sheet (the
  board's name and kind) under the ink, sized to hold all of it. One turn
  carries the ink at a time: a turn sent while another carrying it is on its
  way goes without. A flatten that
  fails sends the words alone and says the drawing stays for the next turn.
- **Frozen**: while a board holds unsent ink, stepping, new board, zoom and
  fill do nothing (disabled) and a newly pushed board does not take the view
  (`heldBoardView`).
- **Differences from the web**: an html board's PNG is its real pixels (the
  web cannot read a sandboxed frame and sends the caption); a markdown board's
  is the window's pixels rather than its DOM re-rendered; a web board with ink
  is a still until cleared (the web keeps the live frame under the ink); the
  layout bar is not locked by unsent ink (the web's `frozen` dock lock), so a
  dock change can reflow a markdown board under its ink.
- **Tests**: `ink.rs` and `capture.rs` unit tests; `tests/live.rs` (draw,
  undo, clear, save, restore, send with ink, freeze, paste and ×, a web
  board's pen). `scripts/desktop-live-pen-live.sh` (macOS, loki, sips, curl,
  the running dev app and dev serve) drives it with real mouse drags: a stroke
  on a markdown board saved to serve dirty, undo and clear, a cmd+v picture
  (skipped when the person's clipboard holds an image or files, which cannot
  be put back), a typed turn whose ink PNG holds the pen's magenta over the
  board and leaves the ink sent, then an html board's still drawn on and sent
  with its own pixels under the ink (`NARU_PEN_SHOT=<path>` keeps a window
  screenshot). Not part of `desktop-check.sh`.

`scripts/desktop-live-board-live.sh` (macOS, loki, sips, the running dev app and
dev serve) starts a throwaway session, pushes a markdown and an html board, and
asserts the label follows (`N/N: Page`, N counting the history too, stepping to
`N-1/N: Notes` drawn natively as `live-board-markdown`, no wrap past the last, a
third push jumping to `N+1/N+1: Third` from a step back), that the board area of a window
screenshot holds real content for each board and a different picture per board,
and that the area no longer holds the picture on the Inbox and holds it again on
return. Not part of `desktop-check.sh`.

## CC Dashboard (phase 7, task 2897)

`dashboard` (the first-launch screen) is a port of the web CC Dashboard
(`CCDashboardView.tsx`), `crates/naru-desktop/src/cc.rs`. It reads exactly what
the CLI reads, on a store of its own (`Data::open_store`) on the background
executor, never the data thread (task 2959: a cold sync on a fresh db indexes
every transcript, ~1 min, and held every other screen's reads and the
outside-commit polling). Its commits now arrive as a `Changes` (another
connection's), so a sync that ingests reloads the other screens (`Main::reload`,
not the dashboard): every poll tick during a cold sync, and a dashboard refresh
that found a grown transcript. The syncs of overlapping loads (a Refresh or
window change during a cold one) take turns on one lock in `load`. The reads: `cc::sync(&mut store, false)`, then
`cc::collect(store, window)`, or for `cc-5h` / `cc-7d` serve's cached `GET /api/cc/usage` +
`cc::usage_window_start` + `cc::collect_since` (no open window or no usage
endpoint is shown in `cc-error`, as the CLI's `unavailable`); beside it
`cc::scorecard(store, None, None, None)` (unbounded). Totals come from
`overview`; only the displayed `sessions` rows are cut to
`cc::MAX_SESSION_ROWS` ("Showing N of M"). The one HTTP read is usage
(task 2998): serve's cache, as the web's and the header chips', never
`usage::fetch()` (a second caller on the same token is answered 429).

- **Window** (screen state, not saved; default `30d`): 7 days, 30 days, 90
  days, All time, Current 5H / 7D CC session; a row of chips plus Refresh
  where the web has a Timeframe select (kept: one click, and every window
  has its own id). **Tabs**: Overview, Skills &
  Agents, Projects, Sessions.
- **Reloads**: on opening the screen, on a window change, on Refresh, and every
  20 s while the screen is open (and no session detail is open). Not on a
  `Changes` (collecting is expensive; transcripts are not the db). One poller
  per visit ticks every 5 s: the live card every tick and the usage card every
  60 s while the overview shows, the dashboard every 4th. A load carries a
  generation: an older answer never replaces a newer one, and one for a
  window no longer selected is dropped. A failed load keeps the data already
  shown and puts the error in `cc-error`.
- **Overview**: the six KPI cards (the web's value and sub text), Live Sessions
  (`cc::live(15|60)` off the main thread, via `background_spawn`; counts,
  tokens/min, cost, a card per session with branch, models, ago, per-minute
  spark bars and subagents), Subscription Limits (serve's `/api/cc/usage` off the main
  thread: bars with the 70 % / 90 % bands, reset text, extra credits; an error
  reads "Usage unavailable — ..."), the Models donut (top 6 by tokens plus
  `other`, gpui-component's `PieChart`) and the Daily token usage diverging
  bars (cache read + write up, input + output down, independent scales, drawn
  with divs; first and last date under it). The KPIs come first (the web has
  the live and subscription cards first).
- **Tables** sort as the web's `DataTable`: click a header to sort, the same
  key again flips; a new key starts descending; the initial sorts are the
  web's (tokens for skills, agents and projects, `start` for sessions, agent
  ascending for the scorecard). The sort is screen state per table. A Sessions
  row opens the session detail (`open_cc_session`); other rows are not links.
- **Formatters** are ports of `sessionDetail.ts` / `ccScorecard.ts` with JS
  semantics (`to_fixed` breaks a tie upward like `toFixed`; Rust's `{:.N}`
  rounds to even), unit tested in `cc.rs`.
- **Scorecard date bounds** (task 2969): the Scorecard panel's `since` and
  `until (exclusive)` text inputs (`cc-score-since`, `cc-score-until`,
  placeholder `YYYY-MM-DD`; the web's date inputs) feed
  `core::cc::scorecard(since, until)`, the call behind `naru cc scorecard
  --since/--until` and `GET /api/cc/scorecard`. A blank box is no bound; a
  complete (10+ character) value or an emptied box reloads, a half-typed one
  waits; the bounds live in the dashboard state and every poll reuses them.
  Core validates (`YYYY-MM-DD` or a UTC timestamp), so a bad date shows as
  `cc-scorecard-error` while the rest of the dashboard stays. Scorecard rows
  carry `cc-score-<agent>-<model>`. Every legend (token kinds, the Models
  donut, model changes) is at parity.
- **Not ported**: the `useLiveContext` report, the
  session rows as links (a click opens the detail instead). The
  project-scoped copy is below (Project dashboard).
- **Ids**: a chip's accessibility label gets ` (selected)` appended while it is
  the selected window or tab.

| Id | Element |
| --- | --- |
| `cc` | The screen |
| `cc-error` | The last load's error |
| `cc-window-<7d\|30d\|90d\|all\|cc-5h\|cc-7d>`, `cc-refresh` | Window selector, Refresh |
| `cc-tab-<overview\|skills-agents\|projects\|sessions>` | Tabs |
| `cc-generated` | Label `<window> <generated_at_unix>` of the loaded dashboard; changes on every landed load |
| `cc-kpi-<sessions\|messages\|tokens\|cost\|cache-hit\|avg-session>` | KPI card; the **label is the raw overview value**: integer for sessions / messages / `total_tokens`, `est_cost_usd` `{:.2}`, `cache_hit_ratio` `{:.4}`, `avg_session_minutes` `{:.2}`; the visible text is the web's formatted value |
| `cc-live-15`, `cc-live-60`, `cc-live-session-<id>` | Live card window and its session cards |
| `cc-usage-error` | The subscription card's error |
| `cc-usage-<5h\|7d\|7d-opus\|7d-sonnet>` | A subscription bar's percentage; label = the shown `N%` |
| `cc-sessions-count` | "Showing N of M (most recent)." or "N sessions." |
| `cc-body` | The scrolling body under the tabs (an AX group; `reveal_in cc-body <id>` scrolls a row into its visible part) |
| `cc-score-since`, `cc-score-until` | Scorecard date inputs |
| `cc-skill-<skill>`, `cc-agent-<agent>`, `cc-project-<path>`, `cc-session-<session id>` | Table rows (the session row's label is its start and project) |
| `cc-sort-<skills\|agents\|scorecard\|projects\|sessions>-<key>` | A sortable header |

Headless tests (`tests/cc.rs`) point `NARU_CC_PROJECTS_DIR` and `NARU_CC_LEDGER`
at a synthetic tree (the real ledger holds thousands of headless rows) and
`NARU_SERVE_URL` at nothing, so the usage card never reaches a serve, the
network or the keychain.

### Session detail and timeline (task 2897)

A session opens over the dashboard from its Sessions row (`Main::open_cc_session`) and closes with Back or on leaving the `dashboard` route (`src/cc_session.rs`). Every read is the `core::cc` call the CLI makes, on the data thread, after the `cc::sync` those verbs run first: `session_detail` (`naru cc session`) for Detail, `session_graph` with limit 5000 (`naru cc graph`) for Timeline, `node_text` (`naru cc text`) for a row's body. The project select is `cc::assign_one` (`naru cc assign --session`) or `Store::cc_unassign` for the session itself (`naru cc unassign`), followed by a detail reload. Loads happen on open, on Refresh and on switching Detail/Timeline. A failed load shows in `cc-session-error` and keeps what was loaded. Details (with the project select) sits under the KPIs rather than at the end as on the web, so re-assigning needs no scroll.

The pure half is a port of `frontend/src/sessionDetail.ts` and `sessionTimeline.ts` (formatters, the timeline-by-agent geometry in the web's viewBox units, thread order, note and waiting-label placement, `timeline_rows`, `node_text_target`), unit-tested in the module. The timeline list is a virtualized `uniform_list` of fixed-height rows; a row with text opens the node text panel, which replaces the list while open.

Not ported: the timeline's model-colour legend (`timelineLegend`), whiteboards history (a muted line when `live_session_id` is set), the timeline's search/kind/thread filters, per-subagent project assignment, sortable tables, and the hatch pattern, donut and sparkline (drawn as a translucent whole-span bar, a stacked bar and bar rows).

| Id | Element |
| --- | --- |
| `cc-session` | The session screen (a group) |
| `cc-session-back`, `cc-session-refresh` | Back to the dashboard, reload |
| `cc-session-title` | `Session <short id> · <project>` |
| `cc-session-view-detail`, `cc-session-view-timeline` | The mode toggle |
| `cc-session-error` | The last load or write error |
| `cc-session-kpi-<name>` | A KPI card; `<name>` is tokens, cost, duration, messages, tool-calls, agent-runs, cache-hit or tokens-per-min. The label is the raw value (`total_tokens` as an integer, cost `{:.2}`, duration minutes `{:.1}`, cache-hit as a percentage) |
| `cc-session-gantt-<n>` | Row n of Timeline by agent (main is 0), labelled `<name>, <model>, <cost>` |
| `cc-session-gantt-hint` | The sentence above the chart |
| `cc-session-assign` | The Details project select button (its label is the current project) |
| `cc-session-assign-<project id>`, `cc-session-unassign` | A choice (projects with a local path, plus the one already assigned), and "auto (cwd)" |
| `cc-timeline-row-<n>` | Timeline row n (only the visible ones are drawn), labelled with its visible text; a row with text is a button |
| `cc-node-text`, `cc-node-text-close` | The node text panel (titled with the node's name), its close button |

`tests/cc_session.rs` runs over a synthetic transcript tree (`NARU_CC_PROJECTS_DIR`, one session with a subagent): the KPIs equal `session_detail`, the timeline rows follow `session_graph`, a row opens its node text, an assignment lands in `cc_assignments`, and Back closes the session.

`scripts/desktop-cc-live.sh` (macOS, loki, jq, sqlite3) is the acceptance check: it launches its own debug app on a frozen `.backup` copy of the dev db with an empty `NARU_CC_PROJECTS_DIR` (so the sync the app and the CLI both run ingests nothing and the totals cannot move between the two reads), asserts the first launch opens the dashboard, and for 30d, 7d and all that every `cc-kpi-*` equals `naru cc summary --window`; then it opens the newest session, compares `cc-session-kpi-tokens` with `naru cc session`, opens its Timeline and goes Back. Not part of `desktop-check.sh`.

### Project dashboard (task 2913)

`projects/<id>/dashboard`, the first tab of the project tab row
(`project-tab-dashboard`, the web's `PANE_TABS` order), is the CC Dashboard
scoped to one project (`CCDashboardView tab="overview" projectId=<id>`), drawn
by `cc.rs` with the same ids. `cc::scope_of(route)` names the dashboard a route
is (`Some(None)` global, `Some(Some(id))` a project's); `Dashboard::scope`
holds the scope its state belongs to, and a load for another scope starts the
state over, the global dashboard's included when you come back to it (as each
web mount starts fresh: window back to 30d, tab back to Overview, the old visit's poller stopped by
`poll_gen`, an answer for another scope dropped).

- **Read**: what `GET /api/projects/<id>/cc` reads, on the data thread:
  `Store::get_project` (an unknown id is `not_found` before any sync), the
  paths `previous_paths` + `local_path`, `cc::sync`, then
  `cc::collect_for_project` (or `collect_for_project_since` for `cc-5h` /
  `cc-7d`); sessions capped for display as on the global page. No scorecard.
  A project with no folder is the zero dashboard, not an error.
- **Page**: the window selector and Refresh, the six KPI cards, the Models
  donut and Daily chart, then the Sessions table inline (a row opens the
  session detail over the tab; Back returns to it). No tab strip, no Live
  Sessions and no Subscription Limits card (both are account-wide, as on the
  web), and the poller refreshes only the dashboard (every 20 s).
- A session open over one dashboard closes when the route moves anywhere
  else, the other dashboard included.

`tests/cc.rs` opens `projects/1/dashboard` over the synthetic tree with the
project's folder set to the sessions' `cwd`: the KPIs equal
`cc::collect_for_project`, the sessions show inline, there are no tabs or live
card, a session opens and Back returns, and another project's tab starts over
at 30d with zero sessions. `scripts/desktop-project-dashboard-live.sh` (macOS,
loki, jq, curl, python3) is the acceptance check: on a throwaway home it writes
a transcript tree with two sessions under project Alpha's folder and one under
Beta's, runs its own debug `naru serve` on a free port (7796 unless
`NARU_PROJECT_DASHBOARD_PORT`) and its own debug app, opens Alpha's Dashboard
tab, and for 7d and all compares every `cc-kpi-*` with that serve's
`/api/projects/<id>/cc`; the scoped count is 2 against `naru cc summary`'s 3,
Alpha's rows are listed and Beta's is not. Not part of `desktop-check.sh`.

## Agent watcher (phase 8, task 2906)

`agent-watcher` is a port of the web page `AgentWatcherView.tsx`
(`docs/agent-watcher.md`): `src/watcher.rs` loads and draws, `src/orbit_layout.rs`
is the geometry (a pure port of `frontend/src/agentOrbit.ts`: `ageRadius`, slot
angles, `layoutOrbit` with its relax-until-no-clash loop, `maxDots`, `titleChars`,
dot placement on `DOT_RING`, label side, `orbitBoxes` / `fitView`, `groupQueue`;
unit tested, with the web's no-overlap case for 1 to 8 slots over four age mixes).
`AgentOrbit`'s job, agent, queue and project types are not exported from `core`,
so `orbit_layout::Feed` mirrors the fields the map reads and `watcher::feed_of`
fills it.

- **Data**: the calls `GET /api/agents/orbit` makes, with no HTTP and no core
  change. `agents::list_panel` then `agents::watch(sessions, 60)` (a `claude agents`
  call and transcript reads) run under `background_spawn`: not on the main thread
  and not on the data thread. `agents::attach_tasks` and `orbit::from_store` run
  on the data thread (`Data::call`) over what the first step captured. A failed
  `list_panel` is `agentsAvailable: false`: jobs still listed, no sub-agents, a
  muted line says so. Host stats are `core::system::stats()` off the main thread.
- **Reloads**: on opening the screen, and every 5 s while it is open (one poller
  per visit; it stops at its next tick once the screen is left) a full read
  (sessions included) plus a stats read. A `Changes` rebuilds the feed from the
  last read's sessions (no new `claude` call), so a `naru task update` shows
  within the 500 ms poll. A load carries a sequence number: an older answer never
  replaces a newer one; at most one full read is in flight. A failed load keeps the
  data shown and puts the error in `watcher-error`.
- **Map**: the 1000 x 1000 map scaled to fit the area (the view is `fit_view` of
  every painted box, centred, aspect kept, until the person pans or zooms), the ring, spokes Naru to
  each job and twigs job to dots (and Naru to its own agents) drawn on a GPUI
  `canvas`, Naru's disc at the centre (AX label `Naru: <state>`, `idle`
  with no live session), job discs ringed in the job colour (heavier ring and a
  tint while working, dimmed while idle), the title and `project · stage` (amber
  `needs you` while waiting), dots coloured as on the web (working = the job
  colour, waiting = dashed grey, done = grey, ticked in its label) and labelled by
  role (a workflow step by its node title). Colours come from the app theme
  (`info` for Naru's own agents, `warning` for waiting).
- **Centre mark** (task 3012, the web's `CentreMark`): Naru's disc (panel
  fill, bold "Naru" near its foot) carries the live mark in a 116-unit box at
  its top: the saved built-in skin (`nav_skin`; a custom one falls back to
  waveform), in this app's conversation's mode when it is paused or speaking,
  else `mark::orbit_mode` of the polled state (speaking, working/resting =
  think, else idle), wearing `mark::orbit_palette` (theme `cyan` / `violet` /
  `amber` per look; idle and paused the mark's own, not the brand's). While the
  route or the Agent watcher panel shows, `animate_bursts` notifies `Main` every
  `FRAME` (Main, not a view, for the reason under "The nav mark"), so it moves
  with the nav mark off. `scripts/desktop-watcher-mark-live.sh` (nav mark
  off) asserts the disc is drawn and moving.
- **Hover** (task 2974) over Naru, a job or a dot shows a block beside it
  (right, else left, else over it; kept inside the map: `tool_burst::place_hover`,
  the web's `placeHover`, with the block's height estimated since GPUI lays it
  out after placing): name, detail line, state, then the newest four messages
  (tool calls left out, each squashed to one line of at most 280 characters).
  A job's are its session's `cc::session_chat(id, 40)`, a sub-agent's
  `cc::subagent_chat` (its key `<session>/<agent id>`), read off the main
  thread when the block opens and re-read on every 5 s tick while it is shown
  (a read still in flight is not restarted; one for a node no longer hovered is
  dropped); Naru's are the feed's `recent` turns (you / naru). A workflow job or
  step, or a job with no matched session, says `No transcript to show.`; else
  `Reading…`, `Transcript unavailable.` or `Nothing said yet.`.
- **Tool-call bursts** (task 2974; `src/tool_burst.rs`, a pure port of
  `frontend/src/toolBurst.ts`, unit tested): each landed feed's calls not in
  the previous one leave their node (Naru, a job, a dot; a sub-agent past the dot
  cap: its job) as chips, kind icon and colour, `Read ×5` coalescing, at most 3
  per node with `+n`, red on an error (a call seen open that later fails bursts
  again); a new sub-agent under a node is an `Agent` chip. The first feed after
  opening only records. Chips leave sideways away from Naru (a dot: from its
  job), flipped when the widest would leave the view, stack in a column, fly
  40 units (grown with the label floor, as the web's boost), grow from half size
  and fade over 2.4 s, 0.2 s apart; a 33 ms repaint loop runs only while one is
  in flight. They pan and zoom with the map and take no pointer.
- **Click** a task job or a queued task: the project's board opens with the task
  panel on that task (`Main::open_target`; the board holds the id as `pending`
  until its tasks load). A workflow job or queued workflow opens `workflows`.
- **Queue** (top-right over the map, `Queue (n)`): grouped per project in the
  project list's order with a project-coloured heading bar, blocked items dimmed,
  then a grey `Workflows` group; scrolls. **Stats** strip under the map: CPU, MEM,
  GPU sparklines over the history with the newest percent (GPU says `unavailable`
  when the host cannot report it) and a disk meter. Both collapse from their
  heading; the state is screen state, not saved.
- **Pan / zoom** (the web's `usePanZoom`, task 2564): the shown view is
  `Watcher::view()`, the person's `user_view` once set, else the fit; it is held
  across live updates until **Fit** (`watcher-fit`) or reopening the screen. Drag
  the map (also from a node, past 4 px) to pan: the content follows the pointer;
  that drag's click on a job or queued item is dropped. The wheel zooms about the
  pointer (`orbit_layout::wheel_factor`, `exp(-dy * 0.002)`, `0.01` with ctrl, wheel
  up in); `watcher-zoom-in` / `watcher-zoom-out` (top-left, x1.25 / x0.8) zoom about
  the centre. The pure maths is `orbit_layout::zoom_view` (point under the cursor
  stays put, view kept within `VIEW_MIN` 200 .. `VIEW_MAX` 4000 across) and
  `pan_view`. The queue panel and the buttons swallow their own press and wheel.
  A trackpad pinch (`on_pinch`, `1 + delta`) zooms about the pointer too; a
  touch-screen two-finger pinch is not a separate path here.
- **Not ported**: the `prefers-reduced-motion` chip fade, the animated live mark in
  Naru's disc, the small-tab label boost (labels are scaled with the map, never
  under 9 px), the persisted collapse state, and `stalled`: serve's `mark_stalled`
  watchdog is in-memory in the serve process, so the app never has it and a job
  is never `stalled` here.

| Id | Element |
| --- | --- |
| `watcher` | The screen |
| `watcher-error` | The last load's error (only while there is one) |
| `watcher-generated` | Label = the loaded feed's `now` (Unix seconds); changes on every landed load |
| `watcher-naru` | Naru's disc; label `Naru: <state>` |
| `watcher-job-task-<id>`, `watcher-job-workflow-<run id>` | A running job; label = its title (click opens it) |
| `watcher-agent-<kind>-<id>-<n>`, `watcher-agent-naru-<n>` | The n-th (from 0) sub-agent dot of a job, or of Naru; label = the dot's text (role or step title, ` ✓` when done) |
| `watcher-zoom-in`, `watcher-zoom-out`, `watcher-fit` | The zoom buttons; Fit returns to the auto-fit |
| `watcher-queue`, `watcher-queue-toggle` | The queue panel, label `Queue (n)`; its heading (collapse) |
| `watcher-queue-task-<id>`, `watcher-queue-workflow-<id>` | A queued item; label = its title |
| `watcher-stats` | The System stats card, label `System stats`; collapsed it hugs its one line (task 3010) |
| `watcher-stat-<cpu\|mem\|gpu\|disk>` | A stats row, or collapsed a `NAME n%` item on the toggle's line; label = the newest percent (`23%`) or `unavailable` |
| `watcher-stats-toggle` | The stats heading (collapse), label `System`; collapsed it is the whole strip, label `System stats` |
| `watcher-hover` | The hover block; label = the node's name |
| `watcher-hover-turn-<n>` | Its n-th (from 0, oldest first) message; label `<who>: <text>` (`asked`, `agent`, `you`, `naru`) |
| `watcher-hover-empty` | Its empty-state line; label = the text |
| `watcher-chip-<node>-<burst>-<i>` | A tool-call chip in flight: `<node>` is `naru`, `<kind>-<id>` or an agent key, `<burst>` the burst's sequence number; label = the chip text (`$ Bash cargo`) |

`tests/watcher.rs` points `NARU_CLAUDE_BIN` at a path that does not exist (so
`list_panel` fails, the `agentsAvailable: false` path, and no real session is ever
read) and seeds a project with an in-progress task and two todos (one blocked): the
job, queue and stats ids appear, a click on the job or on a queued task opens the
board with the task panel on it, another connection's close removes the job, the
5 s poll lands a later read, and the queue collapses.

`scripts/desktop-agent-watcher-live.sh` (macOS, loki, jq, curl; the running dev
app and dev serve :7771) seeds a throwaway project (running, queued and blocked
tasks), opens Agent watcher and asserts the job and queue ids, that the app's queue
ids for the project equal the ones in dev serve's `GET /api/agents/orbit`, that
`naru task update --status done` removes the job node within 7 s, and that a click on
a queued task shows the project's board (`screen-title` = its name) with
`task-panel`. It also drives pan and zoom with real loki input, using Naru's disc
frame as the probe: a drag moves it by the drag's vector, a wheel scales it with the
pointer's point held, + / - zoom, a wheel over the queue changes nothing, Fit restores
the start frame. It deletes the project on exit. Not part of `desktop-check.sh`.
The click needs the throwaway project's queue rows on screen: a dev db holding
hundreds of other todo/in_progress tasks scrolls them out of the queue panel and
the click step fails (`NARU_DEV_DIR` / `NARU_DEV_SERVE_URL` point it at a clean
dev env). A Claude Code session running it must unset `CLAUDE_CODE_SESSION_ID`,
or the close guard refuses the `--status done` step while its own subagents run.

## Ambient (phase 8, task 2907)

`ambient` is a port of the web page `AmbientView.tsx` (`docs/live.md`, "The
Ambient view"), a global nav row after Live (the web reaches it from the nav's
Listening badge): what naru-audio's ambient listener heard in the last two
minutes, oldest first, newest at the bottom. `src/ambient.rs` loads and draws;
its `lines` / `speaker_label` are a port of `frontend/src/ambientLog.ts` (same
skip rules, speaker names and markers), unit tested.

- **Data**: the log lives only in naru-audio's in-memory ring, so this is audio
  and stays in serve: `GET /api/live/ambient/log` through `serve.rs`, read on
  opening the screen and every 1 s while it is open (one poller per visit,
  checked before each read, so leaving sends no more; a new visit starts empty,
  as the page mounts). Nothing is stored. A failed read keeps the lines shown and
  says why in `ambient-error`: muted while not listening (no naru-audio is
  expected news then), the danger colour while listening.
- **Listening**: the live session's `ambient` from the live poll the app already
  makes (`GET /api/live`, `live::Session::ambient`); `null` (no host report) or
  no session is Not listening.
- **Follow**: a new newest line scrolls to the bottom unless the reader has
  scrolled more than 40 px up, as on the web.

| Id | Element |
| --- | --- |
| `ambient` | The screen |
| `ambient-status` | Label `Listening` or `Not listening` |
| `ambient-line-<n>` | The n-th line (from 0, oldest first); label `<speaker>: <text>` |
| `ambient-empty`, `ambient-loading` | Nothing heard in 2 minutes; before the first read |
| `ambient-error` | The last read's failure (only while there is one) |

`tests/live.rs` (its stub serve answers `/api/live/ambient/log`, or 503) checks
the lines oldest first with the session's `ambient: true`, a new line on the next
1 s read, the error and the empty note, and that leaving the screen stops the reads.

`scripts/desktop-ambient-live.sh` (macOS, loki, jq, curl; the running dev app and
dev serve :7771) opens Ambient and asserts the app's `ambient-line-*` labels equal
dev serve's own `GET /api/live/ambient/log` read the same way (or `ambient-empty`
for no lines, `ambient-error` when the relay fails, as with no dev naru-audio on
:7871), and that `ambient-status` matches dev serve's `session.ambient`. It writes
nothing. Run with a stub naru-audio on :7871 serving a fixed `/ambient/log` it
checks real lines without a microphone; the `Listening` state was checked
headless only (a live dev session with a host's ambient report drives it).
Not part of `desktop-check.sh`.

## Artifacts (phase 8, task 2908)

`projects/<id>/artifacts` shows the project's artifacts (`artifacts.rs`; the web
tab is `ArtifactsView.tsx`): the list on the left (`+ New artifact`, then a row
per artifact, name and `<content type> · <task name, or "task N">`, in name
order), the selected one on the right as its name, Edit and Delete, and the
preview; creating or editing replaces the preview with the form.

- **Data**, all through `core` on the data thread: the list is
  `Store::list_artifacts(Some(project))` (what `naru artifact list` makes; it
  carries the bodies, so no second read), the task picker
  `Store::list_tasks(Some(project))`, create `create_artifact`, edit
  `update_artifact` with the full form (`task_id`, `name`, `content_type`, `body`,
  as the web sends it), delete `delete_artifact` (no confirmation, the contract
  and the inbox's delete). These are what the API handlers call and have no side
  effect outside the store.
- **Reloads**: on opening the tab, after each write of its own (success or
  failure) and on every `Changes`. A failed load keeps what was loaded and shows
  the error; a failed write shows `<code>: <message>` (`board::describe`). Both
  are in `artifacts-error`. The selection is screen state, reset when the project
  changes; a selected artifact gone after a reload is deselected (and its edit
  form closed). A create or edit that succeeds selects the saved artifact and
  closes the form; a failure keeps the form open.
- **Form** (`artifactDraft.ts`'s rules, ported and unit tested in `artifacts.rs`):
  name (trimmed, at most 200 characters), content type buttons, a task button
  list (`(none)` and the project's tasks by name) and a plain multi-line input
  for the body (non-empty by `trim`, at most 2 MiB of UTF-8, stored verbatim).
  The first error shows live in `artifact-draft-error`; Create / Save does
  nothing unless there is none and the draft differs from what is stored.
- **Preview**: `text/markdown` is `TextView::markdown` of the body, natively.
  `text/html` and `image/svg+xml` are documents that must run under the render
  route's CSP (`sandbox allow-scripts`, no same origin), so they go in a second
  web view (not the whiteboard's) that loads
  `<serve>/api/projects/<project>/artifacts/<id>/render`; the body is never
  loaded as a string. It loads when the selected artifact changes, after the
  app saves it, and when a `Changes` reload shows its `updated_at` moved.
  `Main::set_artifact_surface(base, factory)` (called by `main.rs` with serve's
  base and `artifacts::web_factory`) turns it on; headless tests use a recording
  `Surface`. A load the view refuses is shown in `artifacts-error` and retried.
- **Navigation is confined** (`artifacts::navigation_allowed`, unit tested with
  the whiteboard's adversarial cases): only `about:blank`, `about:srcdoc` and
  `<serve>/api/projects/<digits>/artifacts/<digits>/render` (a query or fragment
  is fine; no dot segments, `%` or `\`).
- **Visibility** (`artifacts::web_visible`, applied in `Main`'s render): shown
  only on the Artifacts tab with an html or svg artifact selected, no form open
  and no overlay (the switcher) open; hidden otherwise, because a native view
  covers GPUI content.
- **Not ported**: syntax highlighting in the body (a plain `Textarea`, not the
  code editor), the delete confirmation (none, as above), and reporting the
  tab's focus to the live context (`useLiveContext`).

| Id | Element |
| --- | --- |
| `artifacts` | The tab |
| `artifacts-new` | `+ New artifact` |
| `artifact-item-<id>` | A row; label = the name |
| `artifacts-empty` | `No artifacts yet.` |
| `artifact-detail-name` | The selected name; label = the name |
| `artifact-edit`, `artifact-delete` | The selected artifact's actions |
| `artifact-markdown` | The markdown preview (group) |
| `artifact-web` | The web view's area; label = the render URL |
| `artifact-form` | The form |
| `artifact-name`, `artifact-body` | The inputs |
| `artifact-type-html`, `artifact-type-svg`, `artifact-type-markdown` | Content type; ` (selected)` on the chosen |
| `artifact-task` | The task picker; its buttons are `artifact-task-none` and `artifact-task-<task id>` |
| `artifact-save`, `artifact-cancel` | Create / Save, Cancel |
| `artifact-draft-error` | The first error of the draft |
| `artifacts-error` | A failed load, write or web view load |
| `project-tab-dashboard`, `project-tab-board`, `project-tab-workflows`, `project-tab-git`, `project-tab-files`, `project-tab-artifacts`, `project-tab-terminal`, `project-tab-settings` | The project tab row (every project screen) |

`tests/artifacts.rs` checks the tab row, name order, the markdown preview, create
/ edit / delete (and a duplicate name's `conflict`) landing in the db, another
connection's artifact and delete following, and, with a recording `Surface`,
the html artifact loading its render route and the view hidden while the form is
open or off the tab.

## Project settings (phase 8, task 2909)

`projects/<id>/settings` (`settings.rs`; the web tab is `ProjectSettingsView.tsx`,
its folder picker `DirBrowser.tsx`) is the tab row's third tab: four sections,
Project folder, Shared notebook, Parent project and Archive.

- **Data**, all through `core`: the project is `Store::get_project` (a scoped
  read, as `naru project show`), the parent picker's list
  `Store::list_projects_all` (archived included, as the web's
  `listProjects(true)`, so a current archived parent never drops out). Every
  write is what `naru project update` / `archive` call: `update_project` with a
  one-field `ProjectPatch` (`local_path`, `shared_notebook` or `parent_id`) and
  `archive_project`. The API handlers add only the agent-access gate on
  `local_path`, no side effect. One write at a time; its error shows under its
  section (`settings-error`, `<code>: <message>`). Each write reloads the shell
  (the nav shows names and the tree), which reloads the tab; another process's
  commit arrives as a `Changes` and does the same.
- **Folder browser** (`DirBrowser.tsx`): `core::files::list_dir` /
  `create_dir` (the functions behind `/api/fs/dirs`) on the background
  executor. Unlike the web (last folder, else `$HOME`) it opens at the
  project's own folder first, else the folder last confirmed here
  (`layout.json` `panels["settings-last-folder"]`, the app's own equivalent of
  the web's `mesa-last-folder` localStorage key; forgotten once it no longer
  lists), else `$HOME`. A listing or create that answers after the browser
  moved, closed or reopened is dropped; while a create is on its way the
  browser does not move. Up,
  a subfolder row, New folder (Enter or Create; a taken name is
  `conflict: already exists: <name>` as the API answers), Use this folder
  (saves it and remembers it) and Cancel. Paths are canonical
  (`/private/var/...`). Clear sets `local_path` to null.
- **Parent picker**: `— top level —` and every project but this one and those
  under it (`settings::eligible_parents`, `projectTree.ts`'s `descendantIds`
  ported and unit tested), the current one ` (selected)`.
- **Archive** archives and, if the tab is still open, opens the Dashboard (the project leaves the nav).
- **Not ported**: Unarchive and the archived badge. The native nav lists no
  archived projects, so the tab cannot be opened on one; it stays open (with
  Archive offered) only when another process archives the project while it is
  shown. `naru project unarchive` restores;
  and reporting the tab to the live context (`useLiveContext`).

| Id | Element |
| --- | --- |
| `settings` | The tab |
| `settings-folder` | The folder; label = the path or `no folder linked` |
| `settings-folder-choose`, `settings-folder-clear` | Choose folder…, Clear (only with a folder) |
| `settings-browser` | The folder browser |
| `settings-browser-path` | The folder it shows; label = the path |
| `settings-browser-up`, `settings-browser-new`, `settings-browser-use`, `settings-browser-cancel` | Its actions |
| `settings-dir-<n>` | The n-th subfolder (by name); label = its name |
| `settings-browser-name`, `settings-browser-create`, `settings-browser-close` | The new-folder field, Create, its Cancel |
| `settings-browser-error` | A failed listing or create |
| `settings-shared` | The shared notebook switch; label ends `: on` / `: off` |
| `settings-parent-top`, `settings-parent-<id>` | The parent options; ` (selected)` on the current |
| `settings-archive` | Archive project |
| `settings-error` | A failed write (under its section) or load |
| `project-tab-settings` | Its tab in the project tab row |

`tests/settings.rs` drives the browser (start at the folder, up, into, new
folder and its conflict, use, last folder remembered), Clear, the shared toggle,
the parent picker's exclusions and moves, another connection's edit and
archiving, each checked in the db.

## Settings (phase 8, task 2910)

`settings[/<tab>]` (`prefs/`, one file per tab; the web page is
`SettingsView.tsx` with `AppearanceSection`, `ThemeEditor`, `WakeWordsSection`
and `VoicePeopleSection`) is the global Settings screen. Tabs in the web's order
(`route::SETTINGS_TABS`): Hooks, Keyboard, Appearance, Voice, Memory, Pricing,
System; bare `settings` and an unknown segment (case ignored) are Hooks, as
`settingsTab.ts`. A tab opens through `Main::open` (saved like any screen); the
nav row is `nav-settings` on every tab. Gestures (the old Mac app's camera) has
no tab.

- **Data**: every config read and write is the `core::config` / `core::theme`
  function the matching `api.rs` handler calls, with the same keys
  (`config::settings` / `save_commands` with `library::prompts`, `watchers`,
  `keymap`, `pricing`, `live`, `speech`, `audio`, `listen`, `ambient`,
  `serve_settings` and their `save_*`; `theme::save_appearance`, `create_from`,
  `update`, `delete`, `delete_mark_skin`, `Store::create_mark_skin`). Memory is
  the live notebook through `Store::list_notebook` / `add_notebook_entry` /
  `replace_notebook_entry` / `delete_notebook_entry`; Reset CC index is
  `cc::reset_and_sync` (what `naru cc reset` runs); the people library is
  `audio::speaker_request` against the audio daemon, as every `/api/voice/*`
  handler does; the audio test is `config::resolve_audio_test_url` +
  `audio::check`; the System host strip is `system::snapshot`, polled every 3 s
  while the tab is open. Only serve's own state goes over HTTP: what serve is
  running with (`GET /api/config/serve`: effective values, flag pins, restart
  required; `prefs-serve-unavailable` and the stored values alone when serve is
  down) and Restart server (`POST /api/restart`, armed then confirmed).
- **Config is a file**, so another process's edit sends no `Changes`: a config
  section reloads when its tab opens and after each of its own saves; Memory
  also reloads on `Changes`. All config writes take one process-wide lock (the
  config layer is a read-modify-write of the whole file). One write at a time
  per section; a failure shows under it as `<code>: <message>`.
- **Drafts** live in the screen, not the render, so an unsaved edit survives a
  tab switch (the web keeps its sections mounted for the same reason); a reload
  re-seeds only a clean section. The web's draft modules (`settingsDraft.ts`,
  `watchersDraft.ts`, `keymap.ts`, `keymapDraft.ts`, `memoryDraft.ts`,
  `pricingDraft.ts`, `speechSpeed.ts`, `systemMeter.ts`, the vocabulary and
  wake-word rules) are ported and unit tested in their tab's file. Keymap saves
  only changed actions and a default drafted back as `null`; a blank hook is the
  default.
- **Guards**: on top of `guard.rs`'s startup check, `guard::check_config`
  refuses (debug build) a `NARU_CONFIG_FILE` in a real data location, and
  `guard::check_serve` refuses port 7777, on every config call and every serve
  call (headless tests skip the startup guard).
- **Theme editor** (task 2949): each colour box has a gpui-component colour
  picker beside it (`prefs-theme-pick-<key>`, synced both ways). A change that
  leaves all nine boxes complete colours is derived by core
  (`Theme::from_slots`, i.e. `theme::preview`) and applied to the window at
  once, contrast warnings included, with nothing written; a box mid-edit keeps
  the last preview. `prefs-theme-cancel` puts the boxes back to the stored theme
  and drops the preview; `prefs-theme-save` stores it (`theme::update`) and the
  window keeps it. Unlike the web, which stores each change 400 ms after it,
  nothing is stored before Save. The theme picker draws each theme as the web's
  `.theme-option` card (swatch above the name, Duplicate under it).
  `tests/prefs_appearance.rs` and `scripts/desktop-theme-editor-live.sh` check
  preview before Save, Cancel and Save.
- **Ported in task 2963** (each with its own live script,
  `scripts/desktop-prefs-<chords|tiers|mark|clips|voices>-live.sh`, and a
  headless test, `tests/prefs_<same>.rs`):
  - *Chord recorder* (`keyboard.rs`): `change` on an action records the next
    keystroke as its one chord (an app-wide keystroke interceptor, so ⌘K is
    recorded, not obeyed), Escape or `cancel` stops, leaving the tab or Reset
    all ends it; the text box stays.
  - *Context tiers* (`pricing.rs`): each row edits its tiers (its own, else
    the built-in's) with `add tier` / `remove tier`, the `pricingDraft.ts` tier
    rules; `reset to default` is the way to drop a configured row's tiers.
  - *Mark previews and export* (`mark.rs`, `appearance.rs`): the three
    built-in skins are drawn (the web's painters, one 2 s-per-state clock,
    repainted only while Appearance is open); a custom skin's Export writes its
    stored document through the native save panel.
  - *Clip recording and playback* (`people.rs`): `add clip` opens the
    recorder (9 s minimum, 12 s auto-stop, refused under 8 s or -40 dBFS),
    uploaded as a 16 kHz mono WAV through `audio::speaker_request`; `play`
    plays a kept clip. A debug build opens only BlackHole 2ch.
  - *Speech tools* (`voice_tools.rs`, `voice_audio.rs`): the voice test,
    add / export / import of a cloned voice and the design panel, calling
    `speech::start`, `add_voice`, `export_voice`, `design_info`, `design`;
    file inputs are a path box plus `choose…`; an export lands in
    `~/Downloads` (`NARU_DOWNLOADS_DIR` overrides), never overwriting; the
    drafted speed is not applied to the test or takes.
- **Not ported**: the Gestures tab (it needs naru-mac's camera engine); a
  custom mark skin's live preview (the web's sandboxed iframe; a tile stands
  in), easing between mark states; Test my wake word, rename, moving "me" and
  copying a pre-instance person; the engine status line; the header's Restart
  (it is in System) and the live-context report (`useLiveContext`).

| Id | Element |
| --- | --- |
| `settings-tab-<tab>` | The tab row; ` (selected)` on the open tab |
| `prefs-hooks`, `prefs-hook-<action>[-default\|-reset\|-error]`, `prefs-hook-prompts` | Hooks rows and the prompt placeholder list |
| `prefs-watchers`, `prefs-watchers-queue[-error]` | Watchers (queue concurrency) |
| `prefs-keys`, `prefs-key-<action>[-chords\|-record\|-reset\|-error]`, `prefs-keys-reset-all` | Keyboard |
| `prefs-appearance`, `prefs-theme-system`, `prefs-theme-<id>[-copy]`, `prefs-theme-delete`, `prefs-theme-name`, `prefs-theme-slot-<key>`, `prefs-theme-pick-<key>` (headless only; the picker has no AX id), `prefs-theme-save`, `prefs-theme-cancel`, `prefs-skin-<id>[-delete\|-export\|-preview]`, `prefs-skin-import`, `prefs-nav-mark` | Appearance |
| `prefs-live`, `prefs-speech`, `prefs-speech-test[-error]`, `prefs-clone-*`, `prefs-export-<voice>`, `prefs-export-*`, `prefs-import-*`, `prefs-design-*`, `prefs-audio`, `prefs-audio-test`, `prefs-listen` | Voice config forms; a field is `<form>-<field>`, a choice `<form>-<field>-choice-<value>` |
| `prefs-wake`, `prefs-wake-on`, `prefs-wake-<i>[-primary\|-remove]`, `prefs-wake-entry`, `prefs-wake-add` | Wake words |
| `prefs-people`, `prefs-people-name`, `prefs-people-owner`, `prefs-people-add`, `prefs-person-<id>[-delete]`, `prefs-clip-<id>-<clip>-delete\|-play`, `prefs-person-<id>-add-clip`, `prefs-rec-<start\|stop\|save\|redo\|cancel\|clock\|meter\|script\|take\|short\|silent\|problem>`, `prefs-guard` | People library and voice guard |
| `prefs-memory`, `prefs-memory-add-input`, `prefs-memory-add`, `prefs-memory-<id>[-edit\|-input\|-save\|-cancel\|-delete]`, `prefs-memory-meter` | Memory |
| `prefs-pricing`, `prefs-price-<prefix>-<field>`, `prefs-price-<prefix>-clear`, `prefs-price-<prefix>-tiers`, `prefs-price-<prefix>-tier<i>-<above\|field\|remove>`, `prefs-price-<prefix>-tier-add`, `prefs-price-add`, `prefs-price-new<n>-*`, `prefs-cc-reset`, `prefs-cc-confirm`, `prefs-cc-report` | Pricing and Reset CC index |
| `prefs-serve`, `prefs-serve-<id>[-pin]`, `prefs-serve-port`, `prefs-serve-hosts`, `prefs-serve-unavailable`, `prefs-sys-<id>`, `prefs-restart`, `prefs-restart-confirm` | System |
| `<section>-save`, `<section>-state`, `<section>-error`, `<section>-load-error` | Each section's Save, saved/unsaved, write error, load error |

`tests/prefs.rs` (alone in its binary: it sets `NARU_CONFIG_FILE`, `NARU_HOME`
and a loopback stub as both serve and naru-audio) checks tab routing, hooks /
watchers / keymap / pricing / live / speech / listen / wake-word / serve saves
landing in the config file, a validation error shown, memory and people
add/edit/delete, a theme change re-theming the shell, and a draft surviving a
tab switch.

## Library (phase 8, task 2911)

`library[/<tab>]` and `library/scripts/runs/<id>` (`library.rs` the frame and the
Claude Code tab, `scripts.rs` the Scripts tab and a run's pane; the web page is
`LibraryView.tsx` with `ScriptsView.tsx` and `ScriptRunPane.tsx`) is the Library
screen. Tabs as `libraryTab.ts` (`route::LIBRARY_TABS`): Claude Code (the bare
`library`), Scripts, Workflows; an unknown segment is the first tab, a segment
matches case-insensitively, `library/scripts/runs/<id>` is a run inside Scripts.
A tab opens through `Main::open` (saved like any screen); every route sits on
`nav-library`. The Workflows tab is the Workflows overview (see Workflows below).

### Claude Code tab

- **List** = `core::library::effective_items(store, None)` (what `GET /api/library`
  returns with no project: every stored row plus each built-in no fork shadows),
  grouped by kind in `LIBRARY_KINDS` order. A row: name, scope (+ the project's
  name), path, a prompt's `{prompt:<name>}`, and the badges `slash command`,
  `built-in`, `+N files`, `differs from built-in` (`builtinReview`'s condition) and
  `overrides built-in` (`foldOverrides`: a built-in a purely user-authored row
  shadows by name folds into that badge). The draft rules (`libraryDraft.ts`),
  the model choices (`libraryModel.ts`), the history entries (`libraryHistory.ts`,
  over `core::library::diff_lines`), the sync decisions (`librarySync.ts`) and
  `itemKey` / `foldOverrides` are ported in `library.rs` and unit tested.
- **Writes**, all `core`, on the data thread, the call the API handler makes:
  `+ new item` is `Store::create_library_item`; an edit of a stored row is
  `core::library::update_item` (name, body, `export_command`; a skill's sibling
  `files` are never sent, so they are left as they are); an edit of an unshadowed
  built-in **forks** it through `core::library::fork_builtin` (the lookup, the
  `find_library_fork` conflict, then `create_library_item` with `builtin_id`; moved
  out of the `fork_library_builtin` handler in `api.rs` into `core` for this
  screen, the handler calls it now); delete is `Store::delete_library_item`, armed
  then confirmed (`library-item-<k>-delete`, then `-delete-confirm` or
  `-delete-cancel`); an agent's model is `core::library::set_agent_model`, an
  unshadowed built-in forked first exactly as `changeModel` does; Restore is an
  ordinary body update through `update_item`. A failed write shows `<code>:
  <message>` under the form (`library-form-error`), the list's
  (`library-error`) or the sync pane's.
- **Reloads**: when the tab opens, after each write of its own (also a failed one)
  and on every `Changes`. A failed reload keeps the list shown. The form, the
  history panel and the sync pane are held by the screen, not the render, so a
  half-typed draft survives a reload and a switch of tab or screen; a row that
  vanished (deleted elsewhere) closes its form, history and armed delete.
- **Form** (kind, scope and project are buttons and fixed once an item exists; the
  name and body are inputs; a prompt offers the slash-command switch): the first
  error shows live in `library-draft-error`, Save does nothing unless there is none
  and the draft differs from the stored row. Create, fork or Save closes it.
- **History**: `Store::list_library_versions`, newest first, each with its source and
  `+added -removed` against the next-older body (none for the oldest, which reads
  `created`, nor for a truncated diff); a pick shows its diff (`-`/`+` marked plain
  lines) or full text, and Restore appends a version.
- **Sync**: a project picker (`user-scoped only`, or a project) and
  `core::library::sync_status`; each row that is not in sync shows its path, a status
  label, the three choices mesa / disk / skip (the default is the side that changed;
  a conflict and a new file on disk default to skip) and, when the row has one, its
  mesa-vs-disk diff (`-` only in mesa, `+` only on disk, 100 lines at most); Apply is
  `core::library::sync_apply` with every row's choice and shows each result
  (`applied`, `skipped`, `failed — …`), then scans again. The user scope's files are
  under `$HOME/.claude`, so **Sync Apply and the agent-model write go to
  `$HOME/.claude`, as the web page does, outside `guard.rs`'s coverage** (a debug
  build's guard covers the db, the naru home and serve's port, not `$HOME`); a dev
  session that clicks them touches the real Claude config.
- **Hooks** (task 2964, `library_hooks.rs`, the port of `LibraryHookSwitch`,
  `LibraryHookPanel` and `LibraryOrphanHooks` with `libraryHooks.ts` unit tested):
  after every list load each hook row's registration is read with
  `core::library::hook_registrations` (a row whose settings file cannot be read
  gets no badge) and the orphans with `core::library::orphan_hooks` for the user
  scope and each project with a `local_path` (read from the store in the same
  call, so a project made a moment ago counts). A hook row shows the badge
  (`not registered`, or `registered: Stop, PreToolUse (Bash)`, deduplicated in the
  server's event order) and, when its header declares `# naru-hook:` lines, the
  on/off switch (`register_hook` with no event registers what it declares,
  `unregister_hook` with none removes every registration). `hooks` opens the panel
  (on an unshadowed built-in it forks it first through `fork_builtin`, as the page
  does): where it registers, each registration with `disable` (`unregister_hook`
  narrowed to that event and matcher), and an event chip row plus a matcher input
  whose `enable` is refused until an event is chosen or while the matcher breaks
  `validate_matcher`'s rules (200 bytes, no newline). "Hooks outside
  .claude/hooks" lists the orphans (name, scope, path, `missing on disk`, each
  registration and command) with `adopt` (`core::library::adopt_hook`), disabled
  with the reason when the script is missing or the move would conflict. A
  user-scope hook writes `$HOME/.claude/settings.json`, like Sync Apply above.
- **Export / import** (task 2964, `library_bundle.rs`, `libraryBundle.ts` and
  `libraryImport.ts` unit tested): `export` is `core::library::export(store, None)`
  (user-scope rows, as the page's unscoped export) saved as pretty JSON through a
  save panel opened on `~/Downloads` with `mesa-library-<date>.json` suggested;
  `import` is an open panel, `parseBundle`'s checks (each failure a sentence in
  `library-bundle-error`), then `core::library::import_preview`, shown as the
  import pane: the summary, `keep all local` / `take all imported`, and per item its
  status, the status's sentence, for a conflict the keep local / take imported pick
  (keep local unless picked) and its local-vs-imported diff (`-` local, `+`
  imported); `import` is `core::library::import(store, bundle, "skip",
  resolutions)` and shows each result, then the list reloads.

### Scripts tab

- **List** = `Store::list_scripts(None)` (what the page passes) by name; a row: name,
  `● running` while a run of it is live, where it runs (`cwdFor`: the bound
  project's folder, else the workspace) and its declared arguments, the description
  and its last five runs (`Store::list_script_runs`) as chips labelled
  `HH:MM:SS · exit 0 · 0.8s` (`formatRunLabel`; clock in UTC, the stored stamps'
  own text, where the web shows local time). Create / edit / delete are
  `Store::create_script` / `update_script` (every field, as the page sends them) /
  `delete_script` (armed then confirmed); the form (`scriptDraft.ts` ported: name,
  description, project, body, an argument editor with name, kind
  text|number|bool|choice, label, default, choices and required, each argument's own
  error) and its first error in `scripts-draft-error`.
- **Run**: the run form is generated from the declared arguments (a text or number
  input, a bool switch, a choice's buttons; choosing the chosen one again is "not
  supplied"), validated live with the `valueError` rules and again with
  `core::scripts::validate_values` before anything is sent (`scripts-run-error`). A
  run is **owned by serve** (its `script_runs` registry pumps the process and
  buffers its output), so it goes over HTTP like live, off the main thread through
  `serve.rs` (with `guard::check_serve`): `POST /api/scripts/{id}/run/detach` with
  `{values}` returns the `ScriptRunRecord` and the app opens
  `library/scripts/runs/<id>`; the pane reads the record (`Store::get_script_run`,
  reloaded on every `Changes` and when the stream ends) and follows
  `GET /api/script-runs/{id}/stream` (NDJSON of `ScriptRunEvent`, replay then
  follow) on its own thread through `Serve::stream_lines`, line by line, until the
  body ends or the pane is left; Stop is `POST /api/script-runs/{id}/stop`. The pane
  shows the state word, the summary (`last run 14:03:22 · exit 0 · 0.8s`), the cwd
  the run used, the equivalent CLI call (`--set k=v`) and the log (stderr in the
  danger colour). A run id nothing knows (pruned, or typed) is `No run <id>.`. The
  form is keyed on the script, so what was typed survives starting a run, and a run
  reopened from a chip restores the form from that run's values
  (`draftFromRun`).
- **Serve down** is a clear line, `scripts-run-unavailable` (`unavailable: <url>:
  <why>`), for the start, the stream and (`scripts-run-stop-error`) the stop; the
  list, the authoring form and the stored runs keep working.
- **Not ticked**: a running run's elapsed clock is computed when the pane draws, not
  on a timer.

### Not ported

The skill sibling-file editor (`files` are left untouched), built-in review and
merge (only the badge), diff vs built-in, panel "open as panel" and revoke,
code-editor syntax highlighting (plain inputs), the live-context report
(`useLiveContext`), the log's copy / follow / wrap toggles and resizable split; in
the import pane, the change-dates line and the both-bodies view (the diff only).

| Id | Element |
| --- | --- |
| `library` | The screen (group) |
| `library-tab-<claude-code\|scripts\|workflows>` | The tab row; ` (selected)` on the open tab |
| `library-new`, `library-sync` | `+ new item`, `sync` (marked selected while the pane is open) |
| `library-error`, `library-empty` | A failed load or write outside the form; no items |
| `library-group-<kind>` | A kind's heading (`agent`, `skill`, `hook`, `prompt`, `claude-md`, `tool`, `panel`) |
| `library-item-<k>` | A row (group; label = the name); `<k>` is the id, or `builtin-<builtin id>` for an unshadowed built-in |
| `library-item-<k>-name`, `-meta`, `-placeholder` | Name; `Scope · project · path`; a prompt's `{prompt:<name>}` |
| `library-item-<k>-badge-<command\|builtin\|files\|differs\|overrides>` | The badges |
| `library-item-<k>-edit`, `-history`, `-delete`, `-delete-confirm`, `-delete-cancel` | Row actions (a built-in has no history or delete) |
| `library-item-<k>-model`, `library-item-<k>-model-<inherit\|opus\|sonnet\|haiku\|fable\|other>` | An agent's model button (`model: sonnet`) and its picker |
| `library-form`, `library-kind-<kind>`, `library-scope-<user\|project>`, `library-project-<id>` | The form and its buttons |
| `library-name`, `library-body`, `library-export` | Inputs and the slash-command switch |
| `library-save`, `library-cancel`, `library-draft-error`, `library-form-error` | Create / Fork / Save, Cancel, the draft's first error, a failed write |
| `library-history`, `library-version-<id>`, `library-history-tab-<diff\|full>`, `library-history-diff`, `library-history-body`, `library-history-restore`, `library-history-error` | History |
| `library-item-<k>-hook-switch`, `-hook-state`, `-hook-badge`, `-hooks`, `-hook-error` | A hook row's switch (label `Turn on <name>: off`), its `on · Stop` text, the registration badge, the panel button, a failed fork or switch |
| `library-hooks-panel`, `library-hook-where`, `library-hook-none`, `library-hook-reg-<n>`, `library-hook-reg-<n>-<matcher\|command\|disable>`, `library-hook-event-<Event>`, `library-hook-matcher`, `library-hook-enable`, `library-hook-invalid`, `library-hook-error` | The hooks panel (registrations numbered from 0) |
| `library-orphans`, `library-orphan-<n>`, `library-orphan-<n>-<name\|scope\|path\|missing\|adopt\|reason\|error>`, `library-orphan-<n>-reg-<i>[-command]` | Hooks outside .claude/hooks |
| `library-bundle-export`, `library-bundle-import`, `library-bundle-note`, `library-bundle-error` | `export`, `import`, where the export went, a failed export / read / preview |
| `library-import-pane`, `library-import-preview`, `library-import-keep-all`, `library-import-take-all`, `library-import-<n>-<name\|status\|error\|diff\|skip\|replace>`, `library-import-apply`, `library-import-close`, `library-import-error`, `library-import-summary`, `library-import-result-<n>` | The import pane (rows in bundle order from 0) |
| `library-sync-pane`, `library-sync-project-<none\|id>`, `library-sync-summary`, `library-sync-row-<n>`, `library-sync-<n>-<mesa\|disk\|skip>`, `library-sync-diff-<n>`, `library-sync-apply`, `library-sync-result-<n>`, `library-sync-error`, `library-sync-scan-error` | Sync (rows are the ones needing a decision, numbered from 0) |
| `scripts-new`, `scripts-empty`, `scripts-error` | `+ new script`, no scripts, a failed load or write |
| `scripts-item-<id>`, `-name`, `-meta`, `-description`, `-cwd`, `-running`, `-run`, `-edit`, `-delete`, `-delete-confirm`, `-delete-cancel` | A script's row |
| `scripts-run-chip-<run id>` | A past run (label = `HH:MM:SS · exit 0 · 0.8s`) |
| `scripts-form`, `scripts-name`, `scripts-description`, `scripts-body`, `scripts-project-<none\|id>`, `scripts-save`, `scripts-cancel`, `scripts-draft-error`, `scripts-form-error` | The authoring form |
| `scripts-arg-add`, `scripts-arg-<i>-<name\|label\|default\|choices\|required\|remove\|error>`, `scripts-arg-<i>-kind-<text\|number\|bool\|choice>` | The argument editor |
| `scripts-run` | The run page (group) |
| `scripts-run-back`, `scripts-run-name`, `scripts-run-start`, `scripts-run-stop` | Back, the script's name, RUN, Stop |
| `scripts-run-arg-<name>`, `scripts-run-arg-<name>-<choice>`, `scripts-run-arg-<name>-error` | A run-form field (input, switch or choice group), a choice, its error |
| `scripts-run-state`, `scripts-run-summary`, `scripts-run-cwd`, `scripts-run-command` | The run's state word, summary, cwd and command line |
| `scripts-run-line-<n>`, `scripts-run-output-empty` | The n-th log line (label = its text); no output yet |
| `scripts-run-error`, `scripts-run-unavailable`, `scripts-run-stream-error`, `scripts-run-stop-error`, `scripts-run-missing` | A refused start (validation), serve unreachable, the stream's `error` event, a failed stop, an unknown run |

`tests/library.rs` (alone in its binary: it sets `HOME`, `NARU_HOME` and a loopback
stub as `NARU_SERVE_URL`, the stub starting runs in the test db and streaming
their output) checks tab routing and a run's route, the list grouped by kind with
built-ins, create with each draft error and a duplicate's `conflict`, edit, the
fork of a built-in, delete (armed, cancelled, confirmed; a fork's delete bringing
the built-in back), an agent's model in the body and the file (and a built-in
forked by it), history and restore, a sync scan and apply against a temp
`.claude` (one mesa-new file written, one disk-new file adopted), script
create / edit / delete with arguments, the run form's refusals before anything is
sent, a run streaming its output with Stop and finish and its chip replaying it,
serve down, and a draft surviving a tab switch.

`scripts/desktop-library-live.sh` (macOS, loki, jq, curl; the running dev app and
dev serve :7771) makes an agent in the app and checks `naru library list` / `show`
(also an edit, and `naru library update --name` showing in the row), then a script
with an argument, runs it on dev serve and checks the streamed line, the
`finished` state and serve's own record. It deletes both on exit. Sync and an
agent's model are not driven (they write under the real `$HOME/.claude`). Not part
of `desktop-check.sh`.

## Workflows (phase 8, task 2912)

`workflows`, `workflows/<id>`, `projects/<id>/workflows` and
`projects/<id>/workflows/<wid>` (plus the Library's Workflows tab, `library/workflows`)
are the Workflows screens: `workflows.rs` the overview, a project's list and the
builder shell, `workflow_canvas.rs` the node canvas, `wf_model.rs` the pure rules
(ports of `workflowTypes.ts`, `workflowConfig.ts`, `workflowLayout.ts`). The web
pages are `WorkflowsOverview.tsx`, `WorkflowListView.tsx`, `WorkflowBuilderView.tsx`
and `WorkflowCanvas.tsx`; `workflowOverview.ts`, `workflowCreate.ts` and
`workflowRun.ts` are ported in `workflows.rs` and unit tested. A route is
`route::workflows_route` (`WorkflowsAt::Overview | List(project) | Builder`); the
project tab row has a Workflows tab (`project-tab-workflows`, also on the builder's
route), the global builder sits on `nav-workflows`.

- **Reads and writes**, all `core` on the data thread, the call the API handler
  makes (no handler had a side effect to move into core): `Store::list_workflows`
  (the overview: every workflow, archived projects' hidden; a project's list: that
  project's), `get_workflow_view`, `create_workflow`, `update_workflow` (the On
  switch), `duplicate_workflow` (a disabled copy, opened), `delete_workflow` (armed,
  then confirmed), `list_workflow_runs`, `list_workflow_log`. Add workflow (overview:
  a button opens a name form, Enter creates a project-less workflow and opens its
  builder, Escape cancels) and a project list's create form show a store error such
  as a duplicate name's `conflict: …` inline.
- **Running goes over HTTP, the one exception.** `core::memory_job::start_workflow_run`
  spawns `current_exe() __job workflow-run …`, which inside the app would launch a
  second window, and an in-process run would end with the window. So a run is
  started on serve like a script run: `POST /api/workflows/{id}/run` with
  `{"input", "detach": true}` (202 `{run_id, status}`) off the main thread through
  `serve.rs` and `guard::check_serve`; serve's detached job owns the run. Serve being
  down shows `unavailable: <url>: <why>` (`wf-run-unavailable`, or on a list row's
  summary as `could not run: unavailable: …`) and nothing else stops working.
- **Reloads**: on open, after each write and on every `Changes` (a run started by
  the CLI, a voice trigger or serve's job commits from another connection, so its
  steps arrive as they are written), plus a poller per visit that re-reads every 1 s
  while a run is going or this screen started one and every 5 s otherwise
  (`run_poll_ms`). A failed reload keeps what is shown. The loader holds only a
  `&Window`, so the read runs on the next turn of the app (inputs need a `&mut Window`).
- **Overview**: one table of every workflow (name button, `built-in` badge, project,
  an On switch, last run, last failure, next run; `workflowOverview.ts`'s labels, ages
  from the stored UTC stamps), a row opens the builder on its owning route.
  **Project list**: name, `built-in` and `disabled` tags, the first line of the
  description, `trigger · updated <age>` (`manual`, `time`, `voice · “phrase”`,
  `ambient · idea, wake`, `no trigger`), the run button's one-line summary (`running…`,
  then `succeeded · 3 ok`, from the run's row), turn on/off, duplicate, delete.
- **Builder shell**: back, name, description cut to a line, run input, `▶ Run`
  (`running…` while a run is going), turn on/off, duplicate (`Duplicate to customise`
  on a built-in), delete (hidden on a built-in); the run state word and summary; the
  tab row `Canvas | Last run | Recent runs | Log | History` (`(selected)`). **Last run**: the
  shown run (the live one, else the one opened from Recent runs, else the newest;
  the web shows none until one is picked) with each step's status (`failed ·
  handled` when the node has a wired failure exit), kind, duration, error and output.
  **Recent runs**: one button per run, a click opens it in Last run. **Log**: the
  workflow's lines (or every workflow's), filtered by a log name.
- **Canvas** (`workflow_canvas.rs`, state held by the builder so it survives a switch
  of tab and a reload): cards sit at `pan + node.x * zoom` in a 480 pt stage; edges
  are painted with `canvas()`/`PathBuilder` under them (exec thick, data thin in the
  pin's colour, the failure exit dashed red) with a pill at the midpoint that is the
  click target and carries the branch label. Cards, handles and pills are the geometry
  `wf_model::card_geometry` gives (exec in/out, labelled exits, failure exit, join
  input rows, typed data pins). A card's ring and `wf-node-<id>-status` word follow
  the shown run's step (ok green, failed red, `failed · handled` amber, running amber,
  skipped dimmed). Pan and zoom per workflow are in `layout.panels["wf-view"]`
  (`{tx, ty, scale}`, as `boardView.ts`).
  - **Mouse**, no modifier: a press on a card is a click until it moves 3 px (a click
    selects), then a drag that ends in ONE `update_workflow_node` of the rounded x/y; a
    press on a source handle starts a wire, released within 16 px of a target handle
    it goes through `wf_model::plan_wire` and is one `create_workflow_edge_kind`, or
    the model's refusal shows in `wf-canvas-error` with no store call (a store refusal,
    cycle or second trigger, shows there too); a press on the background pans (a click
    there deselects); the wheel zooms about the pointer (and does not scroll the page
    over the stage); `wf-zoom-in/out/fit`. A drag follows the pointer past the stage's
    edge only at its end: the position at the release is used.
  - **Palette** (left, scrolls on its own, `PALETTE_GROUPS`): a click is one
    `create_workflow_node` with `default_config` (first script / agent / other workflow
    filled in) at the web's free spot (80 px in from the corner, staggered by the node
    count) and selects it.
  - **Inspector** (right, on a selection): a node's title and the typed controls of its
    kind, in the web `NodeInspector`'s order and with its labels and hints. They are a
    data table, `wf_model::inspector_fields(kind)` (task 2965): per field the config key
    (a dotted path for a try / catch or retry node's `wrap.kind` / `wrap.config`), label,
    hint, a `Control` (text, raw, multi-line, whole number or decimal with its range,
    switch, buttons, check boxes, one-per-line list, `Name: value` / `name=value` lines,
    JSON, a picker over live data, a derived button row, a read-only note) and an
    optional condition on another key (trigger mode, schedule interval vs cron, a prompt's
    local model, a task's action, an output's target, an http method, an agent's result
    type, a git / file / memory / verify op or mode ...). A hidden field's key is dropped
    from the saved config, as the web's `buildConfig` does. Conditions read the working
    config, never unsaved text, so typing does not move a field. The pickers (script, agent
    from the library, workflow other than this one, body / result type from the workflow's
    types, with `<x> (missing)` for an unknown current value) read their lists when an
    inspector is built; picking a script adds a `name=` line for each of its declared
    arguments. A config key no spec names (`always` on a cli, an agent's `result_prompt`,
    `pins`, anything a newer server adds) keeps the old generic row (`config_fields`: text
    or number input, switch, JSON box; `choices` buttons), so nothing is uneditable. The
    first error is live (`wf-inspector-draft-error`): `wf_model::build_config` ports
    `buildConfig`'s cheap checks (the numbers' ranges and whole-number rule with the web's
    messages, `cronError`, `gitRefError`, required fields, decide options, switch cases,
    task action rules, http URL, notify route, delay `until`, map/filter predicates) and
    the server's refusal is shown otherwise. Save is one
    `update_workflow_node` of the title and the whole config (a refusal shows in
    `wf-inspector-error` and keeps the draft; the error line, Save and delete stay under
    the scrolling fields); an untouched draft is not an edit even where it normalises (a
    stale hidden key, `5.0`); a parallel's outputs and a join's
    inputs have `+ output` / `+ input` and `×` (one node update, `can_remove_output`);
    "wired by data" lists the data wires in (`data_inputs`); delete node and, for an
    edge, delete edge (no Delete key). The draft is held by the canvas: a clean one
    follows the node when it changes elsewhere, one with edits is kept, a node that
    vanished closes it.
  - **Zoom** from the buttons is saved to the layout at once; the wheel's saves
    once it has been still for 400 ms (a zoom at its limit saves nothing). A dropped
    card keeps its new place until a read shows it there, so a second drag or the
    run poll never snaps it back.
  - **Deviation, node defaults**: `wf_model::default_config` gives a `trycatch` /
    `retry` wrap `{"command": "cat"}` where `workflowConfig.ts` has `''`, and takes
    a `subworkflow`'s name from another workflow where the web has `''`: the store
    refuses the web's empty values (`cli config: "command" must be a non-empty
    string`, same for `workflow`), so a palette click would fail with them.
  - **Auto layout** is `wf_model::auto_layout`, then one update per node that moved.
  - **Read-only** (a built-in): the palette, drags that write, wires, Auto layout and
    the inspector's Save and delete do nothing (selection still opens the inspector).
- **History** (task 2965, `WorkflowHistory.tsx` / `workflowHistory.ts`): the builder's
  History view (the `⋯` menu's History item, task 2991; it replaces the tab row with
  `← graph`, `wf-history-back`, which returns to the tab it came from) lists every revision, newest first (`#<rev> <reason> · <author> · <age>`
  and `+a -r`, the lines added and removed against the previous one; none on the oldest
  or when the diff carries a truncation marker; `revision_entries`), read with
  `Store::list_workflow_revisions` on opening the tab and on every reload while the tab
  is open (`Changes` included; a failed reload keeps the revisions shown). The picked
  revision (the newest at first) shows its diff against the previous one, or against the
  one named in `compare with…` (a row of buttons, `previous` or `#<rev>`, standing in
  for the web's `<select>`); `-` is always the older of the two, `+` the newer, read
  from `core::workflow::snapshot_lines` through `core::library::diff_lines`, as the
  CLI's `workflow revision diff`. `diff` / `full` switch between the diff and the
  whole graph as text; the oldest reads `Initial revision` with its graph, two equal
  graphs `No differences.`. `restore` is `Store::restore_workflow_revision` (a new
  `restore of N` revision, nothing deleted) after a `confirm` / `cancel` step, disabled
  on the newest revision and on a built-in (`Builder::read_only`); it then shows `Restored
  #N as #M`, reloads the builder's graph (the canvas included), and a store failure
  shows inline. Picking another revision clears the compare, confirm, note and error.
  Authorship: the desktop's `Store` keeps core's default actor (`cli`), so a revision
  written from the native canvas reads `cli` as the author; left as is.
- **Header menu and inline edit** (task 2991, `WorkflowBuilderView.tsx`): right of Run a
  `⋯` button (`wf-menu`, "More workflow actions", tooltip "More actions") opens the web's
  `.workflow-menu-list`: turn on/off, History, duplicate, export and, except on a
  built-in, delete (armed in place: the web's message, `Delete` / `Cancel`). Choosing an
  item closes it; so do the button again, a click outside and Escape; closing disarms
  delete. The name and description (not a built-in's) are click-to-edit like
  `InlineEdit`: a line box (Enter saves) or a text area (Enter is a new line), each with
  save / cancel, Escape cancels, an emptied description saves null and an empty one reads
  `no description — click to add`; a failed save shows under the box. One edit is open
  at a time; another field's click waits until it is saved or cancelled.
- **Export** (`export` in the `⋯` menu): the platform's save panel
  (`cx.prompt_for_new_path`, opening in Downloads, suggested name
  `core::workflow::export_file_name`, the same slug the API's download uses:
  `<slug>.naru-workflow.json`), then `Store::export_workflow` written as pretty JSON.
  `Exported to <path>` shows in `wf-export-status`, a failure (a path that cannot be
  written) in `wf-export-error`; cancelling the panel does nothing.
- **Import** (`import…`, on the overview and the Library's Workflows tab, and on a
  project's list, which binds the workflow to that project): the platform's open panel
  (`cx.prompt_for_paths`, one file), then `Main::import_from`: the file is read and
  pre-checked (`parse_export_file`: JSON, an object, `format` is `naru-workflow`; the
  messages are the web's) and `Store::import_workflow` creates the disabled workflow,
  renamed on a name clash. The result panel (`importHeadline`, `open`, `dismiss`, the
  warnings, `No missing references.` or one line per reference this instance lacks,
  `missingLines`) stays until dismissed or the page changes; a failure shows inline in
  `wf-import-error`. The list reloads after an import.

### Not ported

The built-in update banner and
Install built-ins, the types card, the dock panel,
gate approvals, the palette's collapse memory and drag from it, the minimap,
a pinch gesture (the wheel zooms), the
card's own `+ output` / `+ input` rows (they are the inspector's), the pin context
menu and break/make shaping, the pins editor and
the webhook's copy-curl button (its endpoint is shown as text).

Ported in task 2991 (`WorkflowCanvas.tsx`): the inspector head (kind, `#id`, ⤢ Expand
editor, ✕ Close editor, which deselects) and the expanded editor, an overlay over the
canvas (fields and pins on the left, the node's long text in a big editor, Save / delete
node / collapse below; ⤡ Collapse editor or a backdrop click collapses; the draft is
kept across both); row editors with `×` and `+` for a script's values, a decide node's
options and a switch's cases (the read-only `default` row under them; built-ins show
neither button; saved in the same shape and checked by the same rules as before); and a
cli or script card's `output` pill in a shown run, opening the web's output card
(title, the step's status or `not run yet`, × Close output, the step log or its output
and error, following the tail unless scrolled up 24 px; one at a time).

The inspector's typed controls are all ported except the structures the web edits with a
widget of its own, which stay text: a try / catch or retry
node's wrapped config (a JSON object), and the generic rows above. Deviations from the
web: an http node's `headers` are one `Name: value`
per line, not name and value boxes (one holding a newline, or a key holding the separator, is shown and edited as a JSON object instead); a
`<select>` is a row of buttons; a one-line text keeps what the web trims or does not (the
branch value, a reply message, a memory query and a verify `expect` are kept as typed,
the rest trimmed); the schedule's "Cron" button starts from `* * * * *` and "Until" from
`12:00`, as the web's default text; a regular expression's own validity (a switch case's,
a filter's `regex:`) is the server's to refuse.

| Id | Element |
| --- | --- |
| `workflows` | The overview (group) |
| `workflows-add`, `workflows-add-input`, `-save`, `-cancel`, `-error` | Add workflow button, its name form, a store error |
| `workflows-empty`, `workflows-error` | No workflows; a failed load or write |
| `workflows-head-<name\|project\|enabled\|last-run\|last-failure\|next-run>` | The table's header cells |
| `workflows-row-<id>` (group; label = the name), `-name` (opens it), `-builtin`, `-project`, `-enabled` (a switch, `On: on\|off`), `-last-run`, `-last-failure`, `-next-run` | An overview row |
| `workflows-list` | A project's list (group) |
| `workflows-create-input`, `-save`, `-error` | The list's create form |
| `workflows-item-<id>` (group), `-name`, `-builtin`, `-disabled`, `-description`, `-trigger`, `-summary`, `-run`, `-toggle`, `-duplicate`, `-delete`, `-delete-confirm`, `-delete-cancel` | A project list row |
| `project-tab-workflows` | The project's Workflows tab |
| `wf-page` | The builder (group) |
| `wf-back`, `wf-name`, `wf-builtin`, `wf-disabled`, `wf-description` | Header |
| `wf-name-input`, `wf-name-save`, `wf-name-cancel`, `wf-description-input`, `wf-description-save`, `wf-description-cancel` | The inline edit of the name or description |
| `wf-run-input`, `wf-run`, `wf-menu` | Header controls |
| `wf-toggle`, `wf-history`, `wf-duplicate`, `wf-export`, `wf-delete`, `wf-delete-message`, `wf-delete-confirm`, `wf-delete-cancel` | The `⋯` menu's items |
| `wf-history-back` | `← graph`, over the History view |
| `wf-run-unavailable`, `wf-error`, `wf-missing` | A refused run start (serve down); a failed write or reload; no such workflow |
| `wf-run-state`, `wf-run-summary` | The shown run's status word and one-line summary |
| `wf-tab-<canvas\|last-run\|recent-runs\|log>` | The tab row; ` (selected)` on the open tab |
| `wf-steps-empty`, `wf-run-header`, `wf-run-input-echo`, `wf-step-<node id>` (group), `-status`, `-title`, `-duration`, `-error`, `-output` | Last run |
| `wf-runs-empty`, `wf-run-row-<run id>` | Recent runs |
| `wf-log-name`, `wf-log-every` (switch), `wf-log-error`, `wf-log-empty`, `wf-log-row-<id>` | Log |
| `wf-history-empty`, `wf-history-error` | History: no revisions; a failed read, or a failed restore (above the diff) |
| `wf-history-rev-<rev>` | A revision's button (`#<rev> <reason> · <author> · <age>  +a -r`; ` (selected)` on the shown one) |
| `wf-history-diff`, `wf-history-full` | The diff / full-graph switch (` (selected)` on the active one) |
| `wf-history-compare-previous`, `wf-history-compare-<rev>` | `compare with…`: the previous revision (default) or another one (` (selected)`) |
| `wf-history-versus`, `wf-history-initial`, `wf-history-unchanged` | `#N vs #M (- older, + newer)`; `Initial revision`; `No differences.` |
| `wf-history-body` | The diff (`-`, `+` or blank mark, a space, the line) or the full graph text; its label is the text |
| `wf-history-restore`, `wf-history-confirm`, `wf-history-cancel` | Restore, then its confirm step (`restoring…` while it runs) |
| `wf-history-note` | `Restored #N as #M` after a restore |
| `wf-export-status`, `wf-export-error` | `Exported to <path>`, a failed write |
| `wf-import` | `import…` (`importing…` while it runs), on the overview, the Library tab and a project's list |
| `wf-import-panel` (group), `-headline`, `-open`, `-dismiss`, `-warning-<n>`, `-none-missing`, `-missing-head`, `-missing-<n>` | The import result panel |
| `wf-import-error` | A failed import (unreadable file, not an export, the store's refusal) |
| `wf-canvas` | The canvas (group: toolbar, palette, stage, inspector) |
| `wf-stage` | The stage (a debug selector for the headless tests) |
| `wf-zoom-out`, `wf-zoom` (the percent), `wf-zoom-in`, `wf-zoom-fit`, `wf-auto-layout` | Toolbar |
| `wf-canvas-error` | A refused wire, drag or write |
| `wf-palette-group-<name>`, `wf-palette-<kind>` | Palette |
| `wf-node-<id>` (group; label `<title> · <kind>[ · <status>]`), `-title`, `-summary`, `-status` | A card (`-status` only when the shown run has a step for it: `ok`, `failed`, `failed · handled`, `skipped`, `running`) |
| `wf-node-<id>-handle-<handle id>` | Every handle: `flow-in`, `flow-out`, `failure`, an exit label (`true`, `false`, an option, `approved`…), `join-in:<label>`, `in:<pin>`, `out:<pin>` |
| `wf-edge-<id>` (label `<from> → <to> (<branch or kind>)`) | An edge's pill at its midpoint |
| `wf-inspector` (group), `-kind`, `-title` (input), `-draft-error`, `-error`, `-save`, `-delete` | Node inspector (the field rows scroll; the last three sit under them) |
| `wf-inspector-id`, `wf-inspector-expand`, `wf-inspector-close`, `wf-inspector-collapse` | The inspector head: `#id`, ⤢ Expand editor, ✕ Close editor, ⤡ Collapse editor (expanded) |
| `wf-inspector-backdrop`, `wf-inspector-dialog`, `-dialog-side`, `-pins`, `-pin-<in\|out>-<name>`, `-big-label`, `-collapse-foot` | The expanded editor |
| `wf-inspector-field-<values\|options\|cases>-<i>[-name\|-value\|-match\|-label]`, `-<i>-remove`, `-add` | The row editors (script values, decide options, switch cases) |
| `wf-node-output-<id>`, `wf-output` (group), `-status`, `-close`, `-log` | A cli/script card's `output` pill and its output card |
| `wf-inspector-field-<id>-row` (group; label = the field's label), `wf-inspector-field-<id>-hint` | A typed field: its row, and its hint (a note's text is its hint). `<id>` is the config key, except `model-name` (a local model's name), `repeat` and `wait` (a schedule's and a delay's mode), `wrap` / `wrap-config` (a try / catch or retry's wrapped kind and config) |
| `wf-inspector-field-<id>` (+ `-name`, the label), `-<value>` | The control of that field: the input or text area; for buttons one `wf-inspector-field-<id>-<value>` per value (`-none` for the blank one; ` (selected)` on the chosen); for check boxes one switch per value; a picker's unknown value is `-<value>` labelled `<value> (missing)`. A generic row (a key no spec names) uses the same `wf-inspector-field-<key>` ids and no `-row` or `-hint` |
| `wf-inspector-outputs`/`-inputs`, `-output-<label>`/`-input-<label>`, `-add-output`/`-add-input`, `-remove-output-<label>`/`-remove-input-<label>`, `-wired`, `-data-<i>` | Parallel / join labels; data wires |
| `wf-inspector-edge`, `wf-inspector-edge-delete` | Edge inspector |

`tests/workflows.rs` (alone in its binary: `NARU_HOME` and a loopback stub as
`NARU_SERVE_URL`, the stub creating the run in the test db as serve's job does)
checks the routes and the overview with its On switch reaching the store, the Library
tab, Add workflow (blank, Escape, a duplicate's `conflict`, Enter), a project's list
(delete armed, cancelled, confirmed; create; a row's run through the stub; serve
down), the builder's run through the stub with its steps, Recent runs and Log, a run
started elsewhere appearing, an unknown workflow; and the canvas with the test
platform's mouse: a palette click adds a node, a card drag writes exactly the new
x/y, handle-to-handle drags make an exec edge and a branch's `true` edge, a second
wire from a taken output is refused with the model's message, a store refusal
(`cycle`) is shown, a data-pin wire makes a data edge, the inspector saves a title and
config, a bad number saves nothing, a choice button, delete edge and node, Auto
layout writes only what moved, step status on cards (`failed · handled` included), a
built-in is read-only, a selection, a draft and the zoom survive a tab switch and an
outside change, a node deleted elsewhere closes its inspector, parallel outputs
add/remove, the zoom buttons and a background pan.

`scripts/desktop-workflows-live.sh` (macOS, loki, jq, curl; the running dev app, a
window at least 900 pt tall, and dev serve :7771) adds a workflow in the app, adds a
trigger, a cli and an output node from the palette, sets the cli's command in the
inspector, lays out and drags a card, wires the nodes with handle drags, presses Run
(dev serve runs it: the app reads `succeeded`, the cli card `ok`, `naru workflow
run-show` has `hello-2912`), shows a CLI-made title on the card, flips the overview's
On switch, lists a project workflow in the project tab and deletes the workflow, and
checks each in `naru workflow show` / `list`. It deletes what it made on exit. Not
part of `desktop-check.sh`.

## Phase 9 scaffold (task 2918)

Task 2918 wired the three phase-9 screens once so their tasks work in
disjoint files: the project tab row is the web's `PANE_TABS` order
(`dashboard`, board, `workflows`, `git`, `files`, `artifacts`, `terminal`,
`settings`), the global nav has `terminal` right after `inbox` as the web's
sidebar does, and each screen is a module dir (`files/`, `git_view/`,
`terminal/`) with a state struct `Main` holds, a `sync_*` route hook `open`
and `reload` call, and a `render` in the screen chain. Each still draws only
a placeholder tagged `files-screen`, `git-screen` or `terminal-screen`.
`Cargo.toml` adds gpui-component's tree-sitter grammars (the languages
`frontend/src/editorLanguage.ts` maps that gpui-component ships),
`alacritty_terminal` and `portable-pty` (naru's 0.9); naru's own
`cargo tree -p naru -e normal,build --target all` is unchanged.

`tests/shell.rs` checks the tab order, that each tab opens its screen and no
other, and the global Terminal. `scripts/desktop-phase9-scaffold-live.sh`
(macOS, loki, jq; the running dev app) checks the same on the real window:
the tab row's order (top to bottom, then left to right: the row wraps on a narrow window), each tab reading `(selected)` with its
screen, and `nav-terminal` between `nav-inbox` and `nav-kb` revealing the
docked `terminal-panel` beside the open screen. It deletes its project on exit. Not part of
`desktop-check.sh`.

## Files (phase 9)

`projects/<id>/files` (`files/mod.rs`, pure rules in `files/tree.rs`; the web tab
is `FilesView.tsx`) is the project's folder (`local_path`) as a tree on the left
and the open file on the right, in the code editor when it is editable
(`files/editor.rs`, task 2920) with find and replace (`files/find.rs`, task
2921), open files as tabs over one level of split (`files/tabs.rs`,
`files/panes.rs`, task 2922), the tree's file operations (`files/tree_ops.rs`,
task 2923), the disk followed live (`files/watch.rs`, task 2925), a Cmd-P
quick open (`files/quick_open.rs`) and a Cmd-Shift-F project search
(`files/search.rs`, task 2924), and previews (`files/preview.rs`, task 2926).

- **Reads** are the core functions behind the web's routes, run on the
  background executor (never the UI thread; the project's `local_path` comes
  through `Data::call(get_project)`): `core::files::tree_level(root, rel)`, one
  level per expand (excluded directories left out, directories first, the
  per-directory cap), and `core::files::read_file(root, rel)` for a file. Not
  `list_dir`, the directories-only folder picker. The tab reads again on every
  open, on every change from another process and on every change on disk the
  watch hears (the root, each expanded directory and every open file).
- **State** is per project in `Main`'s `Files` (`projects: HashMap<project id,
  ProjectFiles>`): the loaded levels, the expanded directories, the open file
  and its text, so all of it survives a tab switch and a trip to another
  project (not a relaunch). A project whose `local_path` changes starts over.
  The tree's width is one setting for every project (`filesTreeWidth.ts`
  ported: default 304, floor 160, a stored value below the floor is the
  default), dragged on `files-tree-resize` (a double press resets it and forgets
  the stored value) and kept in `Layout::panels["files-tree-width"]`; the width,
  stored or dragged, is clamped at render to the Files screen's own painted width
  less 320 points for the view (the sidebar is not counted). The collapse toggle is not ported.
- **Words** are the web's: `This folder is empty.`, `This folder is larger than
  what's shown here.` under a capped directory (`... here — the tree was capped.`
  above the tree for the root), `Loading…`, `Failed to load.`, `Select a file to
  see its content.`, `Binary file — cannot display.`, `tooLargeNotice` (`fileLimit.ts`'s
  `limitLabel`/`tooLargeNotice`, ported and unit tested) for a truncated file,
  `NOT_UTF8_NOTICE`, and the two placeholders (no linked folder, naming `mesa
  project resolve`/`update`; the folder no longer exists or is not readable).
- **The read-only view** (a binary, too-large or not-UTF-8 file) is a virtualised list of fixed-height monospace lines (a tab
  is four spaces, no wrapping or horizontal scroll). `file-view`'s label is the
  first 2000 characters of the text, which is what loki reads.
- **The editor** (`files/editor.rs`) is gpui-component's `EditorState` (its
  code-editor kind) for a file read whole, UTF-8 and not binary (what
  `core::files::write_file` accepts back). Its text is the file with CRLF/CR
  made LF (`normalizeNewlines`), so a CRLF file opens clean and saves as LF, as
  on the web. Highlighting is gpui-component's tree-sitter grammar picked from
  the language tag by `editor_language` (`editorLanguage.ts`'s table; off past
  `HIGHLIGHT_MAX_CHARS`, 2 MiB); line numbers on. **Cmd-S** (or `file-save`)
  writes through `core::files::write_file` on the background executor; what was
  sent becomes the baseline, so the file reads clean unless more was typed
  meanwhile; a refusal is shown in `file-save-error` and the draft stays.
  **Dirty** is the text differing from the baseline (`fileDirty.ts`): `file-dirty`
  shows `● unsaved changes` and `file-view-path`'s label gains ` — unsaved
  changes`. Closing a dirty file's last tab raises the guard (`a.rs has
  unsaved changes.`, `discard and close` / `keep editing`; opening another file
  just opens a tab); the draft survives a tab switch or a trip to another project (not a relaunch), and a refresh never
  reloads it. The **status bar** is the caret as `line:col` (1-based; a click or
  **Ctrl-G** opens the go-to-line prompt, `line` or `line:column` clamped into
  the file as `goToLine.ts` does, Enter jumps, Escape closes), the line count
  (`editorStatus.ts`'s `lineCount`), the language tag or `plain text`, and the
  wrap toggle (`Wrap: on/off`, one setting for every project in
  `Layout::panels["files-word-wrap"]`, only an exact `true` is on, as
  `wordWrap.ts`). `file-view`'s label is the editor's first 2000 characters.
- **Find and replace** (`files/find.rs`, `fileFind.ts` ported in UTF-8 byte
  offsets, unit tested) is a bar over the editor: **Cmd-F** opens it (query
  focused and selected; again on an open bar refocuses), **Cmd-Alt-F** (the
  web's binding) opens it with the replace row. Match case, whole word (a
  boundary only on a side that is a word character) and regex (Rust `regex`,
  per-line `^`/`$`, Unicode-aware `\w`/`\b` and case folding, no lookaround or
  backreferences, which read as invalid; an invalid pattern reads `Invalid
  regex`, empty matches skipped) toggles; the count is `matchLabel`'s `N of M` / `No results`, `+`
  past `MAX_FIND_MATCHES` (2000). A search lands on the first match at or
  after the caret, wrapping; Enter / Shift-Enter (or ↑ ↓) step, wrapping, and
  the anchor follows the step. Every match is filled and the current one
  framed (gpui-component range decorations) and selected in the editor.
  Replace swaps the current match and lands on the next match after what was
  put in; Replace all swaps every match (not held to the cap) as one undo step
  and says `Replaced N`; in regex mode `$1`, `$&`, `$$` expand. Edits only touch
  the draft: Cmd-S saves. Escape (or ×) closes the bar, keeping its query and
  toggles, and hands the caret back to the code. gpui-component's own search
  panel is off (`searchable(false)`: no whole-word or regex, counts `1/3`); its
  Cmd-Shift-F `Replace` is left unbound here for project search (9F6).
- **Tabs and split** (task 2922; `files/tabs.rs` is `fileTabs.ts` and
  `openFiles.ts`' storage rules ported one for one and unit tested, `files/panes.rs`
  the host). A tree click opens the file as a tab in the focused pane (already
  open there: it is activated; open only in the other pane: that pane is focused);
  **Cmd- or Alt-click** opens it beside (`open_file_beside`: a new right pane
  holding just that file, or the other pane of a split), and `files-split` copies
  the active tab into a right pane (`files-unsplit` folds back onto the focused
  pane). Each pane has a tab strip (file name, a `●` while dirty, a close ×);
  clicking in a pane focuses it, **Cmd-W** closes the focused pane's active tab,
  **Ctrl-Tab** / **Ctrl-Shift-Tab** step it (wrapping). Right-click a tab for
  *Close*, *Close others*, *Close to the right*, *Close all* (an item with
  nothing to close is disabled). A close, Close all/others/right or Unsplit that
  would drop a dirty file's last tab raises the guard for the first such file
  (the dirty tabs of a bulk close stay open meanwhile); *discard and close*
  gives that draft up and runs the action again, so it may ask about the next. Drag a tab to reorder it, onto the other
  strip to move it (`move_tab`), or, unsplit, onto the content area's right edge to
  split with it. The divider (`files-split-resize`) drags the ratio (clamped
  0.15 to 0.85, a double press resets it). There is one document per open path
  (its read, its editor and draft, its scroll), dropped with the path's last
  tab; a refresh reads every one again, an editor keeping its draft. One gpui
  `Editor` renders a given editor, so the **focused pane** holds the editor and
  the other pane a read-only mirror of the file's current text (focusing that
  pane moves the editor there); a mirror's ids are suffixed `-alt`
  (`file-view-alt`, `file-view-path-alt`, ...). Each project's tabs, split and
  ratio are kept machine-locally in `Layout::panels["files-open-files"]` (a
  project-id to state map, sanitised on read as `openFiles.ts` does, an empty
  state deleting its entry) and restored when the project's Files state is
  first made. Not the web's: the split (button, drop edge, Cmd-click) is offered
  whenever each pane would have at least 180 points (the web's gate is its
  narrow tier); a restored split the screen has no room for is folded after the
  first paint, in memory only.
- **Quick open** (Cmd-P, task 2924): `quickOpen.ts` ported (`match_tier`,
  `rank_paths`, `empty_query_paths`, `record_recent`; at most 100 rows) over
  `core::files::list_file_names` (the `files/names` route's function), listed
  off the UI thread each time the box opens, the last listing kept meanwhile.
  An empty query lists the recent files first, then other open tabs, then the
  walk; the recent list (20 per project) is kept in
  `Layout::panels["files-recent-files"]` (project id to paths) and moves on
  every change of the focused pane's active file. Up / Down, Enter (Cmd-Enter
  or Cmd-click opens beside), Escape; Cmd-P again selects the query. A pick
  whose file is gone is a note in the box and drops out of the list. The tree
  head's `⇢` (*Go to file*, task 2996) opens the same box.
- **Project search** (Cmd-Shift-F, task 2924): the panel takes the tree's
  column (the tree is back on close; closing keeps the query and the
  results). `core::files::search_files` with the web's two toggles (match
  case, whole word) runs off the UI thread on Enter or a toggle, never per
  keystroke; a stale answer is dropped. The summary is `fileSearch.ts`'s
  (`N results in M files`, `+` when capped, `No results`, `Press Enter to
  search`, `Searching…`); a snippet's matches are re-found with the find bar's
  scan for the highlight. A file heading or a hit opens the file as a tree row
  does and puts the caret on the hit's line (a read-only file scrolls there).
  Like Cmd-W, both keys dispatch from the Files screen's focus (a file open
  or the screen focused), not from anywhere on the page as on the web. The
  tree head's `⌕` (*Search in project files*, task 2996) opens the panel and,
  pressed again (it is highlighted while the panel is up), closes it, as the
  web's toggle; both head buttons carry the web's titles as tooltips.
- **Tree operations** (task 2923; `files/tree_ops.rs` ports `newFile.ts`,
  `treeMove.ts` and `fileUpload.ts`' rules, unit tested). The writes are the
  core functions the web's routes call, on the background executor, with
  tree-relative paths only (core resolves them inside the folder):
  `create_file` / `create_tree_dir` (header `+` / `⊞` for the root, a folder
  row's menu for that folder), `rename_path`, `move_path`, `delete_path` and
  `upload_file`. Right-click a row for *New file* and *New folder* (folders),
  *Rename*, *Move to…*, *Delete*; right-click the tree's empty area for the
  root's two. One inline row at a time, as the web: the naming row first under
  its folder (expanded for it), the rename input in place of the name with the
  basename selected, the *Move to…* input prefilled with the entry's folder
  (blank or `/` is the root), and the delete prompt (`Delete a.txt?`, `Delete
  sub and everything in it?`, *delete* / *cancel*). Enter submits; Escape or
  leaving the field cancels. A bad name, a taken one (`already exists: a.txt`)
  or any core refusal shows in the row's message line, and the row stays.
  **F2** renames and **Cmd-Backspace** asks to delete the open file (the
  editor keeps its own Cmd-Backspace). Drag a row onto a folder row to move it
  there, onto a file row for that file's folder, or onto the tree's empty area
  for the root (its own folder is a no-op, a folder into itself refused). After
  a write the touched levels are read again; a renamed or moved folder's
  expanded subfolders follow it, tabs are re-pointed (`rename_subtree`) or
  closed (`close_subtree`), a new file opens, and a move expands the folders
  down to where it landed. Files dragged in from Finder upload into the folder
  under the pointer (`uploadTargetDir`), one at a time; *Upload* (`↑`) picks
  files for the root. A folder is refused (`Folders cannot be dropped yet.`),
  a taken name is left as it is (`already exists and was not replaced.`), the
  summary (`Uploaded N files.`) shows above the tree and a single uploaded file
  opens. Not the web's: renaming or moving an entry with an unsaved file under
  it is refused (`Save or discard the unsaved changes first.`), where the web
  re-keys the draft; an upload onto a taken name does not offer Replace.
- **Not ported** (tree): dragging a file out to Finder (`fileDragOut.ts`; GPUI
  has no drag source for the OS), the per-row Download, and the upload
  Replace question. The web has no row `…` menu: its rows carry hover buttons
  (`+` / `⊞` on a folder, `↓` on a file, `✎` `↪` `⨯`), and the desktop keeps
  the same actions (all but Download) in the right-click row menu instead
  (task 2996).
- **Following the disk** (`files/watch.rs`, task 2925; the web's
  `filesWatch.ts` and "Changed on disk"). While a project's Files tab is open
  its folder is watched through `core::files_watch::WatchRegistry` directly (no
  HTTP; the hub's debounce runs on a one-worker tokio runtime the app makes on
  the first watch). Each debounced burst reads the tab again, every loaded
  level rather than only the burst's `dirs` (the web's `dirs: null` case). One
  watch at a time: leaving the tab or opening another project drops it, and
  with the last subscriber core stops the OS watcher. A read of an open file
  meets its editor through `disk_change` (`fileDirty.ts`'s `diskChange`): the
  disk still at the baseline is nothing; a clean editor (or one already saying
  what the disk does) takes the disk's text, the caret kept; unsaved edits stay
  and `file-disk-conflict` asks (`notes.txt changed on disk.`, **Reload (discard
  my edits)** / **Keep mine**; neither takes the focus). Keep mine makes the
  disk's text the baseline, so the next save overwrites it; typing back to the
  baseline or the disk's text takes the disk; the disk going back to the
  baseline takes the bar down. Save is refused under the bar (`This file
  changed on disk. Choose "Reload" or "Keep mine" first.`), and a save reads
  the disk first: a change not heard yet raises the bar instead of being
  overwritten (a check, not a lock). A read that set out before a save
  completed, or during one, is not reconciled. Not the web's: no 3 s poll of
  the open file behind the watch, no re-read on window focus.
- **Not ported** (editor): a guard on quitting the app with unsaved edits (the
  web's `beforeunload`); highlighting for the tags gpui-component ships no
  grammar for (xml, scss, less, objective-c, dart, perl, r, haskell,
  dockerfile, ini, powershell, groovy), which edit as plain text; the web's
  revert-file and download buttons.
- **Previews** (task 2926, `files/preview.rs`): a file of a rendered type opens
  as its preview, decided by what the file is (`kind_of`, the web's body order),
  never by what its text parses to. An editable one has `file-preview-toggle`
  (Source / Preview, per path, kept with the open file) over it; Source shows
  the editor. The previews show the editor's draft, cached by the read and the
  editor's edit counter. The rules are ports, unit-tested against the web's
  cases: `frontmatter.ts`, `markdownAssets.ts`, `fileImage.ts`, `imageZoom.ts`
  (not its pinch or keys), `fileCsv.ts`, `fileHtml.ts`, `fileMedia.ts`, and
  `fileLimit.ts`'s `previewsAt`.
  - Markdown (up to `PREVIEW_MAX_CHARS`) is gpui-component's `TextView`. A
    leading frontmatter block shows above it as text. A relative image resolves
    beside the file and goes through `core::files::safe_path`; a remote, inline
    or escaping source loads nothing.
  - An image (svg too) is read by `core::files::read_file_download` and
    decoded by `gpui::Image::to_image_data`, both on the background executor,
    again on every new read; the old picture stays up until the new one
    lands. Each pane of a split has its own stage, and the zoom is per file. The view fits by default, never above 100%. It has a
    toolbar (−, the percent, +, Fit, 100%, and the pixel size),
    Cmd/Ctrl-wheel zoom about the pointer, wheel and drag to pan, and
    double-click to switch between fit and 100%. Bytes that do not decode
    show `Binary file — cannot display.`
  - A csv / tsv (`delimiterFor` on the language tag) is a table of the
    header and the first 1000 rows, with the web's note when it is short. A
    file with no table in it falls back to the text view.
  - An `.html` / `.htm` document shows in a second wry web view. Its factory
    is `whiteboard::confined_factory`, set by `main.rs`, and it is never made
    headless. `Surface::load_html` gives it a wrapper page holding the file in
    an `<iframe sandbox="" srcdoc>`: the web's empty sandbox, so no scripts
    and an opaque origin. A CSP of `default-src 'none'` (inline styles and
    `data:` images only) means nothing is fetched, and navigation is confined
    to `about:blank` / `about:srcdoc`, so a link goes nowhere. There is one
    view per window: the focused pane's html preview gets it, else the other
    pane's, and the other pane says so. It is hidden off the tab, with no html
    preview, and while the switcher or the tab menu is open.
  - **Not ported**: audio and video. GPUI has no player, so `file-media` says
    to open the file in the web UI. Image zoom by keys (`+ - 0 1`) and pinch
    are also not ported. An svg is rasterised at its own size, so zooming
    past 100% is soft. An svg's Preview shows the file as last read, not
    an unsaved draft. A markdown image source is resolved through
    `safe_path` once per read, on the UI thread: one canonicalize per image,
    memoised.

| Id | Element |
| --- | --- |
| `files-screen` | The tab (also the wrapper of `files-loading` and `files-empty`, the loading line and the placeholders / a failed project read) |
| `files-tree` | The tree column; `files-tree-truncated` is the root's cap note |
| `file-row-<path>` | A tree row, dir or file, `<path>` relative to the root; label = the name, ` (selected)` on the open file |
| `files-tree-note-<dir>` | A muted line under a directory (empty, loading, failed, capped) |
| `files-tree-resize` | The drag handle |
| `file-preview-toggle` | Source / Preview over an editable rendered file |
| `file-markdown` | The markdown preview; label = the body's start (frontmatter left out); `file-frontmatter` the block above |
| `file-image` | The image stage; label = `<path> <w> × <h> at <n>%`; `file-image-zoom` (the percent), `file-image-zoom-in`, `file-image-zoom-out`, `file-image-fit`, `file-image-actual`; `file-image-failed` |
| `file-csv` | The table; label = `<path>: <n> columns, <n> rows`; `file-csv-note` |
| `file-web` | The html preview's web view box; label = the path |
| `file-media` | The not-ported notice for audio / video |
| `files-pane-left`, `files-pane-right` | The panes (the right only while split); `files-strip-left` / `files-strip-right` their tab strips |
| `file-tab-<path>`, `file-tab-right-<path>` | A tab in the left / right strip; label = the path; `file-tab-close-<path>` / `file-tab-close-right-<path>` its close × |
| `files-split`, `files-unsplit`, `files-split-resize`, `files-split-drop` | The split button (`files-unsplit` while split), the divider, the right-edge drop zone (only during a tab drag) |
| `file-tab-menu` | The tab menu: `file-tab-menu-close`, `-others`, `-right`, `-all`; `file-tab-menu-backdrop` dismisses it |
| `files-tree-new-file`, `files-tree-new-folder`, `files-tree-upload` | The tree header's New file, New folder (root) and Upload; `files-tree-upload-note` the upload summary |
| `files-tree-search`, `files-tree-quick-open` | The tree header's `⌕` Search in project files (toggles the panel) and `⇢` Go to file (the Cmd-P box) |
| `files-tree-menu` | The row menu: `files-tree-menu-new-file`, `-new-folder` (folders and the empty area), `-rename`, `-move`, `-delete`; `files-tree-menu-backdrop` dismisses it |
| `files-tree-new-input`, `files-tree-rename-input`, `files-tree-move-input` | The open inline row's field |
| `files-tree-confirm` | The delete prompt (label = its question): `files-tree-confirm-delete`, `files-tree-confirm-cancel` |
| `files-tree-error` | The open row's message, or the tree's top line with none open |
| `file-view-empty` | `Select a file to see its content.` |
| `file-view-path` | The open file's path |
| `file-view-notice` | The binary / too large / not UTF-8 line, or a failed read |
| `file-view` | The text (group); label = its first 2000 characters |
| `file-dirty` | The dirty marker (only while dirty) |
| `file-save` | Save (`Saving…` while writing); `file-save-error` is a refused save |
| `file-guard` | `<name> has unsaved changes.`; `file-guard-discard`, `file-guard-keep` answer it |
| `file-disk-conflict` | The changed-on-disk bar (while up): `file-disk-message` (`<name> changed on disk.`), `file-disk-reload`, `file-disk-keep` |
| `file-status` | The editor's status bar: `file-status-caret` (`line:col`), `file-status-lines`, `file-status-language`, `file-wrap` |
| `file-goto` | The go-to-line prompt (while open) |
| `files-quick-open` | The Cmd-P box (while open): `files-quick-open-input`; `quick-open-row-<i>` a result, label = its path, ` (selected)` on the highlighted one; `files-quick-open-empty`, `files-quick-open-note` (listing capped), `files-quick-open-error` (a pick that is gone); `files-quick-open-backdrop` dismisses it |
| `files-search` | The search panel (while open): `files-search-input`, `files-search-case`, `files-search-word`, `files-search-close`, `files-search-summary`, `files-search-error`; `file-search-file-<path>` a file heading (label `<path> (N)`), `file-search-hit-<path>-<i>` its `i`th hit (label `<line>: <snippet>`) |
| `file-find` | The find bar (while open): `file-find-count` (`1 of 3`), `file-find-case`, `file-find-word`, `file-find-regex`, `file-find-prev`, `file-find-next`, `file-find-replace-toggle`, `file-find-close`; the replace row's `file-find-note` (`Replaced N`), `file-replace-one`, `file-replace-all` |

`tests/files.rs` checks, on a temp folder, the root rows equal `tree_level`
(excluded directories absent), an expand and a fold, a click showing the text,
the binary, too-large and not-UTF-8 notices, the open file and the expanded
directory surviving a tab switch, the two placeholders, the width drag and its
stored value, and the width, limit, line and row rules.
`tests/files_editor.rs` checks typing marks dirty, Cmd-S writes the file and
clears it, typing back to the disk reads clean, Ctrl-G and the caret click jump
(clamped) and Escape closes, the guard's keep and discard, a draft surviving a
tab switch, a CRLF file opening clean, the stored wrap, a binary file staying
out of the editor, and the ported language, wrap, status and go-to-line rules.
`scripts/desktop-files-editor-live.sh` (macOS, loki, jq; the running dev app)
opens a fixture `.rs` in a throwaway project, types a marker line, sees
`file-dirty`, presses Cmd-S, finds the marker on disk within 2 s with the marker
cleared, and Ctrl-G 3 puts `file-status-caret` at `3:1`.
`tests/files_tabs.rs` has one test per case of `fileTabs.test.ts` (59) and
`openFiles.test.ts` (13) over the ported rules, then headless checks: three
files make three tabs and a close leaves two (and the layout file holds them),
Cmd-click opens beside in a right pane, the split button, the tabs and split
surviving a trip to the Board tab, a restore from a seeded layout, Cmd-W and
Ctrl-Tab, and the tab menu's Close others with a disabled item.
`scripts/desktop-files-tabs-live.sh` (macOS, loki, jq; the running dev app)
opens three files (three `file-tab-*`), closes one (two), splits
(`files-pane-right` holds the file) and checks the tabs survive a tab switch;
loki cannot Cmd-click, so open-beside is the headless test's.
`tests/files_find.rs` checks Cmd-F's count, the toggles, Enter / Shift-Enter
stepping and wrapping, regex and an invalid pattern, Escape, Replace then
Replace all and Cmd-S writing the file, and the ported `fileFind.ts` rules.
`scripts/desktop-files-find-live.sh` (macOS, loki, jq; the running dev app)
opens a fixture with 3 `ZEBRA` in a throwaway project: Cmd-F `ZEBRA` reads
`1 of 3`, Return `2 of 3`, Cmd-Alt-F `OKAPI` Replace all reads `Replaced 3`,
and Cmd-S leaves 0 `ZEBRA` and 3 `OKAPI` on disk.
`tests/files_search.rs` ports `quickOpen.test.ts`'s matchTier, rankPaths,
recordRecent, emptyQueryPaths and storage cases and `fileSearch.test.ts`'s
query, summary and snippet cases, then headless: Cmd-P lists the recent file
first, `zeb` ranks `zebra.txt` first, Down + Enter opens the pick and Escape
closes; Cmd-Shift-F finds the two fixture hits, a hit opens `sub/b.md` with the
caret at `3:1`, match case narrows to `No results`, and Escape brings the tree
back; the head's `⇢` opens the box and `⌕` opens then closes the panel.
`scripts/desktop-files-search-live.sh` (macOS, loki, jq; the running dev
app) does the same on the real window (the head buttons included): Cmd-P `zeb` puts `zebra.txt` in row 0,
Cmd-Shift-F `OKAPI-<pid>` reads `2 results in 2 files` with exactly the two
`file-search-hit-*` rows, and clicking one opens that file at its line (the `.md` hit with Source
on, since it opens as its preview).
`tests/files_watch.rs` checks the watch is up only while the tab is open, a
new entry appearing and a removed one going (an expanded level too), a clean
file reloading, unsaved edits raising the bar with the draft kept, a save under
it refused, Reload and Keep mine, a save reading the disk first, typing back to
the disk taking it, and the ported `diskChange` rule; it fires a change through
`Main::files_disk_changed` (what the watch calls) rather than waiting on
FSEvents. `scripts/desktop-files-watch-live.sh` (macOS, loki, jq; the running
dev app) uses the real OS watch on a throwaway project: `touch new.txt` shows
`file-row-new.txt` within 2 s, an overwrite of the open clean file shows in
`file-view` within 2 s, an overwrite under a typed marker raises
`file-disk-conflict` with the marker kept, Keep mine and then Reload.
`tests/files_ops.rs` checks the ported tree-operation rules and the inline
rows' placing, then headless: New file (opened, a taken name refused and
Escape), New folder, Rename from the menu (the tab follows), *Move to…*, a row
dragged to the root and onto a folder, delete's cancel and delete (its tab
closes) and a folder's recursive delete, a dirty file's rename refused, and an
OS drop into a folder (a folder refused, a taken name skipped).
`scripts/desktop-files-ops-live.sh` (macOS, loki, jq; the running dev app)
in a throwaway project makes `a.txt` and `sub` from the header, renames
`a.txt` to `b.txt` from its menu, drags it onto `sub` with a real drag, and
deletes it through the prompt; after each step the folder on disk and the
`file-row-*` rows list the same entries within 2 s.
`tests/files_preview.rs` mirrors the web's cases for the ported preview rules
(skipping pinch, keys and line-mode wheel), then headless checks: markdown with
its frontmatter and the Source / Preview toggle, a csv table, the html box, the
media notice, and a PNG decoded off-thread with its zoom and fit.
`scripts/desktop-files-preview-live.sh` (macOS, loki, jq, python3; the running
dev app) opens a throwaway project's README.md (`file-markdown` with its
heading, the frontmatter apart, Source and back), a 40 × 30 PNG (`file-image`),
a 4-row csv (`file-csv` counts 4 rows) and an .html (`file-web`).
`scripts/desktop-files-tree-live.sh` (macOS, loki, jq; the running dev app)
creates a throwaway project over a temp folder and checks the same on the real
window: the root rows against the fixture's listing, expand and fold, the
exact first line in `file-view`, and the open file surviving a tab switch. It
deletes the project and the folder on exit. Not part of `desktop-check.sh`.

### Look (task 2952)

The Files screen takes the web's look (`crates/naru-desktop/VISUAL.md`,
Files). **Syntax colours** are the web's: `files/syntax.rs` builds the
`HighlightTheme` gpui-component's editor reads from the Prism palette the web
uses (`vsc-dark-plus` for a dark scheme, `vs` for a light one) through the
mapping `frontend/src/editorTheme.ts` `TOKEN_SOURCES` states, plus the chrome
(active line cyan .05, gutter `--panel`, transparent box); `theme::apply` sets
it with the rest of the theme, so a custom theme recolours the editor. Prism's
`keyword.control-flow` colour is not expressible (gpui-component styles
`keyword.*` captures by their prefix). The tree is a `--surface` card of mono
.85rem rows (a file in its language's accent, the selected row `--panel-raised`
with a `--cyan-dim` ring), the content pane a card with a `--bg` tab strip
whose active tab wears a 2px accent underline, a `--panel` header and status
bar over hairlines. `scripts/desktop-polish-phase9-live.sh` re-takes the pairs.

### Not ported

Gathered from the notes above (task 2927); the web UI keeps all of them.

- Tree: the tree's collapse toggle; dragging a file out to Finder
  (`fileDragOut.ts`; GPUI has no OS drag source); the per-row Download; the
  upload's Replace question for a taken name.
- Editor: the guard on quitting with unsaved edits (`beforeunload`); syntax
  highlighting for xml, scss, less, objective-c, dart, perl, r, haskell,
  dockerfile, ini, powershell and groovy (edited as plain text); the revert-file
  and download buttons; the 3 s poll of the open file behind the watch and the
  re-read on window focus.
- Previews: audio and video (`file-media` points to the web UI); image zoom by
  keys (`+ - 0 1`) and pinch; an svg zoomed past 100% stays soft (rasterised at
  its own size) and its Preview shows the file as last read, not an unsaved
  draft.

## Git (phase 9)

`projects/<id>/git` (`git_view/mod.rs`, pure rules in `git_view/status.rs`;
the web tab is `GitView.tsx` with `GitWorkingTree.tsx`) is the working tree
of the project's repo (task 2928): the repo picker, the branch line and the
changed files with stage / unstage / discard, beside the list the diff of
the picked file (task 2929, `git_view/diff.rs`), and the commit box (task
2931, `git_view/commit.rs`). The Refs panel (9G6, task
2933, `git_view/refs.rs`) is described below.

- **Reads** are the core functions behind the web's routes, on the background
  executor (`local_path` through `Data::call(get_project)`):
  `core::git::discover_repos(local_path)`, then `core::git::view_of` on the
  picked repo's directory. A repo other than `.` is read only when
  `discover_repos` listed it and `core::files::safe_path` keeps it inside the
  folder (the route's `resolve_repo_dir`). The tab reads again when it opens,
  when the window comes to the front (`observe_window_activation` in
  `lib.rs`), on every db change from another process (`reload`) and after
  every write; there is no file watcher, so a commit made in a terminal shows
  when the window next comes to the front. An answer for an older read is dropped.
- **Repo picker** (`gitRepos.ts` ported): chips `git-repo-<path>` (label
  `path (branch)`, `(selected)` on the open one) under `git-repos`, shown only
  for more than one repo; the default is `.` when it is a repo, else the
  first; a stale pick falls back. The pick is kept per project in
  `Layout::panels["git-repos"]` (`{"<project id>": "<path>"}`), where the web
  uses `?repo=`.
- **Worktree selector** (task 2966; `gitPanel.ts`'s `orderWorktrees`,
  `worktreeSelectable`, `worktreeLabel`, `activeWorktreePath`,
  `disabledReason`, `GitView`'s `selectedWorktree`): the Refs panel's
  Worktrees rows are the selector. Picking `git-worktree-row-<path>` (labelled
  `(selected)` for the active one, `(unavailable)` and with the web's reason
  for a bare or prunable one) re-points the header, file list, diff, every
  write (stage / unstage / discard / hunks / commit / branch / stash), the
  commit box, History and the branches list at that worktree's directory: the
  tab's one directory (`ProjectGit::view`) is the picked worktree's. The
  server's allowlist rule is kept: the pick is read through
  `status::worktree_dir`, which accepts a path only when it is byte-equal to
  one of `worktrees_of`'s paths for the picked repo (and selectable); any
  other (stale, forged, another repo's) reads the repo's own directory. The
  pick is kept per project in `Layout::panels["git-worktrees"]`
  (`{"<project id>": "<path>"}`, like `git-repos`) and dropped when another
  repo is picked; `GitView::worktree(project)` is the pick in effect. A
  worktree's own changed / ahead / behind numbers stay unported.
- **Working-tree list** (task 2966; `gitWorktree.ts` ported to
  `git_view/tree.rs`, `GitWorkingTree.tsx`): above the list a toolbar with the
  files filter `git-files-filter` (case-insensitive substring of the path or
  rename source, `filterEntries`) and the Flat | Tree segment
  `git-wt-mode-flat` / `git-wt-mode-tree` (`(selected)`; flat by default,
  kept in `Layout::panels["git-tree-mode"]`). A section's heading
  `git-section-<key>` toggles it open or closed (`(collapsed)` in its label;
  kept in `Layout::panels["git-wt-sections"]`, default open). Tree groups a
  section by folder (folders first, single-child chains compacted `a/b/c`,
  an untracked folder entry a leaf): folder rows `git-dir-<key>-<id>` toggle
  (`(expanded)` / `(collapsed)`; not remembered) and carry the section's
  buttons `git-dir-<verb>-<key>-<id>` acting on the folder's entries,
  labelled `Stage folder <id> (N files)`. A section renders at most 500 file
  rows, then `git-showall-<key>` (`Show all N`). With a filter the bulk
  buttons read `Stage shown` / `Unstage shown` and send exactly the shown
  paths (`bulk_action_filtered`); nothing matching reads `git-files-empty`,
  `No changed files match.`. Multi-select (`clickSelect`): a click picks one,
  cmd / ctrl toggles, shift ranges from the anchor over the section's
  visible order, never across sections; `reconcile_selection` (a read) and
  `prune_to_visible` (filter, folder collapse, layout switch, the cap) keep
  it to existing, shown rows. With 2+ selected the selection bar `git-selbar`
  (`N selected`, `git-selcount`) offers the section's buttons
  `git-sel-stage` / `-unstage` / `-discard` / `-delete` on all of them and
  `git-sel-clear`; a selected row's own buttons act on the whole selection
  too (its label names it, `(selected)`); the diff shows the primary (the
  last clicked). A discard still goes through the confirm dialog with every
  path. The filter text, folder collapse, "Show all" and the selection are
  not remembered, as the web's.
- **Header**: `git-header` (branch, `↑ahead ↓behind` when non-zero, the
  directory) with `git-branch`; `git-banner` when a merge / rebase /
  cherry-pick / revert / bisect is in progress (the web's words).
- **Sections** (`gitWorktree.ts`'s `entriesOf` / `splitSections`,
  `statusWord`, `badgeOf` ported): Conflicts, Staged, Changes, Untracked, each
  shown when non-empty with heading `git-section-<key>` (`Changes (2)`); a
  file staged and changed is in both. Rows are `git-file-<key>-<path>`
  (label: the path, `orig → path` for a rename, then the status word). The
  clean tree reads `git-clean`, `Working tree clean — no changed files.`; a
  folder that is no repo `git-empty` (the web's not-a-repo and no-linked-folder
  words).
- **Writes** are the route's steps (`git_write` in `api.rs`) on a fresh
  `view_of`, all in core: `pick_entry` per path (a path gone from the list is
  the web's `Some of these files are no longer in the list…` alert, nothing
  written) or `eligible_for_all` for a whole section, `check_write`, then
  `apply_write` (`stage` / `unstage` / `discard`). Row buttons are
  `git-stage-<key>-<path>`, `git-unstage-staged-<path>` and
  `git-discard-<key>-<path>` (labelled Delete for an untracked file); section
  buttons `git-bulk-<key>` are `bulkAction`'s (Stage all / Unstage all speak
  for the repo unless there is a conflict; Untracked's stages its own paths;
  Unstage all is off mid-operation, and the write refuses it then too). While
  a write runs or the dialog is up every write control is off (its label
  ends `(unavailable)`). A failure shows `git-alert` (`failurePrefix`, then
  git's message), dismissed with `git-alert-close`.
- **Discard asks first** (`GitConfirmDialog.tsx` with `discardPlan` ported
  word for word): `git-confirm` (label: the title, e.g. `Delete untracked
  file?`) lists the worktree and branch, up to 10 paths then `and N more`,
  the consequences and `This cannot be undone.`; `git-confirm-cancel`,
  Escape and the scrim say no, `git-confirm-confirm` (the plan's label)
  discards exactly the listed paths. There is no discard-all.
- **Commit box** (task 2931; `GitCommitBox.tsx` with `gitCommit.ts`'s rules
  ported in `git_view/commit.rs`), `git-commit`, between Staged and Changes
  whether or not anything is staged: `git-commit-target` (branch or
  `detached at <short>`, the directory), `git-commit-identity`, the subject
  `git-commit-subject` with its guide `git-commit-count` (`n/50`; 51–72
  warns, more is danger; never blocks), the body `git-commit-body`,
  `git-commit-staged` (`N files staged`), the Amend switch `git-commit-amend`
  (label ends `(on)` / `(off)`; offered only with a HEAD, off mid-operation
  with `git-commit-amend-reason`), `git-commit-warning-<i>` (detached,
  operation, a published or merge HEAD's amend), `git-commit-button` (label
  `Commit N files to <branch> in …/a/b` or `Amend last commit <short> on …`;
  off with `git-commit-reason`, the first of `commitState`'s reasons), then
  `git-commit-success` (`Committed <short>` / `Amended <short>`) or
  `git-commit-error` (`commitFailurePrefix`, then git's and the hooks'
  output; `git-commit-error-close`). Cmd-Enter in either field commits (the
  input's `PressEnter { secondary }`). Amend loads HEAD's message into the
  fields and sets the ordinary draft aside; off brings it back, keeping the
  amend text for that HEAD only when edited; a HEAD that moved under an amend
  draft shows `git-commit-stale` with `git-commit-stale-use` /
  `git-commit-stale-drop`. Git's prepared message (a merge's) fills an empty
  draft once. Amending a published HEAD or a merge commit asks first in
  `git-confirm` (`amendConfirmPlan`, `Amend commit`). The write
  (`commit::write`) is the route's steps (`post_project_git_commit` in
  `api.rs`) on a fresh `view_of` / `commit_info_of`: message, conflicts,
  identity, amend / nothing-staged rules, a moved HEAD, a changed staged
  digest, an unconfirmed published / merge amend, HEAD and digest read again,
  then `core::git::commit` (hooks run). After it the tab stays busy until the
  next read lands, so nothing acts on the old HEAD. The draft lives in memory
  per worktree: unlike the web's localStorage draft it does not survive a
  relaunch or a repo switch.
- **Diff pane** (`DiffView.tsx` / `diffModel.ts` ported, drawn by
  gpui-component's `Diff`): a click on a row (not on its buttons) picks it
  (kept per project, the row highlighted) and `git-diff` (label `Diff of
  <path> (<side>)`) appears to the right of the list; with nothing picked
  `git-diff-empty` reads `Select a file to see its diff.`. The text is
  `core::git::diff_of_file` on a fresh `view_of` (the route
  `get_project_git_diff`'s steps; a missing file or failed git is `""`), on
  the background executor, whenever the pick changes and whenever the tab
  reads again; an older answer is dropped. The side follows the section:
  Staged the index's, Conflicts against HEAD, Changes and Untracked the
  working tree's. A pick whose file moved to another section (Stage, Unstage)
  follows it there (`reconcileSelection`); one whose file is gone is cleared.
  Inside it: `git-diff-mode-split` / `git-diff-mode-inline` (`Split` /
  `Inline`, `(selected)` on the active one; the pick is kept in
  `Layout::panels["git-diff-mode"]`, `"split"` by default like the web on
  desktop), then `git-diff-split` or `git-diff-unified` around the diff; the
  source lines carry their text as their label. `git-diff-note` says
  `Loading diff…`, `No diff.`, or why a diff has no hunks (`emptyDiffReason`:
  binary, renamed, mode change, empty file added / deleted), or the
  untracked-folder message for a path ending in `/`; `git-diff-truncated`
  warns `Diff truncated at 256 KiB; only the first part is shown.` when core
  cut the text (the shown part is parsed with truncated hunks accepted).
- **History** (task 2932, `git_view/history.rs`; the web's `HistoryPane`
  with `gitGraph.ts`, `gitHistory.ts` and `gitSearch.ts` ported):
  `git-mode-tree` / `git-mode-history` (`Working tree` / `History`,
  `(selected)` on the open one) at the end of the header line switch the
  content; History
  is `git-history`. The log is `core::git::commit_log_page` on the read
  directory (`git-history-current` = HEAD, `git-history-all` = `--all`), 100
  commits a page, `git-history-more` (Load more) appending the next page
  deduped by hash (`mergePage`); a tab re-read reads page 1 again only while
  it is the only page. Rows are `git-commit-<full hash>` (label: `rowLabel`,
  subject, author, day, short hash, `merge commit`, refs) in git's order,
  each with its graph cell painted from `layout` (lanes, `--lane-0..7`
  colours, 8-lane cap), up to 3 ref badges (`orderRefs`, `refText`) then
  `+N`, the subject, author, short hash and day. Filters
  `git-history-filter-{q,author,path,since,until}` are sent 300 ms after
  typing stops (Enter or a cleared field at once) as a `LogFilter`; a bad
  path or date is `git-history-filter-problem` and is not sent; a filtered
  or timed-out log says `git-history-count` (`resultLabel`); an empty one
  `git-history-none`. A row's click opens `git-history-detail`:
  `git-history-back`, `git-history-subject`, `-body`, `-author`,
  `-committer` (when it differs), `-hash`, `git-history-parent-<hash>` per
  parent (opens a loaded parent; off when not loaded), the merge note,
  `git-history-total` (`totalsLabel`) and the files of `commit_files_of`
  (`git-history-file-<path>`, label: name, status word, counts; or
  `git-history-nofiles`). A file's click shows its diff as the commit made
  it (`commit_file_diff_of`) in the diff pane's view, `git-diff` with the
  same Split / Inline chips, note and truncation warning. A file's
  `git-history-log-<path>` shows that file's log (`file_log_page`: its
  newest 100 commits, no Load more, the filters and branch chips hidden)
  with the chip `git-history-file-scope` to go back. The Refs panel, while
  shown, sits beside History. A read that finds no
  live repo keeps the log shown; a failed commit-file read says `Could not
  read this diff.`. Not ported:
  relative times (the day is shown), go to commit by sha, the commit file
  filter, hunting unloaded parents, Create branch here / Copy, the branch
  scope from the side panel, keyboard keys and the phone layout.
- **Hunk and line staging** (task 2930, `git_view/hunks.rs`; `gitHunks.ts`
  and `gitActions.ts`'s `discardHunkPlan` / `hunkFailurePrefix` ported): the
  pane reads `core::git::diff_and_digest` (the route's), so a Staged or
  Changes diff that takes hunk operations carries its digest. Then, above the
  diff, one row `git-hunk-<i>` per hunk (label `Hunk <n>: <@@ header>`, `i`
  the contract's 0-based index) with `git-hunk-stage-<i>` and
  `git-hunk-discard-<i>` (Changes) or `git-hunk-unstage-<i>` (Staged), and
  the lines bar `git-lines-bar` with `git-lines-count` (`Drag line numbers
  to select lines` / `N lines selected`), `git-lines-stage` or
  `git-lines-unstage` and `git-lines-clear`. The line pick is `Diff`'s own
  gutter selection (drag or Shift-click on line numbers); in Split only that
  side's changed lines count (`-` on the left, `+` on the right), in Inline
  every changed line from the range's start to its end. The bar keeps the
  window's text selection when pressed (`keep_text_selection`), so its
  buttons still find the pick. A tracked file whose diff has hunks but no
  digest (new, deleted, renamed, binary, truncated) shows `git-hunk-note`
  instead; Conflicts and Untracked show nothing. Discard hunk asks first in
  `git-confirm` (`Discard this hunk?`, the lines to be lost, up to 200, then
  `Discard hunk`); stage and unstage never ask; there is no line-level
  discard. The write (`hunks::write`) is the route's steps
  (`git_write_hunks` in `api.rs`) on a fresh `view_of`: `check_picks_shape`,
  `pick_entry`, `check_write`, the untracked / submodule / renamed / nothing
  staged or unstaged rules, `diff_bytes_of_file`, `hunk_digest` against the
  digest the pane drew (a mismatch is `git-alert` with `The diff changed
  since it was shown. It was reloaded; nothing was applied.`, nothing
  applied), `build_partial_patch`, `apply_hunks`. Every hunk control is off
  while a write runs, the dialog is up or the diff is being read again; after
  a write the pick is cleared and the tab reads again, staying busy until
  that read lands (as after a commit).
- **Keys sheet** (task 2997; `GitView.tsx`'s `.git-keys`): after Working
  tree / History the `?` button `git-keys-button` (AX `Keyboard shortcuts`,
  `(expanded)` while open; the web's title `Keyboard shortcuts (?)` as its
  tooltip) opens and closes the sheet `git-keys-pop` (`Git tab keys`) under
  it. The Git screen tracks its own focus handle (a click inside it focuses
  it): with focus on the screen itself or on a diff, never in a text box, `?`
  toggles the sheet and Escape closes it first. The sheet lists the rows of
  the web's `GIT_KEYS` the desktop honours (`status::GIT_KEYS`, ten rows: the
  list keys of task 3000 below, click / cmd-click / shift-click selection,
  Esc clearing a diff's selected lines, Cmd-Enter in the commit box, `?`); the
  two Refs panel rows are the web's cut to what exists here (`Refs panel:
  Esc`; no `/`, no branch or stash pick). `tests/git.rs`
  (`the_keys_button_and_the_question_mark_key_show_the_keys_sheet`) and
  `scripts/desktop-git-keys-live.sh`.
- **List keys** (task 3000; `git_view/nav.rs`, the web's `gitSearch.ts`
  `gitKeyAction` / `stepIndex` and `GitView.tsx`'s `onKeyDown`). The web
  moves DOM focus between row buttons; the desktop's rows are not
  focusable, so a per-project **cursor** (`nav::Cur`: a section header, a
  folder, a file, a commit, a commit's file or a Refs row) names the row the
  keys act on, drawn as a 1px `--cyan` ring, while keyboard focus stays on
  the Git screen (or on the diff, below). A click on any of those rows puts
  the cursor there; opening the Refs panel puts it on the worktree in effect,
  closing the panel clears it; switching Working tree / History clears it.
  The cursor is not in the accessibility tree (live checks assert through what
  Enter and Escape then open). Keys never act while typing in a box, and
  cmd / ctrl / alt chords are ignored.
  - **`↑ ↓` / `k j`**: one step in the cursor's list with `step_index`'s
    clamping (from nothing, down lands on the open row, else the first; up
    on the last). Lists: the working tree (section and folder headers, then
    rows, a closed section only its header), the commit list, the open
    commit's file list, the Refs rows (local branches, remote ones, stashes,
    worktrees). The cursor row is scrolled into view (a one-shot paint hook,
    `nav::reveal`). In a focused diff the keys scroll it: its own `↑ ↓`
    scroll by a row, `j` / `k` send them (the web scrolls 48px).
  - **`Enter`** opens the cursor row through its own click: a file opens its
    diff and hands focus to it (`nav::focus_probe`, once the diff is
    painted); a section or folder toggles; a commit opens and moves the
    cursor to its first file; a commit file opens its diff and takes focus;
    a Refs worktree row picks the worktree.
  - **`Esc` / `←`**: back a level. Working tree: from a diff, Esc clears
    its selected lines first, then closes the diff (selection cleared) with
    the cursor on its file. History: from a diff, the file closes (cursor on
    its row); from the commit's detail, the commit closes (cursor on its
    row). `←` is not taken in a diff (its own horizontal scroll) nor on the
    commit list. In the Refs panel Esc clears the cursor (back to the
    content).
  - **`/`** focuses the working tree's filter, or History's message search;
    Esc or `↓` in either box hands focus back to its list (the cursor on the
    open row, else the first), caught before the box sees them.
  - **`[` `]`**: the previous / next changed file of the open list (headers
    skipped; History: the open commit's files), opening it; with nothing open
    `]` opens the first. The cursor follows only when it is in that list. Not
    taken in the Refs panel.
  `tests/git_keys.rs` (pure rules, then headless over temp repos) and
  `scripts/desktop-git-list-keys-live.sh` (loki: j j j Enter, Escape, `]` `]`
  `[`, `/` and the filter, History's Enter and Escape; holds the input lock
  across each key sequence).
- **Refs panel** (task 2933; `git_view/refs.rs`, the web's `GitSidePanel.tsx`
  with `gitRefs.ts` and `createGitRefActions` ported): `git-refs`, a column
  right of the files, shown and hidden by the header's `git-refs-toggle`
  (`Refs`, `Refs (selected)` while shown; hidden at first, kept per project
  until the app quits; hiding it closes its form or confirm). While it is
  shown it takes the diff pane's place, so the list keeps its width. It has Branches (`git-refs-branches`, `Branches (n)`),
  Stashes (`git-refs-stashes`) and Worktrees (`git-refs-worktrees`). It is
  read in the same off-thread read as the tab (`fetch`:
  `core::git::branches_of`, `stashes_of`, `worktrees_of` on the picked
  repo's directory) and again after every write. Every write acts in the
  directory the tab reads (the picked worktree's, else the repo's), and the web's `RefCtx`
  (`ref_ctx_of`: branch, detached, main checkout, linked count, operation,
  dirty) is built from its row in `worktrees_of`. The rules are ported word
  for word and are pure `pub` functions (reasons, `ref_label`, target lines,
  `branch_name_problem`, `stash_message_problem`, `offers_stash_switch`, the
  confirm plans, `busy_text`, `failure_prefix`).
  - **Branches**: rows `git-branch-row-<name>` (label the name, `(current)`
    on HEAD; badges current / in worktree / merged, `↑↓` against the
    upstream, the tip subject); `git-branch-switch-<name>`,
    `git-branch-rename-<name>`, `git-branch-delete-<name>` on a local one;
    remote ones are listed with `git-branch-from-remote-<name>` (a local
    branch from it, `create_branch(.., from_remote)`, "Switch to it" off by
    default). `git-branch-new` opens the form `git-form` (`git-form-input`,
    `git-form-switch` "Switch to it", on by default from HEAD,
    `git-form-problem` with the name rules, `git-form-cancel`,
    `git-form-submit`; Enter submits, Escape, Cancel and the scrim close it).
    Rename is the same form with the name selected.
  - **Stashes**: `git-stash-push` opens the form with an optional message
    and `git-form-untracked`; rows `git-stash-row-<index>` with
    `git-stash-apply-<index>`, `git-stash-pop-<index>`,
    `git-stash-drop-<index>`. A stash on a clean tree says
    `No local changes to stash.` in `git-notice` (dismissed with
    `git-notice-close`, like core's other notices).
  - **Confirms** (`git-ref-confirm`, `git-ref-confirm-cancel`,
    `git-ref-confirm-confirm`; Escape, Cancel and the scrim say no): a switch
    from the main checkout or a detached HEAD (`switchPlan`, and a create
    that switches there), delete branch always, an unmerged refusal then the
    second dialog listing the commits (`Force delete branch`) that sends the
    reported hash as `expected_hash`, drop always, apply and pop when a fresh
    read of the worktree says dirty or fails (a yes is `confirmed=true`; a
    clean tree runs without asking).
  - **Failures** show in `git-alert` (`refFailurePrefix` then git's message);
    a switch refused because it `would be overwritten` also offers
    `git-ref-stash-switch` (`switch_branch(.., stash=true)`, through the same
    confirm). While a write runs `git-refs-status` says what (`busyText`).
    Writes share the tab's `busy` flag with stage / unstage / discard, one
    at a time; every control that cannot act is drawn off with the web's
    reason (its label ends `: <reason> (unavailable)`).
  - **Worktrees** are the selector (task 2966): `git-worktree-row-<path>`
    (branch or short head, main / current / detached / locked / prunable /
    bare marks, the path; a click picks it).
- A failed form write closes the form and shows in `git-alert`; the web
  keeps the form open with the failure inline.

`tests/git_history.rs` ports `gitGraph.test.ts`'s lane tests and checks the
history, refs, totals and filter rules, then headless over temp repos: the
log equal to `git log` on the current branch and `git log --all` on all
branches, a commit's files equal to `git show --name-only`, a file's commit
diff, a parent opening, one file's log, the message search and Load more.
`scripts/desktop-git-history-live.sh` (loki, the running dev app) builds 3
commits on 2 branches and asserts the `git-commit-*` rows, top to bottom,
equal `git log --all`, the side commit's file rows equal `git show
--name-only`, and its a.txt diff shows the added line; not part of
`desktop-check.sh`.

`tests/git_diff.rs` checks the pure diff rules (side, empty reasons,
truncation, mode, following a pick) and, headless over temp repos, the pane
after a row click (split by default, inline after the toggle, kept in the
layout), the staged and unstaged sides, a binary note and a pick whose file
went. `scripts/desktop-git-diff-live.sh` (loki, the running dev app) clicks a
modified file's row, switches Inline and back to Split and asserts the
removed and added lines are on screen in both; not part of `desktop-check.sh`.

`tests/git_hunks.rs` checks the pure hunk rules (numbering, gutter ranges,
picks, words, the discard plan, `write` refusing a stale digest) and,
headless over temp repos, Stage hunk staging exactly one of two hunks and
Unstage hunk taking it back, Discard hunk asking first (Cancel keeps it),
picked lines staging alone, an outside edit refusing with nothing applied
and a new file's note. `scripts/desktop-git-hunks-live.sh` (loki, the
running dev app) stages hunk 1 of a two-hunk file and asserts `git diff
--cached` holds exactly that hunk and `git diff` the other, checks Discard
hunk's dialog and Cancel, then unstages it; not part of `desktop-check.sh`.

`tests/git.rs` checks the ported rules (sections, words, badges, the picker,
`bulkAction`, `discardPlan`, `failurePrefix`) and, headless over temp repos,
the rows in their sections, stage and unstage matching `git status`, a
discard's Cancel and confirm (untracked and modified), Stage all / Unstage
all after an outside change, the repo picker switching to a nested repo, and
the no-folder / not-a-repo words. `scripts/desktop-git-status-live.sh`
(macOS, loki, jq, git; the running dev app) makes a temp repo with one
modified and one untracked file in a throwaway project and checks exactly two
`git-file-*` rows in the right groups, Stage showing in `git status
--porcelain` within 2 s, and a confirmed Delete (after a Cancel that kept the
file) leaving the working tree clean. It touches no repo but its own and
deletes the project and the folder on exit. Not part of `desktop-check.sh`.

`tests/git_commit.rs` checks the ported commit rules (compose / split, the
guide, the amend draft, prepared message, `commitState` reasons,
`amendState`, `amendConfirmPlan`, labels) and, headless over temp repos with
an empty `core.hooksPath`, Cmd-Enter committing the typed subject, Amend
loading HEAD's message and replacing HEAD with the count unchanged, a
published HEAD's amend asking first (Cancel keeps HEAD), and a failing
pre-commit hook in `git-commit-error` with nothing committed.
`scripts/desktop-git-commit-live.sh` (macOS, loki, jq, git; the running dev
app; `NARU_DESKTOP_PID`) makes a temp repo with local identity, no signing
and an empty hooks directory, one staged change, in a throwaway project:
types `desktop commit <pid>`, Cmd-Enter, and `git log -1 --format=%s` must
read it within 2 s; then Amend with a new subject must change `log -1`
within 2 s with the commit count unchanged. Deletes the project and the
folder on exit. Not part of `desktop-check.sh`.

`tests/git_refs.rs` mirrors `gitRefs.test.ts` for the pure rules (context,
unborn, every disabled reason, labels and target lines, new-branch titles,
`branch_name_problem`, `stash_message_problem`, `offers_stash_switch`, the
confirm plans, status and failure texts) and, headless over temp repos,
checks the rows and worktrees, create / switch (with the main-checkout
confirm, Escape and Cancel) / rename / delete, the unmerged refusal then the
forced delete, a switch refused by local changes offering stash-and-switch,
and stash push / apply / pop / drop with their confirms, each against `git`.
`scripts/desktop-git-refs-live.sh` (macOS, loki, jq, git; the running dev
app) makes a temp repo behind a throwaway project and, through the tab,
creates `desk-<pid>` (the branch exists, HEAD stays on main), switches to it,
stashes a modified file (exactly 1 stash line, clean tree) and pops it (0
lines, the change back), switches to main and deletes the branch (gone from
`git branch`), printing `ok:` lines and `desktop-git-refs-live: PASS`. It
touches no repo but its own. Not part of `desktop-check.sh`.

The whole tab is checked by the six live scripts run one after another in one
app session (task 2934): `desktop-git-status-live.sh`, `-diff-`, `-hunks-`,
`-commit-`, `-history-` and `-refs-live.sh`; each makes and deletes its own
temp repo and project, so their order does not matter.

### Look (task 2952)

The Git tab takes the web's look (`VISUAL.md`, Git): the file list a hairline
`--surface` card, rows with the mono name in `--text-h` and the outlined status
badge (dashed for untracked), the selected Working tree / History / Split /
Inline chip a solid `--cyan` fill (`git_view::filled`), the diff pane a
`--surface` card under a `--panel` header. The diff's add and remove rows are
gpui-component's `success` / `danger` theme colours at its fixed .12 (the
web's rows are .10), which follow the theme; its hunk bands and gutters are
the library's `muted` fills. `scripts/desktop-polish-phase9-live.sh` samples
the diff's tints.

### Not ported

- **Worktrees**: the per-worktree changed / ahead / behind numbers and
  relative times (a `worktree_details_of` per worktree is a `git status`
  each, too slow for the tab's one read).
- **Diff**: previous / next change, the diff's own syntax colour and
  word-level marks beyond what `Diff` draws.
- **History**: relative times (the day is shown), go to commit by sha, the
`tests/git_worktree.rs` ports `gitWorktree.test.ts` (tree, row cap,
selection, prune / reconcile, bulk) and the worktree cases of
`gitPanel.test.ts`, checks the byte-equal allowlist, then headless over a temp
repo with a real `git worktree add`: a picked linked worktree is the directory
the tab reads and stages in (the main checkout untouched), an unlisted path
reads the repo's own directory, and Tree, folder and section collapse, cmd-click
multi-select with the selection bar's Stage, and the filter drive git.
`scripts/desktop-git-worktree-live.sh` does the same through the running dev
app (the loki click has no modifier, so cmd-click holds Command through System
Events), printing `ok:` lines and `desktop-git-worktree-live: PASS`;
`NARU_LIVE_SHOT=<png>` saves a screenshot of the multi-selection.

  commit file filter, hunting unloaded parents, Create branch here / Copy,
  branching from a History commit, a branch scope for History (from the side
  panel), opening a new commit's sha in History.
- **List keys**: the Refs panel's `/` (there is no branch filter box to
  focus) and Enter on a branch (no History branch scope) or a stash (a
  stash has no detail to open); a diff scrolled by 48px per key
  (it scrolls by the diff's row); focus on the Refs panel by Tab or a
  drawer (the panel is a column, entered by a click on a row or by opening
  it); the cursor row is not in the accessibility tree.
- **Refs panel**: the branch filter box and remote grouping, the `Create
  branch here` note under a detached HEAD (New branch already starts there),
  a failed form write kept inline in the form (it shows in `git-alert`).
- **Phone layout** (phone is out of scope).

## Terminal (phase 9)

`terminal` (the global screen) and `projects/<id>/terminal` (the tab) are a
real `$SHELL` (else `/bin/sh`, `TERM=xterm-256color`) in a pty, drawn natively
(`terminal/`, task 2935; the web is `PtyTerminal.tsx` over serve's
`terminal_attach`). The working folder is `terminal_attach`'s: the project's
`local_path` for a tab, `config::workspace_dir()` for the global screen. A
project with no `local_path`, or one that is not a directory, shows
`terminal_attach`'s own message in `terminal-error` instead of a shell. The
`local_path` comes through `Data::call(get_project)` and is checked on the
background executor. Selection, the clipboard and scrollback are task 2936.

- **Files**: `terminal/pty.rs` is the shell and its emulator (no GPUI),
  `terminal/grid.rs` the pure rules, `terminal/selection.rs` and
  `terminal/input.rs` the selection, clipboard-key, scrollback-key and wheel
  rules, `terminal/mod.rs` the view of one shell, its keyboard, its mouse, its
  input method and the route hooks in `Main`, `terminal/panes.rs` the pure
  split tree and `terminal/pool.rs` the panes `Main` keeps per scope (see
  Panes below).
- **Threads and the emulator**: `portable-pty` spawns the shell; one reader
  thread owns the pty's read side, locks the `alacritty_terminal` `Term`
  (`Arc<FairMutex<Term<Listener>>>`), advances a `vte::ansi::Processor` and
  raises a dirty flag. Keystrokes and the emulator's own replies go through one
  shared writer: `Listener` writes every `Event::PtyWrite` back down the pty
  (a shell or TUI asking for the device attributes or the cursor position waits
  for it) and closes the session on a child exit. The reader ending (EOF or EIO
  when the shell exits) closes it too.
- **One render per frame, never per byte**: the reader wakes the screen on a
  channel only when the dirty flag was down; the view lowers the flag at the
  top of every render, before it reads the grid, so output landing during the
  read wakes it again and a burst of output between two frames is one wake.
  The view's pump task turns a wake into one `cx.notify()`.
- **Drawing**: the view snapshots the visible grid under the lock
  (`grid::snapshot`): each row's adjacent cells with identical style merge into
  runs (text, start column, fg, bg, bold, italic, underline, strike), blank
  runs of the default look are dropped, and the snapshot's `text` (rows joined
  by newlines, trailing blanks and empty rows trimmed) is the grid's
  accessibility label. A GPUI `canvas` paints it in the Files editor's mono
  font (`theme.mono_font_family`, 13 px, a 17 px line): the cell backgrounds,
  then each run shaped on its own and drawn at its own column, so a fallback
  glyph's width cannot push the rest of a row out of its cells. Colors: the 16
  named ones (the standard xterm values), the 256-color table (the 6x6x6 cube
  and the gray ramp), truecolor, `dim`, `inverse` and `hidden`; the default
  foreground, background and cursor come from the theme (`foreground`,
  `background`, `primary`, as the web's `xtermTheme` does). The cursor is a
  block of the cursor color with the glyph drawn in the background color while
  the grid holds the keyboard, a hollow outline while it does not, nothing when
  the program hides it.
- **Size**: the canvas measures a cell from the font (the advance of `m`, the
  fixed line height) and divides its bounds, every layout. The size goes
  to the shell (`master.resize`, a SIGWINCH) and to the `Term` together, when
  `grid::next_resize_frame` (`ptyResize.ts`'s `nextResizeFrame`) says it is
  news: not finite, 2 columns or fewer, 1 row or fewer, or unchanged is not.
  The shell starts at 120x40 (`terminal_attach`'s default) until the first
  layout.
- **Keys**: the grid is a focus handle (`key_context("Terminal")`); a click
  focuses it, and opening the screen does (once per open, not on every
  reload). Key bindings dispatch before a key-down handler, so every app
  binding (Cmd-K, Cmd-W, ...) still works; the handler (`grid::key_bytes`)
  takes the rest and stops propagation only for what it sends. It sends Enter
  as `\r`, Backspace `\x7f`, Tab, Shift-Tab (`ESC [ Z`), Escape; Ctrl-letter
  and Ctrl-`[` `\` `]` `^` `_` space; Alt as an ESC prefix (Option composes
  characters on a Mac, so Alt-b is `ESC b`); the arrows, Home and End as
  `ESC [ X`, or `ESC O X` when the emulator is in APP_CURSOR mode, with the
  xterm modifier parameter (`ESC [ 1 ; m X`) when shift, alt or ctrl is held;
  Page Up/Down, Insert, Delete as `ESC [ n ~`; F1 to F12. Plain printable
  text and Cmd chords are not the handler's.
- **Text and the input method**: the view is an `EntityInputHandler`,
  registered each paint with `Window::handle_input` while the grid is focused.
  Printable text, a composed or dead-key character and an input method's commit
  arrive through it (`replace_text_in_range`) and are written as typed; a paste
  goes through `paste` (bracketed when the program asked for it, newlines as
  `\r` otherwise). An uncommitted composition (`replace_and_mark_text_in_range`)
  is drawn underlined at the cursor until it commits, and the candidate box is
  placed at the cursor's cell (`bounds_for_range`). Not exercised against a real
  input method: the headless platform only feeds committed text.
- **Writes and exit**: a dedicated writer thread owns the pty's write side and
  drains an unbounded channel; `Session::write` (keys, paste, input method) and
  the emulator's `PtyWrite` replies only send, so a blocked write (a large paste
  into a program that is not reading) never stalls the UI thread or the reader
  holding the `Term` lock. The thread ends when every sender is gone or the pty
  refuses a write. The reader, on EOF, polls `try_wait` (never a blocking wait
  under the child lock) so an exited shell is reaped at once, not a zombie until
  a reconnect. A thread that fails to spawn kills the shell it would have served.
- **Paste**: `grid::paste_bytes` drops ESC and ETX from the text (xterm's and
  alacritty's rule: pasted text cannot end a bracketed paste with
  `ESC [ 201 ~` or send an interrupt), then wraps it in `ESC [ 200 ~ ... 201 ~`
  when the program asked for bracketed paste, else turns `\r\n` and `\n` into
  `\r`. While an input method holds uncommitted text the key handler writes
  nothing: Enter, Backspace and the rest are the composition's.
- **Selection and the clipboard** (task 2936): a left press starts an
  `alacritty_terminal` `Selection` at the cell under the pointer (the half of
  the cell picks its side): one click a character range (a bare click is
  empty, so it clears the old one), a double click the word around it (the
  emulator's semantic search, its default break characters), a triple click
  the line; dragging with the button held moves its free end, until the button
  comes up (inside the grid or out). The selection is held in grid points, so
  it stays on its text as the view scrolls or output pushes it up. Selected
  cells are marked in the snapshot (`Style::selected`) and painted over with
  the theme's `selection` tint after the backgrounds, before the text. Cmd-C
  (`input::clipboard_key`) puts the selected text on the clipboard
  (`Term::selection_to_string`; nothing when nothing is selected, and a closed
  shell's text can still be copied); Cmd-V reads the clipboard and pastes it
  as `paste` does (macOS GPUI never calls the input handler's `paste` itself).
  No copy-on-select and no auto-copy, as xterm.js on a Mac.
- **Scrollback** (task 2936): the emulator keeps 5000 lines above the screen
  (`pty::SCROLLBACK`, the web's xterm `scrollback`). The snapshot reads the
  rows on screen through the display offset (`grid[Line(row - offset)]`), so
  the accessibility label is what is shown; a cursor scrolled out of view is
  not drawn. The wheel or trackpad (`on_scroll`) adds pixels up to whole 17 px
  lines (`input::wheel_lines`, the remainder carried) and scrolls the view
  (`Scroll::Delta`); on a full-screen program's alternate screen with
  alternate scroll on and no mouse reporting, it is that many `ESC O A` /
  `ESC O B` instead (alacritty's and xterm.js's rule). Shift-PageUp and
  Shift-PageDown page the view (`input::scroll_key`), except on the alternate
  screen, where they go to the program. Any input for the shell (a key, typed
  or composed text, a paste) first scrolls the view back to the newest output
  (xterm.js's scroll-on-input), as does an input method starting a
  composition, which is drawn at the cursor.
- **Font size**: 13 px, the web's `--pty-font-size` default; the web has no
  zoom keys for its terminal, so neither does the app.
- **Mouse reporting** (task 2968; xterm.js's and alacritty's rules):
  `input::mouse_report` is the pure encoder: given `TermMode`, the event
  (press, release, drag, plain motion, wheel up or down), the button (left 0,
  middle 1, right 2), the modifiers (shift +4, alt/option +8, ctrl +16) and the
  0-based cell, the bytes for the program or `None`. `MOUSE_REPORT_CLICK` is
  press and release (and the wheel), `MOUSE_DRAG` adds motion with a button
  held (+32), `MOUSE_MOTION` all motion (no button is 3 + 32 = 35). `SGR_MOUSE`
  is `ESC [ < b ; x ; y M` (`m` for a release, which keeps its button),
  `UTF8_MOUSE` `ESC [ M` then 32+b, 32+x, 32+y as code points (to column or row
  2015), else `ESC [ M` and three bytes 32+b, 32+x, 32+y (a release is button
  3; past column or row 223 nothing is sent). The wheel is 64 / 65, a press
  only, one report per line. In `TerminalView`, while any mouse-mode bit is set
  and Shift is not held, a left, middle or right press, its release (inside the
  grid or out), pointer motion and the wheel go to the program as reports and
  no selection starts or extends (Shift forces the selection, as in xterm.js);
  motion is sent only when the cell changes, and the wheel then reports
  instead of scrolling (`input::wheel` keeps its alternate-scroll rule for
  no mouse mode). A press still takes the keyboard. The drag of a held button
  is as reliable as a div's mouse-move listener: it runs only while hovered.
- **Known gaps**: no Shift-click extend or block
  selection; a drag that leaves the grid stops extending the selection (a
  div's mouse-move listener runs only while it is hovered) and does not
  auto-scroll; the cursor over a wide character is one cell wide; bold does not
  brighten the named colors; a project deleted while its shell lives keeps the
  session (no eviction); prompt Nerd Font icons draw as tofu (the web bundles
  Pure Nerd Font, the app does not); Alt-Shift with a composed Option character
  sends the unshifted key (`ESC 1`), since only an ASCII `key_char` is trusted.
- **Sessions**: a scope (`Scope::Global`, `Scope::Project(id)`) holds a tree of
  panes in `Main`'s `Terminal`, a session each, kept across navigation as the
  web's shells are. Dropping a session kills the shell and reaps it
  (`Session::drop`), and the view kills it on app quit (`on_app_quit`; a quit
  does not drop entities, so without it the shell would wait for the pty's
  hangup).
- **Ended shell**: when the shell exits, `terminal-closed` ("shell closed")
  and `terminal-reconnect` appear above the grid; reconnect starts a fresh
  shell in the same folder (at the default size, then the next layout resizes
  it) and hands the keyboard back to the grid.
- **Accessibility ids**: `terminal-screen` (label `Terminal`, a project's
  tab), `terminal-panel` (label `Terminal`, the docked panel),
  `terminal-grid` (label = the visible text, so loki reads it from `.title`;
  every pane's grid has this id, so loki finds as many as there are panes),
  `terminal-closed`, `terminal-reconnect`, `terminal-error`, and the panes'
  ids below.
- **Panes** (task 2937; the web is `TerminalPage.tsx` over `paneTree.ts`): a
  scope holds several shells in a split tree, as the web's Terminal page does.
  `panes.rs` is `paneTree.ts` without the agent sidebar's grid helpers
  (`canonicalize`, `replace_at_path`, `find_path_to_leaf`, `remove_leaf`,
  `toggle_divider`, `move_leaf`, `split_leaf_at`, `compute_drop_edge`,
  `resolve_drop`, `MIN_PANE_PX` 80, `DEFAULT_RATIO` 1) plus `append_leaf`
  (`+ new shell`), `split_with_new_leaf` (a pane split with a new one second)
  and `sanitize`. A tree is a root split of leaves (a shell each, by id) and
  further splits, each a row (side by side) or a column (stacked) with a ratio
  per child, canonical after every change (no empty split, no split of one, no
  split inside one of its own orientation, so a divider's toggle and its toggle
  back are a round trip). It is `serde` JSON (`{"kind":"leaf","id"}`,
  `{"kind":"split","id","orientation","children":[{"ratio","node"}]}`). Ids are
  minted natively (clock, process, counter; no new dependency).
  - **Pool**: `pool.rs`'s `Panes` per scope is the tree, the shells
    `leaf id -> Entity<TerminalView>` and the leaf that last had the keyboard
    (a press on a pane's grid area or title makes it the active one and gives
    it the keyboard, so the border and the keys agree; a press on the chrome's
    buttons, the grip or a divider stops there and takes the keyboard from no
    one, so closing an unfocused pane leaves it where it was). A shell belongs to its leaf id,
- **Docked panel** (task 2968; the web is `docs/dock.md`'s `terminal` panel):
  `terminal` is a verb, not a screen. `terminal/dock.rs`'s `TerminalPanel`
  (`panel_name` `TerminalPanel`, closable, titled `Terminal` in the shared dock
  tab style, registered in `init` so a saved dock restores it) draws the Global
  scope's panes (`pool::render` with `Scope::Global`, under its own root
  `terminal-panel`; a project tab's root stays `terminal-screen`). `Main::open("terminal")` (the nav row, the switcher) does not
  change `layout.screen`, the nav's highlight or the centre: it reveals the
  panel, added to the right dock (520 px) when no dock holds it, the dock
  opened if it was closed, the panel selected, the Global shells started in
  `workspace_dir()` and the active pane given the keyboard (deferred to the
  next effect cycle, outside the nav panel's own update). The screen's
  `terminal_scope()` is a project's Terminal tab only. A dock saved with the
  panel opens it again and starts its shells with no click (`sync_terminal`
  reads `Main`'s `terminal.panel` flag, refreshed whenever the dock changes: a
  dock dump cannot be read from inside a panel's own update). A `layout.screen`
  of `terminal` saved by an older build opens the dashboard and the panel.
  Closing the panel ends no shell: the Global scope's panes live in `Main`, so
  reopening shows the same pids and text. A project's Terminal tab beside the
  panel is two scopes with their own shells; below their roots both draw
  `terminal-grid`, `terminal-attach` and `terminal-pane-<i>`, so a selector or
  loki query (which cannot scope to a parent) finds the first. The project-tab
  live scripts (`desktop-terminal-live.sh`, `-panes-`, `-select-`) therefore
  refuse to run while `terminal-panel` is on screen (close its tab first), and
  `desktop-terminal-dock-live.sh` refuses while a project's `terminal-screen`
  is.
- **Agent-session attach** (task 2968; the web is `AgentSidebar.tsx` panes over
  `/api/agents/:id/attach`, serve's `bridge_attach`): the header's
  `terminal-attach` ("attach agent") opens `terminal-attach-list`, read off the
  UI thread (it runs `claude agents`): `agents::list_all()` on the Global
  scope, `agents::list_under(<the project's folder>)` on a project's, keeping
  the sessions of kind `background` with a short `id` that passes
  `require_agent_job_id`'s rule (`pty::valid_agent_id`: non-empty, at most 64,
  no leading `-`, `[A-Za-z0-9_-]`). A row is `terminal-attach-<id>`, labelled
  `<id> <name or cwd>`; none shows `terminal-attach-empty` ("no background
  agents"), a failure its text (`terminal-attach-error`), the read
  `terminal-attach-loading`. Choosing a row appends a pane, as `+ new shell`
  does, whose session is `pty::Launch::Attach(id)`: `naru::core::agents::claude_bin()`
  `attach <id>` in `workspace_dir()` with `TERM=xterm-256color`, exactly
  `bridge_attach`'s command (`Session::spawn` takes the `Launch`; the shell is
  `Launch::Shell`). The pane takes the keyboard; its header and
  `terminal-pane-<i>` label read `agent <id>` (`agent <id> (focused)`) in place
  of `shell`. Closing the pane kills only the attach client (the background
  session keeps running); when it exits the banner is `terminal-closed` with
  the web's words ("connection closed — the background session keeps running
  in the folder") and reconnect runs the attach again. Agent panes are
  transient, as the web's agent tabs are: the tree written to
  `layout.panels["terminal-panes"]` has the agent leaves removed (and is
  sanitized), so a relaunch opens shells only.
    never to a place in the tree, so no re-layout (split, move, resize, toggle)
    recreates one. `terminal_view(scope)` is the active pane's shell (else the
    first leaf's); `terminal_views(scope)` every shell in leaf order and
    `terminal_tree(scope)` the tree (tests). New panes start in the scope's
    folder. A scope's first open seeds one pane exactly as before (and checks
    the folder off the UI thread); a shell that will not start leaves the whole
    scope `Unavailable` with its message, one that will not start later shows
    its message in the header.
  - **Screen**: a header (`Terminal`, `terminal-pane-count`, `terminal-new`)
    over the tree drawn as nested flex rows and columns, each child
    `flex-grow = ratio`, `flex-basis = 0`. A pane is a 24 px header (grip,
    `shell`, split right, split down, close) over its grid, with a border in the
    primary colour while it is the active one. `+ new shell` appends a pane to
    the root; split right puts a new pane beside this one (a row in its slot),
    split down below it (a column), each new pane taking the keyboard. Closing
    a pane ends its shell at once (`Session::kill`, not left to the entity's
    drop) and hands the keyboard to the next pane, else the one before; closing
    the last leaves the header alone, and `+ new shell` brings one back.
  - **Drag a pane**: its grip is a GPUI drag (a ghost follows the pointer).
    Over another pane the edge zone is `compute_drop_edge`'s (the centre 40% is
    a reorder or a move, the rest is the nearest of left, right, top, bottom)
    and an edge shows `terminal-drop-indicator` over that half of the pane; the
    drop is `resolve_drop`'s three branches (a split on an edge, a reorder
    within one split, a move across splits). The web's pointer sensor and
    `dnd-kit` are GPUI's `on_drag`, `on_drag_move` and `on_drop`.
  - **Drag a divider**: the web's math. A press records the pointer's position
    along the axis, the two neighbours' ratios and the split's size (measured
    each frame); a move turns the pixel delta into a ratio delta against the
    neighbours' sum, neither under `MIN_PANE_PX`; the ratios are written on
    release. Moves count while the pointer is over the Terminal screen (a
    release anywhere ends the drag), as the Files tab's dividers do. The
    divider's button flips that pair's orientation (`toggle_divider`).
  - **Persistence**: across navigation the tree and its shells live in `Main`,
    so leaving the route and coming back shows the same panes with the same
    shells (same pids) and the keyboard goes back to the active one. Across
    launches the tree's shape is written to `Layout::panels["terminal-panes"]`
    (`{"global": tree, "project:<id>": tree}`) whenever it changes and when a
    scope first opens, through the layout's own `save`; a scope opening on a
    saved tree starts a fresh shell in every leaf (a shell cannot outlive the
    app, and a scope's shells start only when it is opened). A saved tree is
    sanitized first (a ratio that is not positive and finite becomes the
    default, a duplicate or empty leaf id is dropped, the result canonical); one
    that does not parse, or has no panes, opens one pane.
  - **Ids**: `terminal-pane-count` (`1 pane`, `2 panes`), `terminal-new`
    (`+ new shell`); per pane, `<i>` its 0-based position in leaf order:
    `terminal-pane-<i>` (label `shell`, `shell (focused)` for the active one;
    `agent <id>` and `agent <id> (focused)` for an attached agent), `terminal-attach`,
    `terminal-attach-list`, `terminal-attach-<id>`, `terminal-attach-empty`,
    `terminal-attach-error`, `terminal-attach-loading`,
    `terminal-pane-grip-<i>`, `terminal-pane-split-right-<i>`,
    `terminal-pane-split-down-<i>`, `terminal-pane-close-<i>`; per divider
    `terminal-divider-<path>-<i>` and its button `terminal-divider-toggle-<path>-<i>`
    (the path of the split's child indexes from the root, then the divider's
    own index, joined by `-`: the root's first divider is `terminal-divider-0`,
    the first one in the root's first child `terminal-divider-0-0`; a default
    project tab split right has its divider at `0-0`);
    `terminal-drop-indicator` while a pane is dragged over an edge.

`tests/terminal.rs` checks, on a pty with no window, a shell starting in its
folder with `TERM`, `pwd` and `tput cols` right and following a resize, the
emulator's cursor-position reply reaching the shell, dropping the session
killing the shell, and a closed session's wakes; the grid's colors,
attributes, inverse and cursor runs and the 256-color table; the key table
(`key_bytes`, every case above) and `next_resize_frame`'s cases; then in a
headless window: a project tab typing `echo` and seeing it in the grid, the
shell's `pwd` the project's `local_path`, Ctrl-C ending a command, the grid's
size following a window resize and `tput cols` agreeing, the global shell
surviving a trip to a project's tab, a project without a folder showing why,
`exit` then `terminal-closed` then reconnect (a new pid, the old one gone), and
a shutdown (`App::shutdown`, which runs the quit hooks) leaving no shell. It
sets `SHELL=/bin/sh` for its binary. `tests/terminal_select.rs` (task 2936)
checks the click counts (a range, a word with `-` inside it, a line, a bare
click empty, an upward drag across lines), the pointer-to-cell mapping and its
clamping, the snapshot read through the scrollback (the scrolled rows as text,
no cursor out of view, only the selected word marked, the selection kept as
the view moves), the clipboard and scrollback keys, the wheel's carried pixels
and alternate-screen arrows; then in a headless window: `seq 1 300` and a
wheel upward shows `1`, typing returns to the bottom, Shift-PageUp and
Shift-PageDown page, a double click selects `SEL-WORD` and Cmd-C puts it on the
clipboard, and Cmd-V pastes `echo PASTE-$((40+2))` that the shell runs. A dropped window in the headless platform
keeps the view alive through the test window's input handler, so the drop of
`Main` itself is not asserted there. `scripts/desktop-terminal-live.sh`
(macOS, loki, jq, osascript; the running dev app) makes a throwaway project over
a temp folder, opens its Terminal tab and clicks the grid; `echo
NARU-TERM-<pid>-$((20+22))` shows `NARU-TERM-<pid>-42` in `terminal-grid`
within 2 s, `pwd -P` prints the project's `local_path`, shrinking the window
(System Events: loki has no resize) lowers `tput cols`, `exit` shows
`terminal-closed` with the shell process gone from `pgrep -P <app pid>`, and
reconnect starts one that answers. It deletes the project and the folder on
exit and restores the window size. Not part of `desktop-check.sh`.
`scripts/desktop-terminal-select-live.sh` (macOS, loki, jq, pbcopy; the
running dev app) saves the clipboard's text, makes a throwaway project, runs
`seq 1 500` and turns a real wheel upward (`loki wheel`) until `1` is in
`terminal-grid`'s text, types a space and sees the newest output again, puts
`echo PASTE-<pid>` on the clipboard and presses Cmd-V and Return until
`PASTE-<pid>` shows, then double-clicks a printed word (its row from the
label, the 17 pt line, the cell width from the grid's width over `tput cols`)
and presses Cmd-C until `pbpaste` is that word. It deletes the project and puts
the clipboard's text back on exit (only text: a clipboard holding an image or
files saves as empty and is not restored). Not part of `desktop-check.sh`.

`tests/terminal_panes.rs` checks the pure tree (the canonicalize rules, the
divider toggle round trip, removal, a move across splits, a split at every edge
including a sibling dropped on a later and an earlier sibling, the drop zones,
`resolve_drop`'s branches, a new leaf beside and below, the JSON round trip,
`sanitize` on a damaged tree), then in a headless window: a project tab
starting with one pane, split right making two distinct live shells side by
side with the second holding the keyboard, typing reaching only the focused
pane's shell, a click moving the keyboard; split down stacking and `+ new
shell` appending; an exported variable surviving a trip to the Board tab with
the same pids and the keyboard back on its pane; close ending the shell
(`kill -0` fails), the keyboard moving to the neighbour, the last close leaving
no grid and `+ new shell` bringing one back; the tree in the layout file after
a split, a saved shape (a row with ratios 1 and 3) opening with a fresh shell
per pane, a damaged or hollow one opening a single pane; a divider dragged
changing the neighbours' ratios, keeping the floor and saving on release, its
button flipping the pair and back, and a pane dragged by its grip onto another's
bottom edge showing the indicator and splitting with both shells alive.
`scripts/desktop-terminal-panes-live.sh` (macOS, loki, jq; the running dev app)
makes a throwaway project, opens its Terminal tab (one `terminal-grid`, one more
shell process under the app), clicks `terminal-pane-split-right-0` (two grids,
one more shell, `2 panes`), runs `export NARUX=<pid>` in the second pane, goes to
the Board tab and back (still two grids, the same shell count, `echo GOT-$NARUX-END`
prints `GOT-<pid>-END`: the same shell survived) and closes the second pane
(one grid, one shell fewer). It deletes the project and the folder on exit. Not
part of `desktop-check.sh`.

The three live scripts together are the parity ledger's terminal row (task
2938: all three exited 0 run back to back against one dev app, 2026-11-20).

### Look (task 2952)

The Terminal takes the web's xterm theme (`PtyTerminal.tsx` `xtermTheme()`):
background `--bg`, foreground `--text`, cursor `--cyan`, selection cyan .3,
from the live theme; the 16 ANSI colours are xterm.js's own defaults
(`terminal::grid::NAMED`), which the web does not override; the face is the
theme's mono at `--pty-font-size` (13px) with the .4rem screen padding. The
pane is the web's `.agent-sidebar-pane`: a `--surface` card with the `--ring`
line, a mono muted header tinted `--violet-dim` over a `--violet-edge` rule.

### Not ported

- **Phone tier**: the web's phone-tier terminal sizing (phone is out of scope).
- The Known gaps above: Shift-click extend and block
  selection, drag auto-scroll, the bundled Nerd Font, bold brightening.

## Tests

Headless tests use GPUI's `TestAppContext`; because the data thread is a real
`tests/terminal_mouse.rs` (task 2968) feeds a headless window a program that
turns on SGR all-motion reporting (`printf '\033[?1003h\033[?1006h'; cat`) and
asserts the tty echoes `^[[<0;x;yM` then `m` for a click, `<2;` for the right
button, two `<64;` for a two-line wheel, one `<35;` for three moves inside one
cell, a Shift double click selecting the word with no new report, and with the
mode off the same double click selecting; the encoder's table (each mode, each
encoding, modifiers, the plain and UTF-8 limits) is `input.rs`'s unit tests.
`tests/terminal_attach.rs` (alone in its binary: it sets `NARU_CLAUDE_BIN` to a
stub that answers `agents --json` with one background row and `attach <id>` with
`ATTACHED <id>` then `exec cat`) clicks `terminal-attach`, sees
`terminal-attach-job123`, chooses it, and asserts the pane title `agent job123`,
`ATTACHED job123` in its grid, typing echoed, the saved tree holding the shell's
leaf only, Ctrl-D then the closed banner and reconnect, closing ending only the
stub (`kill -0`), and a project with no session showing
`terminal-attach-empty`. `tests/terminal_dock.rs` asserts `nav-terminal`
revealing the panel with the screen and `layout.screen` unchanged and the
panel's shell answering, close and reopen keeping the pid and text, a project's
Terminal tab beside the panel with two shells, the dock with the panel
round-tripping through the layout file (a relaunch restores it and starts the
shells), and an older `terminal` screen opening the dashboard and the panel.
`scripts/desktop-terminal-dock-live.sh` (macOS, loki, jq; the running dev app
started with `NARU_CLAUDE_BIN` set to the stub `--stub <path>` writes, verified
by `ps eww`) clicks `nav-terminal` (the panel beside an unchanged
`screen-title`, a marker echoed in its grid), turns on SGR mouse mode and
clicks the grid (a `^[[<0;x;yM` line shows), then attaches the stub's agent
(`terminal-attach` then `terminal-attach-<id>`, `terminal-pane-1` reading
`agent <id> (focused)`, `ATTACHED <id>`) and closes the pane. Not part of
`desktop-check.sh`. The scaffold live script's `nav-terminal` check now
asserts the same reveal (and waits up to 3 s for `files-screen`: the AX tree's
first read after the panel lands can miss the centre). Task 2968: all five
terminal live scripts (`-dock-`, `terminal`, `-panes-`, `-select-`, the
scaffold) passed at 1440x900 against one dev app with the stub, 2026-11-21.

thread, each calls `cx.executor().allow_parking()` first, and a test that
waits for data polls `run_until_parked` against a deadline. `tests/data.rs`
is the only test in its binary because it sets `NARU_DB` for the process.
`tests/kb.rs` is alone in its binary too (it sets `NARU_KB_DIR`), and so is `tests/library.rs` (`HOME`, `NARU_HOME`, `NARU_SERVE_URL`), `tests/workflows.rs` (`NARU_HOME`, `NARU_SERVE_URL`), `tests/watcher.rs` sets `NARU_CLAUDE_BIN` for its binary and drives its 5 s poll with `advance_clock`, and the
inbox tests drive the dwell with `advance_clock`. `tests/live.rs` runs against one loopback stub that is both serve (HTTP) and
naru-audio (a WebSocket), and drives the 1.5 s poll (and Ambient's 1 s one) with `advance_clock`.
`tests/shell.rs`, `tests/board.rs`, `tests/artifacts.rs`, `tests/settings.rs`, `tests/prefs.rs`, `tests/library.rs`, `tests/workflows.rs`,
`tests/inbox.rs`, `tests/kb.rs`, `tests/live.rs` and `tests/watcher.rs` find elements by the ids above (as GPUI debug selectors, set
beside each AX id) and clicks and types through the test platform.
