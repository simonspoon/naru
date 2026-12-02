# Dock (mesa task 1567)

The desktop tiers' panel layout. The left nav stays on the left (collapsible as
before) and is itself a **dock zone** (mesa task 1574, below); everything else
is a **dockable panel** with a tab header and a grip. Frontend-only: no CLI, API
or Rust surface.

| Panel | Content |
|---|---|
| `main` | the routed page (`<main>{page}</main>`) |
| `chat` | the live conversation: head, transcript, composer |
| `board` | the live whiteboard (`LiveBoardPanel`), or "No whiteboard yet" |
| `agents` | `AgentSidebar` with its `docked` prop: the card list alone (naru task 2313, "Agent tabs" below) |
| `terminal` | the global `TerminalPage` |
| `workflows` | `WorkflowsPanel`: every workflow across all projects (naru task 3074); a row, or creating one, opens that workflow in its own tab (naru task 3091, "Workflow tabs" below); the list is mounted only while visible (a saved layout naming the old `diagrams` id is renamed on load) |
| `watcher` | `AgentWatcherView` (the Agent watcher timeline; polls only while the panel is visible; starts closed in every preset) |
| `projects` | `ProjectsPanel`: the project tree with task counts (naru task 2808, [`projects-panel.md`](projects-panel.md)); starts closed in every preset |
| `inbox` | `InboxView` with its New / Read / Archived tabs switching in place (naru task 3035, "Inbox panel" below); mounted only while visible; starts closed in every preset |
| `ambient` | `AmbientView`: what the ambient listener heard (naru task 3036, "Ambient panel" below); mounted only while visible; starts closed in every preset |
| `kb` | `KbView`, titled "Knowledge base": the open note is the panel's own state (naru task 3037, "Knowledge base panel" below); mounted only while visible; starts closed in every preset |
| `workflows-all` | `WorkflowsOverview`, titled "All workflows": every workflow across all projects (naru task 3038, "All workflows panel" below); mounted only while visible; starts closed in every preset |
| `library` | `LibraryView`, titled "Library": its tab and open script run are the panel's own state (naru task 3039, "Library panel" below); mounted only while visible; starts closed in every preset |
| `settings` | `SettingsView`, titled "Settings": its tab is the panel's own state (naru task 3040, "Settings panel" below); mounted only while visible; starts closed in every preset |
| `project:<id>` | `ProjectTasksPage` for one project, opened by any project route (naru task 3073, "Project tabs" below); transient |
| `workflow:<id>` | `WorkflowBuilderView` for one workflow, opened from either Workflows panel (naru task 3091, "Workflow tabs" below); transient |
| `mic` | `MicPanel`, titled "Mic": the microphone, its level and the page's input gain (naru task 3078, "Mic panel" below); mounted only while visible; starts closed in every preset; in a preset's own arrangement it first opens directly above Chat (a layout saved before it existed, or one without Chat, opens it on the right) |
| `mark` | `OrbPanel`, titled "Mark": the animated mark with its live state and skin, a second instance of the nav orb's view (naru task 3171, "Mark panel" below); mounted only while visible; starts closed in every preset; a first reveal opens it on the right |
| `panels` | `PanelsPanel`, titled "Panels": every panel in one grouped, filterable list (naru task 3172, "Panels panel" below); mounted only while visible; starts closed in every preset; a first reveal opens it on the right |
| `audio` | `AudioAdminPanel` (naru task 2676): naru-audio's own admin page (`<daemon>/admin`) in an iframe; Naru rebuilds none of it. Starts closed in every preset; reopen it from the `⋯` menu. See "Audio panel" below |

The nav's live orb is **not** a panel (naru task 1798; it was one, `orb`, from mesa
task 1574): see "The nav's orb" below. The `mark` panel (naru task 3171) is a separate, dockable view of the same mark. Each panel appears at most once, except a multi-instance kind (Terminal, below). The phone tier (`usePhoneTier()`) is **not**
docked and keeps its drawers, tab bar and the old live aside unchanged.

## Edge zones (naru tasks 3131, 3132)

VS Code's side bars and panel: around the split tree (the **centre**) sit
three zones, **left**, **right** and **bottom** — left spans the full height,
bottom spans under the centre and the right zone. Each zone is its own **split
tree** of tab groups, the same `SplitNode<'group'>` the centre uses, held in
`DockState.zoneTrees[side]` (naru task 3132; before it a zone was one tab
stack). A zone's groups live in `groups` like the centre's, under ids
starting `zone:<side>` (`zone:<side>` itself, then `zone:<side>:<n>` for each
split-off group; `zoneOfGroup` maps one back to its zone), so close/reopen,
the `⋯` menu, instances, plugins and the `open*Panel` helpers treat a zoned
panel like any other; a zone with no panel has no group. The tree helpers act
on a named tree (`treeOf(state, 'center' | side)`): `dropPanel`,
`withoutPanel` and `setRatios` split, prune and resize whichever tree the
target group is in. `DockState.zones` holds each zone's fold and size (px; width for
a side, height for the bottom; clamped 160–1200; a missing entry is open at
320 / 380 / 260), `DockState.folded` the zones fold-all folded.

- **Docking and splitting.** Inside an open zone everything works as in the
  centre: a tab dropped on a zone group's edge splits it left/right/top/bottom
  (nested splits too), its middle stacks it as a tab, the dividers between a
  zone's groups drag to resize, and a tab drags between zone groups, between
  zones and to or from the centre. A panel dropped on a zone's strip (folded or
  empty), or reopened into it, joins the zone's first group in front, an empty
  zone getting a one-group tree (`dockToZone`). With every centre group gone the centre lists the
  closed panels and takes a dropped one (`dockToCenter`).
- **Folding.** An open zone's first group ends its tab strip with the zone's
  fold button showing its chord. Folding hides the whole zone, every group of
  it; unfolding brings back the same splits, ratios and front tabs (the tree is
  untouched by a fold). A folded or empty zone is an **icon strip** (44px wide
  at the sides, 40px high at the bottom): one icon per panel across all its
  groups in tree order (`RAIL_GLYPH`, else the label's initial), each group's
  front one lit, and the zone's name and chord. An icon click
  opens the zone with that panel in front; clicking the front icon of an open
  zone's strip folds it (`zoneIconClick`). A panel in a folded zone is not
  visible (`isVisible`), so it is parked like a background tab; any reveal of
  it (a board push, a route verb, an agent card, the menu) unfolds its zone.
- **Shortcuts** are keymap actions (rebindable in Settings, `docs/keyboard.md`):
  `dock-left` ⌘/Ctrl+B, `dock-right` ⌘/Ctrl+Shift+B, `dock-bottom` ⌘/Ctrl+`
  (Ctrl on a Mac: Cmd+` is the system's), each folding or unfolding its zone
  (an empty zone does nothing), and `dock-fold-all` ⌘/Ctrl+J, which folds every
  open zone for full-screen content and on the next press reopens exactly
  those (`foldAll`). No Alt chord: macOS Option rewrites `KeyboardEvent.key`. A
  key a surface already handled (`defaultPrevented`, e.g. CodeMirror) or one
  xterm sent to the shell is left alone, and no fold — strip, button or key —
  hides a board holding unsent ink (`guardLocked`).
- **Resizing.** The zone's edge toward the centre drags its size. The centre
  always keeps at least 240px wide and 160px high (`CENTER_MIN_WIDTH`,
  `CENTER_MIN_HEIGHT`, naru task 3133): when the open zones would leave it
  less (a narrow window, or a layout saved on a wider monitor), they are
  *shown* smaller — the side zones in proportion to their sizes, the bottom
  zone alone — without changing their saved sizes, so a wider window shows
  them at those sizes again (`fitZones`). A drag stops where the centre would
  go under its minimum (`zoneMaxSize`). Every zone edge and every split
  divider (centre and zones) is a focusable `separator`: Tab reaches it and
  the Arrow keys along its axis move it 16px (`RESIZE_STEP_PX`; a split keeps
  the drag's 80px pane floor). A zone edge reports its shown size in px as
  `aria-valuenow`, between `ZONE_MIN_SIZE` and the most it may take; a
  divider reports its first neighbour's percent share of the pair (0–100).
- **Persistence.** Zones, their trees, sizes and folds are part of the
  layout's state in `naru-dock-layouts`; a layout saved before them loads with
  empty, open zones, and one saved in the 3131 one-stack shape (a `zone:<side>`
  group, no `zoneTrees`) loads as that zone holding a one-group tree with the
  same tabs (`parseState`; no store version bump). A leaf named in two trees
  rejects the layout; a leaf in the wrong tree or without a group is pruned. A closed zoned panel's `lastSpot` is `{zone}` and it reopens there.
- **The Dock layout.** A fourth built-in, `dock`, follows the mockup
  (`~/.naru/mockups/dock-panels/`): Main alone in the centre, Agents in the
  right zone, Chat, Whiteboard and Terminal stacked in the bottom zone, the left
  zone empty; Mic first opens in the bottom zone. It is the default for a fresh
  store. A store saved before it (v1/v2) gains it once, last in the switcher
  and not active, and is rewritten as v3; from v3 a deleted Dock stays deleted.

The left **nav** (the Sidebar, its orb and its own nav zone) is unchanged and
is not itself a panel; the Projects panel is the dockable project tree.

## Multi-instance panels (naru task 3071)

A kind in `MULTI_INSTANCE_PANELS` (`dockLayout.ts`; only `terminal` so far)
may be open more than once. Its own id is the first instance; each further one
is `<kind>:<n>` with n >= 2 (`terminal:2`), titled "Terminal 2". While the kind
is open, the `⋯` menu lists its next instance after the closed panels
(`newInstancePanels`: the smallest free n), opened by a click or dragged where
it should go like any row; with the kind closed, the menu reopens the kind
itself as before, and `#/terminal` still reveals the first instance. An
instance drags, docks, stacks and goes into the nav like any panel and is
saved in the layout, so the arrangement survives a reload (the shells, as for
the first Terminal, are fresh after one). A close forgets it: no last spot,
never listed as closed, and its number is free again. Each instance is a
`TerminalPage` with its own global shell (`instance` prop, scoped by the panel
id in `lib/terminalShells.ts`); one leaving the dock — its × or a layout switch
— takes its shell with it (`closeTerminalInstance`). Another kind opts in by
joining the list and rendering one body per `panelInstances(state, kind)`.

## The nav is hidden by default on the desktop tiers (naru task 2805)

On the dock tiers the left nav is either fully shown or not rendered at all —
no rail, no handle; the dock area takes the full width. Hidden is the default
and persists per browser (`navHidden.ts`, key `naru-nav-shown`; only the
literal `shown` shows it). `App` reads one flag, `navOff` (`navHidden` on the
dock tiers, the phone drawer's `navCollapsed` otherwise), everywhere it used
`navCollapsed`: `isVisible`/`revealNeedsNav`, the orb, `reveal`, LiveHub's
collapse/expand-sidebars, the « toggle and the palette's Show/Hide sidebar
command. The `Sidebar` is not mounted while hidden, so its polls stop; the
header carries the project switcher, the Inbox link with its unread badge, the
"Go to ⌘K" hint and — nav hidden — the compact Ambient badge (`AmbientBadge`,
shared with the nav). The rail code (`NavRail`, `.has-rail`) is kept but
unreachable on the dock tiers. A panel docked in the nav is parked (not
mounted) until the nav is shown or the panel is revealed. The phone tier is
unchanged, and crossing tiers leaves the desktop preference alone.

## The nav zone and the rail (mesa task 1574)

`DockState.nav` is an ordered stack of panels docked into the left nav, above
its links, outside the split tree; a panel is in a group **or** in `nav`.
Presets leave it empty. Each nav item has a grip (drag it out), a label and a close; dropping a dragged
panel on the zone (`NavZone`, `components/NavDock.tsx`) inserts it where the
cyan line shows (`dockToNav`); an empty zone takes no room until a drag starts.
Any panel may be docked there. A panel in a collapsed nav is not mounted, so it
counts as hidden (`isVisible(state, panel, navCollapsed)`), and revealing one expands the nav — only then
(`revealNeedsNav`): a board push or route change on any other panel never
re-expands a nav the person collapsed.

There is no Panels list in the nav: the header `⋯` menu (see Close / reopen)
is the one place that lists panels. It replaces the old top-right chat and
whiteboard toggles, which are no longer rendered when docked (the phone tier
keeps them).

Collapsing the nav leaves a slim **rail**: the expand handle, the dashboard (⌂)
and inbox (✉, with its unread count) links, a separator, and one icon per
panel (dotted when open; a click reveals it). Panels docked in a collapsed nav
are parked, not shown. The orb is hidden in the rail (no mini variant).

## The nav's orb (naru task 1798)

A permanent, fixed element at the top of the expanded nav, under the collapse
arrow and above the nav links: the animated mark over its state-coloured glow
(`LiveOrb.tsx`'s `OrbPanel`), with no title bar, grip or close, and no part of
the dock state — it cannot be moved, closed or listed in the `⋯` menu. Its
mic / pause / sound buttons stay in the page header (`OrbHeaderControls`).
`NavOrb` (`components/NavDock.tsx`) is only a mount point for the stable
`nav-orb` host (`dockHosts`); `LiveHub` (mounted once, in the header) owns the
mic level, playback level and indicator state and portals the orb into that
host while the nav is expanded, so closing Chat stops nothing. Collapsing the
nav unmounts the orb's view (only the host stays stable) and expanding mounts
it afresh; the state is LiveHub's, so nothing of the conversation restarts. The phone tier has no dock, no nav
orb, and keeps its floating orb.

Settings → Appearance → **Mark** can turn it off (naru task 2607, the
`nav-mark` appearance key, `docs/config.md`): then neither `NavOrb` nor the
portal is rendered, exactly as in a collapsed nav, so the mark's rAF loop is
not running and the nav links sit directly under the collapse arrow.

The same mark is also a dockable panel (see "Mark panel", naru task 3171).

## Mark panel (naru task 3171)

A base panel `mark` (label "Mark", rail glyph ✺) showing the animated Naru mark
over its state-coloured glow, dockable anywhere like any other panel. It is a
second `OrbPanel` instance: `LiveHub` portals it into `hostFor('mark')` only
while the panel is visible (`LiveDock.markVisible`), so no animation loop runs
while it is closed; the mic level and indicator state stay `LiveHub`'s. The
mark is capped at 360px and centred in its slot.

Open it from the `⋯` panels menu, the rail (✺) or the command palette (a
"Mark" PANEL row, docked tiers only). It is in no preset, so the first reveal
appends it at the root's right, and later ones return it to its last spot. The
phone tier has no dock and no Mark panel. Saved layouts from before load
unchanged, with no Mark panel.

It is independent of the `nav-mark` appearance setting, which keeps governing
only the sidebar's corner orb until the old sidebar is removed, then is
retired.

No default keyboard shortcut: Cmd+M is macOS minimize and cannot be reliably
captured; none was assigned.

## Panels panel (naru task 3172)

A base panel `panels` (label "Panels", rail glyph ☷): one list of every dock
panel, so the old sidebar's link list has a dockable successor. `PanelsPanel`
is portalled into `hostFor('panels')` by `App` only while the panel is visible.
The model is `panelsList.ts` (pure, unit-tested): built from `PANEL_IDS`
(`panelEntries`) plus the installed plugins' panels (`dockPanelEntries`), never
a hand copy of the sidebar, so a panel added to `PANEL_IDS` appears here
unchanged (an id no group names lands in "Plugins": none is ever dropped).
`panels` itself is not listed.

Groups, in order, with an empty group's heading omitted:

| Group | Rows |
|---|---|
| Work | Inbox, Projects, **Tasks**, Dashboard |
| Agents | Agents, Terminal, Agent watcher, Workflows, All workflows, Chat |
| Knowledge | Knowledge base, Library, Whiteboard (`board`), Ambient |
| System | Mark, Mic, Audio, Settings |
| Plugins | every plugin panel but the dashboard |

The mapping decisions: no `tasks` base panel exists, so **Tasks is the `main`
panel** (the task views the project tabs use), listed under that name and
revealed as `main`. **Dashboard is the CC plugin's panel** (`plugin:cc-dashboard`,
labelled by its manifest title), shown in Work only while that plugin is
installed.

Each row is a button: icon, label (ellipsised), a badge and a green dot when
the panel is showing (`isVisible`). Badges: the Inbox's unread count when > 0,
the Terminal's open-instance count when 2 or more. A click calls `reveal`:
it opens a closed panel or brings an open one forward, never closes. The row
of the **focused** panel is a cyan-bordered pill with `aria-current`. The dock
has no focus state of its own, so `App` keeps view-state (not in the saved
layout): the group that last took `focusin` or a pointer down inside the dock
area, ignoring the Panels panel itself, and a row click moves it to the group
now holding the revealed panel; the row is that group's active tab.

The "Filter panels" box narrows rows by label (case-insensitive substring) and
drops a heading left with none; an empty result reads "No panels match "x"".
Esc clears it, Enter opens the first visible row, `/` focuses it while the
panel is visible and not typing elsewhere (`shouldIgnoreShortcut`).

Shortcut: `dock-panels`, default **Cmd/Ctrl+P**, rebindable
(`keymap.ts` / `config::KEYMAP_ACTIONS`, `docs/keyboard.md`). It reveals the
panel and focuses its filter, on the docked tiers. The keymap layer already
`preventDefault`s browser chords (Mod+b, Mod+j), so Print is suppressed the
same way. The Files tab's own Cmd/Ctrl+P (Go to file) keeps the chord while it
can claim it: its `document` listener runs first and prevents default, and this
one stands down on `defaultPrevented`; where the Files tab lets the chord
pass, Cmd/Ctrl+P opens Panels. There is also a "Panels" PANEL row in
the command palette (docked tiers only). Saved layouts from before load
unchanged, with no Panels panel; the phone tier has none.

## Agent tabs (naru task 2313)

Docked, the Agents panel is only its card list, always expanded: no auto-tile
chip, no collapsible "Agents n" rail header, no in-panel pane tree. A card
click opens that agent as its **own tab**, `agent:<pane id>` (the pane id the
card always minted: a job id, a `run:` id or a child pane id), in the Agents
panel's group, right after Agents and any agent tabs already beside it, in
front (`openAgentPanel`); with Agents in the nav or closed it goes on the
root's right. Clicking the card again only brings that tab forward, so a card
never opens twice. The tab's title is the pane's label cut to 24 characters,
fixed when it opens (`DockState.labels`); the body is the phone tier's solo
pane (agent: term/chat toggle; run; child) with its full label, rendered by
`AgentSidebar` into the tab's host. An agent tab drags and docks like any
panel, but is transient: never in `PANEL_IDS` (not in the `⋯` menu or the
rail), a close records no last spot and hands the front back to the tab on its
left, and `parseState` drops it, so a reload starts without it (as the old
pane tree did). A tab leaving the dock, by its × or a layout switch, releases
its pooled terminal. Auto tile is gone from the docked panel (each agent is
one click away as a tab); the phone tier's drawer keeps it and its pane tree.

## Custom panel tabs (naru task 2613)

A Library row of kind `panel` opens from its row ("open as panel", docked tiers
only) as a tab `panel:<itemKey>` (`panel:id:7`, `panel:builtin:project-stats`),
on the root's right and in front (`openCustomPanel`; opening again only brings
it forward). Its title is the manifest's `title`, else the item name, cut to 24
characters, fixed when it opens. Like an agent tab it is transient: never in
`PANEL_IDS` (not in the `⋯` menu or the rail), a close records no spot, and
`parseState` drops it, so a reload starts without it. It drags and docks like
any panel; the host is `dock-host-panel`. The body is `CustomPanel`
(`components/CustomPanel.tsx`): a permission prompt, then a sandboxed iframe —
see [`custom-panels.md`](custom-panels.md). Moving the tab between groups
reparents the iframe, which reloads it.

## Plugin panel tabs (naru task 3024)

A plugin with a `ui.panel` gets the panel `plugin:<id>` (`plugin:cc-dashboard`),
titled by the manifest's `ui.panel.title` (`docs/plugins.md` section 5). Unlike
`agent:` and `panel:` it is **not** transient: it names a stable installed
thing, so it is listed in the `⋯` menu and the "every panel is closed" list
after the built-ins (`closedPanels(state, plugins)`), a close remembers its
spot (`lastSpot`), and `parseState` keeps it, so it survives a reload. `PANEL_IDS`
stays the fixed built-in list and the rail's panel buttons are built-ins only (its page icons do include plugin pages). The entries come
from the shared plugin list (`pluginStore.ts`, one poller of `GET /api/plugins`);
`PluginDockSync` runs `applyPluginPanelsToStore` on every answer, which drops a
tab, nav entry and last spot whose plugin is gone from **every** saved layout and
writes each panel title into `labels` (the label is the plugin id until then). It
does nothing before the first answer, so a saved tab is never dropped for want
of the list. The slot body is `PluginShell` with `surface: "panel"`
(`components/PluginShell.tsx`), portalled into `dock-host-plugin`; the phone tier
has no dock and shows the plugin's page instead. Moving the tab between groups
reparents the iframe, which reloads it.

A plugin whose nav page also has a panel (`NavRow.panel`, naru task 3033: the
Dashboard is the first) is opened from the nav as that panel on the docked
tiers: its sidebar row and rail icon call `revealPanel(plugin:<id>)` instead of
following the link (a modified click still follows the `href` to the page,
and the rail icon is marked `open` like a built-in's). The phone tier, with no
dock, keeps the link; the Go to palette's Dashboard entry does the same. This is the pattern for turning a main page into a
dockable panel one at a time.

## Project tabs (naru task 3073)

On the dock tiers opening a project no longer replaces the Main panel's page:
every project route (`#/projects/<id>` and each of its views, tasks, workflows,
create-task — `projectTabs.ts::projectPageRoute`) opens that project as its own
tab, `project:<id>`, in Main's group right after Main and any project tabs
already there, in front (`openProjectPanel`; with Main in the nav or closed it
goes on the root's right). Opening an open project only brings its tab
forward, so a project never opens twice. The tab shows the project's name cut
to 25 characters with an ellipsis (`projectTabLabel`); its hover title has the
full name (`panelFullLabel`), and the label follows a rename
(`applyProjectNames`, on every project-list poll). Like an agent tab it is
transient: never in `PANEL_IDS` (not in the `⋯` menu or the rail), a close
records no spot and hands the front to the tab on its left, and `parseState`
drops it — a reload reopens only the project the address is on. It drags,
splits and stacks like any panel, so two projects can sit side by side.

The address stays the router. A tab shows the last project address it was on
(App's `projectTabHashes`), so its own links and views move it, not Main.
Bringing a project tab forward (a click, or the tab left in front by a close)
puts the address on that tab's view; bringing Main forward puts Main's address
back; closing the tab the address is on replaces the address with Main's
without bringing Main on screen — a closed Main stays closed (naru task 3091;
before, the route effect revealed it, showing whatever page it last had). Main
keeps the latest address that is a Main page (`useMainHash`: never a project
view, a panel verb or `#/live`), or "Select a project." when the page loaded
on a project and has been on no Main page since. A tab body is mounted only
while shown, and only the tab the address is on takes the create-task `a` key
(`keysActive`). A project tab docked in the nav does not move the address. The
phone tier, with no dock, keeps the project page in main.

## Workflow tabs (naru task 3091)

A workflow opened from the `workflows` or `workflows-all` panel (a row link, its
update badge, or creating one there) opens in its own tab, `workflow:<id>`,
titled with the workflow's name as it was opened — never in Main, never in its
project's tab (`WorkflowsOverview`'s `onOpen`; a modified click keeps the
link's own navigation). It joins the opening panel's group right after it and
any workflow tabs already there, in front (`openWorkflowPanel`; with that panel
in the nav or closed it goes on the root's right). Opening an open workflow
only brings its tab forward, so a workflow never opens twice; several can be
open at once. Its "← workflows" closes the tab and reveals the panel it was
opened from (`onBack`); deleting the workflow closes it. Transient like a
project tab: never in `PANEL_IDS`, a close records no spot, and `parseState`
drops it. The tab's builder stays mounted while the tab is open, so switching
tabs keeps the canvas. It does not touch the address. Workflow routes
(`#/workflows/<id>`, `#/projects/<id>/workflows/<id>`) are unchanged: links
elsewhere (a project's Workflows view, the Library) still open the builder
where they did. The phone tier has no dock and keeps the routes.

## Inbox panel (naru task 3035)

The global Inbox is the first core page with sub-routes to become a built-in
panel. On the dock tiers `#/inbox`, `#/inbox/read` and `#/inbox/archived` are
panel verbs (`panelVerb` in `dockLayout.ts`): each reveals the `inbox` panel on
the sub-view it names (`inboxFilterFromPath`) and the hash goes back to where
the person was, so the sidebar row, the rail's ✉ icon (it stands for the panel,
which the rail's panel list leaves out), the header Inbox link, the Go to
palette's Inbox entry and `naru live navigate '#/inbox'` all open the panel.
Inside it the tabs switch the view in App state (`InboxView`'s `onFilter`)
instead of moving the address; links that leave the inbox (a project, a task)
still navigate main. The panel is mounted only while visible, so a hidden one
neither polls nor publishes its live context. The phone tier, with no dock,
keeps the page. Library and Settings follow this shape.

## Ambient panel (naru task 3036)

The Ambient page (`AmbientView`, docs/live.md "The Ambient view") is the
built-in `ambient` panel on the dock tiers. `#/ambient` is a panel verb, so
everything that links there — the nav's "Listening" badge (full and compact),
the header's compact badge while the nav is hidden, the Go to palette's
Ambient entry — reveals the panel and the hash goes back; a badge is marked
active while the panel is visible. The collapsed rail shows it as ≋ like any
other panel. Mounted only while visible, so a hidden panel does not poll the
log. The phone tier, with no dock, keeps the page.

## Knowledge base panel (naru task 3037)

The Knowledge base page (`KbView`, docs/kb.md) is the built-in `kb` panel on
the dock tiers. `#/kb` and every `#/kb/<note path>` are panel verbs, so the
nav row, the Go to palette's entry and any link to a note reveal the panel —
on its front page, or on the note the hash names — and the hash goes back.
The open note is the panel's own state: inside it, a plain click on a note,
a source of an Ask answer, a duplicate or the back link (`kb-back`) switches
in place (`kbFilter.ts::kbLinkTarget`) and the app's address never moves; a
modified click still follows the href, and links that leave the knowledge
base (a session) navigate main as before. The Ask box and the duplicates and
merge views work in the panel. The collapsed rail shows it as ❖. Mounted only
while visible. The phone tier, with no dock, keeps the page.

## All workflows panel (naru task 3038)

The global Workflows overview (`WorkflowsOverview`, `#/workflows`) is the
built-in `workflows-all` panel on the dock tiers, titled "All workflows". It is
a separate panel from `workflows`, which lists the same workflows (naru task
3074; it used to show only the current project's) but opens them in place; the
two were not merged. `#/workflows` is a
panel verb, so the nav row, the Go to palette's Workflows entry and the `⋯`
menu reveal the panel and the hash goes back. Opening a workflow from it (a
row, or creating one) opens it in its own tab beside the panel ("Workflow tabs"
above, naru task 3091), while the panel stays open. The collapsed rail shows it as ◈. Mounted only while visible, so a hidden
panel does not poll the list. The phone tier, with no dock, keeps the page.

## Library panel (naru task 3039)

The Library (`LibraryView`, `#/library`) is the built-in `library` panel on the
dock tiers, titled "Library". Every Library address is a panel verb:
`#/library`, `#/library/scripts`, `#/library/workflows`,
`#/library/scripts/runs/<id>` and the retired `#/scripts[/runs/<id>]` each
reveal the panel on the tab or run the hash names (`libraryTab.ts::libraryPanelRoute`)
and the hash goes back, so the nav row, the Go to palette's Library and Scripts
entries and the `⋯` menu open it. The tab and the open run are panel state:
inside the panel a tab, starting or closing a run, or a plain click on a run
chip switches in place (`LibraryView` `onRoute`, `libraryLinkTarget`) and the
app hash never moves; a modified click follows the href, and links that leave
the Library (a workflow) navigate main as before. "Open as panel" on a
panel-kind row opens its custom tab from inside the panel. The collapsed rail
shows it as ▤. Mounted only while visible. The phone tier, with no dock, keeps
the page (and the `#/scripts` redirect), without "open as panel".

## Settings panel (naru task 3040)

The global Settings page (`SettingsView`, `#/settings`, the `~/.mesa/config.json`
editor) is the built-in `settings` panel on the dock tiers, titled "Settings".
`#/settings` and every `#/settings/<tab>` are panel verbs
(`settingsTab.ts::isSettingsPath`): each reveals the panel on the tab the hash
names (`settingsTabFromPath`) and the hash goes back, so the nav footer's
Settings row, the Go to palette's Settings entry and the `⋯` menu open it. The
tab is panel state: the strip switches in place (`SettingsView` `onTab`) and
the app hash never moves. A project's own settings tab
(`#/projects/<id>/settings`) is not part of it and stays a project tab. The
collapsed rail shows it as ⚙. Mounted only while visible, and never at the same
time as the page, so its voice and keyboard sections run once. Recording a
chord on the Keyboard tab holds the keyboard only while the person stays in
Settings: a key or a press outside `.settings-page` (another panel) cancels the
recording and goes where it was aimed. The phone tier, with no dock, keeps the
page.

## Mic panel (naru task 3078)

An audio debugger: while the person speaks it shows whether Naru hears them
clearly. `MicPanel` (`components/MicPanel.tsx`, logic in `micGain.ts`) shows
the device in use (a picker over the same choice as the header's chooser,
`liveDevices.ts`; a pick in either is the other's too, through the
`naru-mic-input` window event), a Voice pill lit at the conversation VAD's
onset level, a level meter over -60..0 dBFS of RMS with Too quiet / Good /
Loud zones (Good is 55-82% of the width) and a peak mark that holds 1.5 s,
a Gain slider (0-300%, 100% = unchanged, double-click resets) and a clip
light (a sample at 0.99 of full scale or more, held 1.5 s).

The gain is the page's, not the operating system's: every browser capture
path in `LiveHub.tsx` (`openPcmCapture`, which both server capture paths
share, and the barge-in listener) multiplies each block by it, clipped to
full scale, before the VAD, the header meter or a transcription reads it.
It is read per block, so a slider move applies mid-conversation, and kept
in `localStorage` (`naru.mic.gain`, absent at 100%). A native host
(naru-mac) owns its microphone through naru-audio and is not affected; the
browser's recognizer path (`path === 'browser'`) is not either, since that
audio never passes through the page.

The panel opens its own stream on the chosen device while it is visible (so
it works with no conversation running) and reads it through the same gain,
so the meter shows what the capture paths hear (it opens the device as
`openPcmCapture` does, with the browser's default processing). Hidden, it holds no stream.
If the browser left its audio context suspended (a reload with the panel in
front and no click yet) a Start meter button resumes it.

**Compact mode** (naru task 3107), for small screens: the arrows button at the
end of the device row folds the panel into one row the height of the picker
(the same button in that row unfolds it). A scrolling level graph is drawn
behind the picker on a canvas: one bar per 50 ms (the loudest meter position
in it), newest on the right, coloured by the meter's zones over a faint Good
band, and red where a sample clipped. The gain is a small scrubbable number:
drag the `↔` sideways (1% a pixel, in 5% steps; double-click resets to 100%)
or type a percent (Enter or leaving the field applies it, Escape drops it,
the arrow keys step 5). There is no clip light: on a clip the field's border
glows red for the same 1.5 s hold. The mode is machine-local in
`localStorage` (`naru.mic.compact`, absent for the full panel).

## Audio panel (naru task 2676)

The `audio` panel embeds naru-audio's admin UI (voice clones, samples,
models — they live there, never in Naru). Nothing loads until the panel is
first shown; then `POST /api/config/audio/test` with `null` probes the address
in force (`NARU_AUDIO_URL`, else `audio.url`, else `http://127.0.0.1:7870`)
from the server, and the panel (pure logic: `audioAdmin.ts`) either frames
`<url>/admin` or shows why not with a **Retry**: the daemon is down or errors
(the probe's sentence; this is also what a build without naru-audio, such as
Windows, shows), or the address is loopback while the page is not (a `--lan`
browser on another machine cannot reach the server's `127.0.0.1`). A missing
model or an old daemon still frames, since its admin page loads. After the
first load the frame stays, so a tab switch does not reload it; moving the
panel to another group reloads it like any iframe. The probe runs once: a daemon that stops after the frame loaded shows the browser's own error page in the frame, and a changed `audio.url` is picked up only after a Naru reload. An `https` Naru framing an `http` daemon is blocked by the browser as mixed content. The admin page keeps its
own theme setting (naru-audio's `naru-audio-theme`), which uses the same theme
ids as Naru's. On a non-local `--lan` desktop the probe route is
agent-grade and fails; the panel shows that error.

## Gestures

- **Drag by the tab** (or, for any panel, by a nav item or a row of the `⋯` menu; the
  in-flight drag is `lib/panelDrag.ts`). Dropping on a panel's body lights five zones
  (`computeDropEdge`'s rule: the middle 40% stacks, the outer ring is
  quartered): left/right/top/bottom split the target, the centre stacks the
  dragged panel as a tab. While a drag is in flight a transparent shield sits
  over every group so an iframe (a board) or xterm cannot swallow the drop; it
  goes up one tick after `dragstart`, since mounting it inside the event
  cancels the drag in some browsers. A group showing a board that holds unsent
  ink takes no drops and its tab does not drag or close.
- **Double-click a tab title** (naru task 2423) to fill the whole window with
  its group, over the nav, the header and every other panel; double-click a
  tab title there again to put it back. It is view state in `DockLayout`
  (`zen`), never dock state: the group is lifted in place with `position:
  fixed` (`.dock-group-zen`), not moved, so nothing remounts and the
  arrangement underneath — sizes, positions, front tabs — is exactly what it
  returns to. A reload, closing that group's last panel, or a layout switch
  that leaves no group of that id ends it. While zen, tabs do not drag (a
  drop would rearrange the layout unseen) and the covered groups are `inert`. The close button's double-click does not count; a single click
  still just switches tabs.
- **Thin dividers** resize splits (the other pane surfaces' divider math,
  `MIN_PANE_PX` floor).
- **Close / reopen.** A tab's × closes the panel; the header's `⋯` menu lists
  **only the closed panels** (`closedPanels`: in no group and not in the nav) —
  opening or docking one removes its row, closing one puts it back, and with
  none closed it says "Every panel is open". A click reopens a row where it sat;
  dragging a row docks it where dropped (the same `panelDrag` flow as a tab).
  The menu is hidden, not unmounted, while a row is dragged — unmounting the
  drag source cancels the drag — and closes on drop or dragend. A closed panel remembers where it sat
  (`lastSpot`: beside the neighbour it left, or stacked with its tab mate) and
  reopens there, else on the root's right.
- **Saved layouts.** The header switcher holds Talk, Review and Build plus any
  the person adds with `+` (the current arrangement under a new name). Edits
  save into the active layout live; a built-in has a reset (`↺`). Every layout,
  built-in or not, can be renamed, deleted and moved from its menu — right-click
  the layout, or the `⋮` button beside the active one: Rename (inline, Enter
  saves; empty or a name another layout wears is refused), Delete (refused for
  the last layout), Move left / Move right, and Restore default layouts. A
  built-in is tracked by its id (`talk`/`review`/`build`), never its name, so a
  renamed Talk is still Talk: Restore appends only the built-ins whose id is gone
  (default arrangement, a taken name gets a number) and touches nothing else.
  Workflows starts closed in all three presets.

## Pieces

| Piece | File | Owns |
|---|---|---|
| State | `frontend/src/dockLayout.ts` (+ `.test.ts`) | pure: types, `dropPanel`, `dockToNav`, `closePanel`, `revealPanel`, `isVisible`, `panelEntries` (the rail), presets, versioned parse/serialize, saved-layout CRUD (rename, delete, move, restore defaults) |
| Nav | `frontend/src/components/NavDock.tsx` | the nav zone, the collapsed rail |
| Store hook | `frontend/src/useDockStore.ts` | the store in React, persisted on every change; stable `reveal`/`hide` |
| Hosts | `frontend/src/lib/dockHosts.ts`, `components/DockSlot.tsx` | one container per panel, moved between groups |
| Chrome | `frontend/src/components/DockLayout.tsx` | the split tree, tab strips, shield/zones, dividers, the edge zones and their strips, the header bar |

The tree is `lib/paneTree.ts`, reused unchanged. Each **leaf is a group** (an
opaque id) and the group's tab stack lives in a side map, so an edge drop is
the same move `projectPanes.dropTab` makes: append a new group to the root and
`splitLeafAt` it beside the target.

## Moving never remounts

A panel's content renders **once**, by `createPortal` into its host container
(`ptyPool.ts`'s pattern); a `DockSlot` appends that container to whichever group
shows the panel and parks it in a hidden div otherwise. So the conversation's
microphone, audio element and session state (LiveHub), the agents' PTYs and
the terminal's shells never restart because a tab moved. A move carries scroll
offsets and focus across the reparent. A background tab stays in its own group,
hidden in place (`visibility: hidden`), so a tab switch reparents nothing. The
limit: an `<iframe>` reloads whenever the browser reparents it, so **moving a
panel to another group, or closing and reopening it, reloads a board's
document** (it re-renders from its stored body); a closed panel is parked in a
hidden div.

Crossing the 600px phone tier switches between the dock and the old layout, so
the **page, agents and terminal panels remount** (the PTYs live in the pool and
LiveHub is mounted either way, so shells and the conversation survive; the
agents' pane tree and the page's local state reset).

## Persistence

One `localStorage` key, `naru-dock-layouts` = `{v: 3, active, layouts: [{id,
name, builtin, state}]}`; machine-local. A v1 store (before a built-in could be
deleted) loads with any missing built-in put back and is rewritten as v2; in v2
a deleted built-in stays deleted, and an empty store is the default one. A state carries `nav` (the zone's
panels); a layout saved before task 1574 has no `nav` key and loads with an
empty one. Parsing is total: unknown panel ids are dropped — which is how a
layout saved while the orb was a panel (`orb` in a group, the nav list or a
`lastSpot`) loads without it, leaving no duplicate and no empty group — a panel in two groups (or a group named twice) rejects that
layout, and a layout with nothing docked falls back to its preset (a built-in)
or is dropped (a user one) — never an empty layout. (So a user layout with
every panel closed is dropped on the next reload; one whose only docked panels
are in the nav zone is kept.) Writes are debounced
(250ms, flushed on page hide and unmount), so a divider drag is one write.
While a board holds unsent ink the header's switch, `+` and reset are disabled.

## Live behaviours

LiveHub takes an optional `dock` prop (`chatVisible`, `boardVisible`, `reveal`,
`hide`, `setBoardFrozen`) instead of the `slot`: "open" is the chat panel being
a group's front tab, and every opener goes through the dock.

- A board push reveals the board panel.
- `navigate` reveals the main panel; so does any route change. `#/live`
  reveals the chat panel.
- `#/terminal`, `#/agent-watcher`, `#/projects`, `#/inbox[/read|/archived]`,
  `#/ambient`, `#/kb[/<note path>]`, `#/workflows`, `#/library[/…]` (with `#/scripts[/runs/<id>]`) and `#/settings[/<tab>]` are verbs like `#/live`: each reveals its panel (terminal / watcher /
  projects / ambient / workflows-all, inbox on the named sub-view, kb on the named note, library on the named tab or run, or settings on the named tab) and the hash goes back to where the
  person was.
- `collapse-sidebars` collapses the nav and closes the agents panel (remembering
  its spot); `expand-sidebars` expands the nav and reveals agents.
- The view line (`chatOpen`/`agentsOpen`/`boardOpen`/`navCollapsed`) reads dock
  visibility.
- Unsent ink freezes the board: the dock blocks its tab drag and close. (Its
  neighbours' dividers still move, so the old pinned-size floor is not applied
  when docked.)

The width drag, the board/chat section-ratio drag, swap and arrange toggles of
the old aside are not rendered when docked; the dock's dividers replace them.
