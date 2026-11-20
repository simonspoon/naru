# Native vs web visual audit (task 2939)

The web UI is the visual target. This file lists, per screen group, the
visible gaps between the native app (`crates/naru-desktop`) and the same web
route, each with the web token or CSS selector that defines the target
(`docs/style-guide.md`, `frontend/src/index.css`, `themes.css`, `App.css`).
Gaps are numbered per section so later tasks can cite them (`VISUAL.md board
#3`). Audited at commit 1bf558db, theme `dark`, with a `light` spot-check.

## How the screenshots are made

`scripts/desktop-visual-audit.sh` (macOS, loki + khora; one UI verifier at a
time, like the `desktop-*-live.sh` scripts) expects the app running via
`scripts/dev-desktop.sh` and the dev serve on :7771 (`scripts/dev-env.sh`).

```
NARU_DESKTOP_PID=<pid> scripts/desktop-visual-audit.sh
```

It seeds one throwaway project on the dev db (four tasks across backlog,
todo, in progress and done, one subtask, a markdown artifact, a project
workflow with a trigger and a cli node, an inbox item), then for each shot
drives the native window with loki and the same route in headless Chrome with
khora, the viewport set to the native window's size and pixel ratio
(1300x1000 @2x here; the window cannot be resized from a script, so the
viewport follows it). It sets the dev theme to `dark`, then `light` for the
spot-check shots, and puts the previous theme back on exit; the project and
the inbox item are deleted on exit. Images go to `$NARU_AUDIT_OUT` (default
`$TMPDIR/naru-visual-audit`), never the repo:

- `dark/<shot>-native.png` and `dark/<shot>-web.png` for every shot;
- `light/<shot>-*.png` for `shell`, `board`, `inbox`, `cc`,
  `settings--prefs` and `artifacts--canvas`.

The first shot named after a group (`shell`, `board`, `inbox`, `cc`, `live`,
`settings`, `library`, `artifacts`) is that group's pair; `<group>--<sub>`
shots are extras for its sub-screens.

## Cross-cutting gaps

Gaps that show on every screen are listed here once and not repeated below.

1. **colour / borders**: native borders are the solid edge colour
   (`theme.rs` maps `border`, `input`, `sidebar_border` to `--edge-rgb` at
   full alpha, rgb(42,106,138)); the web draws `--border` =
   `rgba(edge, .28)` and `--hairline` = `rgba(edge, .16)`
   (`frontend/src/index.css:30`, `:63`). Every native card, tab and input
   outline is much brighter and bluer than the web's.
2. **colour / surfaces**: native cards, lists and panels are opaque
   `--panel`/`--bg`; the web's cards and panels are translucent cyan
   `--surface` / `--surface-raised` / `--surface-hover`
   (`index.css:59-61`) over the 32px `--grid-line` backdrop
   (`index.css:151-154`), which the native app does not draw.
3. **type**: native uses the system font at gpui-component's default size;
   the web uses `--font-sans` Inter at 14.5px / 1.5 (`index.css:48`,
   `:144-158`), Share Tech Mono (`--font-mono`, `:50`) for meta and code,
   and `h1` 1.5rem / 600 in `--text-h` (`:175-189`).
4. **radius**: native radii are gpui-component's defaults (about 4-6px);
   the web uses `--r-sm` 8px (chips, buttons, inputs), `--r-md` 12px
   (cards, panels) and `--r-lg` 16px (bubbles, modals) (`index.css:53-56`).
5. **hover/focus**: from `theme.rs`, `primary_hover` and `primary_active`
   equal `primary` and list hover/active is opaque `--panel-raised`; the
   web's `button:hover` raises the fill to `rgba(cyan, .16)` with a 12px
   glow (`index.css:228`), inputs focus with `--ring-focus`
   (`index.css:65`, `:268`) and a selected row carries `--edge-cyan`
   (`index.css:83`).
6. **buttons**: native buttons are outlined text; the web's `button` is
   `--cyan` text on a `rgba(cyan, .08)` fill with no visible border,
   `--r-sm`, `.3rem .9rem` padding, 0.9rem / 500 (`index.css:215`).

## Shell (nav, header, tab row, switcher)

Pair: `dark/shell-native.png` / `dark/shell-web.png`; extras: `board`; light: `light/shell-*.png`.

1. **layout** (layout-level, noted once here): native has a 240px left nav ("Navigate" title, flat list of 10 screens then every project) and a single dock pane, with no top header at all; web has a 54px header band (Orbitron NARU wordmark plus version, project-switcher chip with count badges, Talk/Review/Build segment, Inbox badge, "Go to ⌘/Ctrl+K" hint, Attach) over a docked multi-panel layout (Main / Whiteboard / Chat / Agents). Native has no brand, no inbox count and no Cmd-K hint anywhere in its chrome. Target: `header` (frontend/src/App.css:5): `--border-bright` bottom rule plus a 12px cyan glow, `rgba(bg,.85)`; `.brand` (App.css:69) `--font-brand`; `.project-switcher-chip` (App.css:176); `.header-inbox` (App.css:306); `.header-hint` (App.css:323).
2. **layout** (switcher): native Cmd-K opens a 420px "Switch project…" dropdown under the tab row that lists only projects, with no sections, no kind tags, no footer and no backdrop, and the board stays fully lit behind it. Web opens a centred 40rem command palette (about 640px) over a dimmed page, with PANELS / RECENT PROJECTS / COMMANDS sections, a right-aligned kind tag on each row, project count badges, and a footer of key hints (Tab, ↵, ⌫, esc). Target: `.command-palette-backdrop` (App.css:7480) `rgba(bg,.75)`; `.command-palette` (App.css:7491); `.command-palette-head` (App.css:7576); `.command-palette-tag` (App.css:7639); `.command-palette-foot` (App.css:7586).
3. **borders** (switcher input/box): native input has a 2px solid cyan frame inside a box with a solid edge-colour border, and a blank 50px strip at the bottom of the list. Web input is borderless (`box-shadow: none` on focus), 1.15rem text, separated from the list by a `--hairline` rule; the box has a `--border` (.28 alpha) border and a `0 0 32px rgba(cyan,.2)` glow. Target: `.command-palette-input` (App.css:7502), `.command-palette-input:focus` (App.css:7606), `.command-palette-input-row` (App.css:7513).
4. **colour** (switcher active row): native highlights the first row with an opaque `--panel-raised`-like grey fill and keeps the text white. Web's active row has an `rgba(cyan,.08)` wash, `--cyan` text and `--text-glow-dim`; matched characters are cyan at weight 850. Target: `.command-palette-item.active` (App.css:7668), `.command-palette-label mark` (App.css:7658).
5. **type** (switcher rows): native rows are 15px regular with 28px pitch. Web rows are 1.05rem (about 17px) with a 2.4rem (about 38px) min-height, and the kind tags are 0.72rem / 800 / 0.08em tracking in `--muted`. Target: `.command-palette-item` (App.css:7617).
6. **colour** (nav active): native active nav item is an opaque rounded fill (`--panel-raised`, about 6px radius) with cyan text. Web (code-confirmed, since the sidebar is hidden in the web shot) uses a 2px `--cyan` left edge, an `rgba(cyan,.06)` wash, square corners and `--text-glow`. Target: `.nav-item.active` (App.css:484), `.nav-projects a.active` (App.css:857).
7. **type** (nav): native nav labels are 15px weight 400 in `--text`, with a 15px "Navigate" header. Web `.nav-item` is 0.85rem (about 13.6px) weight 600 with 0.25rem/0.5rem padding, and projects sit under a collapsible Projects section with a caret. Target: `.nav-item` (App.css:451), `.nav-section` (App.css:491).
8. **borders** (nav edge): native nav has a solid 1px edge rgb(42,106,138) right border on an opaque `--bg` background. Web has a `--border` (.28 alpha) right border on `rgba(bg,.6)`. Target: `.sidebar` (App.css:365) / `--border`.
9. **hover/focus** (nav, code-confirmed): native rows get an opaque fill on hover. Web goes to a translucent `--surface` with `--cyan` text. Target: `.nav-item:hover:not(:disabled)` (App.css:478).
10. **layout** (dock tab): native's pane tab is a lone "Screen" label: plain text, no grip, no close ×, no underline, no tab-strip background. Web dock tabs sit in a 36px `--surface` strip with a `--hairline` bottom rule; each tab has a grip and a ×, 0.8rem/600 `--muted` text, and the active tab is `--text-h` with a 2px cyan underline. Target: `.dock-tabs` (App.css:13263), `.dock-tab.active` (App.css:13293).
11. **colour** (backdrop): native body is a flat `--bg` with no grid. Web paints the 32px `--grid-line` grid behind every panel. Target: `body` backdrop (frontend/src/index.css:151-154).

Light spot-check: matches the dark findings. The switcher's active row is a light grey fill instead of a cyan-tinted wash, and the nav's active item is a near-white pill with `--cyan` (#00668a) text instead of the web's left-edge treatment.

## Board (+ task panel, create-task)

Pair: `dark/board-native.png` / `dark/board-web.png`; extras: `board--task-panel`, `board--create-task`; light: `light/board-*.png`.

1. **layout** (task panel): native opens the task as a 360px right-docked side panel. It shows #id, a Description textarea with its own Save, Status and Priority as toggle-button rows, a Tags input with Save, and nothing else, and the board squeezes into four narrow columns beside it. Web opens a centred modal (64rem, about 1020px at this size) titled "#1326 Draft the onboarding checklist" in h1. It has status / priority / project `<select>`s in one row, a "Tags:" line, the rendered description, and Acceptance / Artifact / Result / Notes / Subtasks / Blocked by sections with "no … — click to add" inline edits, add note, a red `danger` "delete task" and add subtask. Target: `.task-modal` (App.css:7788), `.inline-edit` (App.css:1612), `button.danger` (index.css:239).
2. **layout** (create task): native docks "New task" as the same 360px right panel, with priority as three toggle buttons. Web shows a 26rem (about 416px) floating, movable modal over a soft dim, with a grip and ✕ in the head bar, a priority `<select>`, a tags input, a "Choose Files" attachment row, and a cyan-filled "create" next to a muted "create + send to queued". Target: `.create-task-backdrop-soft` (App.css:7742) `rgba(bg,.45)`, `.create-task-modal` (App.css:7746), `.create-task-modal-movable .panel-head` (App.css:7762).
3. **colour** (cards): native cards are transparent with a solid 1px edge rgb(42,106,138) border all round and about 4px corners. Web cards fill `--surface-raised`, have a transparent border, and carry only the `--edge-cyan` 2px inset left stripe with `--r-md` (12px) corners. Target: `.kanban-card` (App.css:1546) / `--edge-cyan`, `--r-md`.
4. **layout** (columns): native columns have no container; the cards float on `--bg`. Web wraps each column in a `--surface` box with `--r-lg` (16px) corners, 0.5rem padding and an 8rem min-height. At this window size it lays the board out as a 2×2 grid (auto-fit minmax 14rem); native always uses four columns. Target: `.kanban-column` (App.css:1435), `.kanban` (App.css:1424).
5. **colour** (card title): native card names are 15px `--text` (white-ish). Web names are `--cyan` links. Target: `a` (index.css:191) inside `.kanban-card`.
6. **type** (card id + priority): native puts the id and priority on one muted 15px line ("#1329  low"), the same size as the title. Web shows the id as a small 0.7rem `.card-id` above the name, and priority as a separate `.badge` below it in its colour: high in `--red`, medium in `--amber`, low muted, each with a tinted border on `--surface-raised`. Target: `.kanban-card .card-id` (App.css:1567), `.badge.priority-high/-medium/-low` (App.css:1262/1267/1272).
7. **type** (column header): native headers are 15px muted title case with the count in parentheses ("Backlog (1)", "Todo (2)"). Web headers are 0.75rem/600 `--text-h` lowercase status words with the count muted beside them ("backlog 1", "queued 2") and a collapse caret. Target: `.kanban-column h2` (App.css:1522), `.kanban-collapse-toggle` (App.css:1466).
8. **layout** (subtask): native shows subtask #1330 as an ordinary sibling card. Web indents it 1rem with a 2px `--cyan-dim` left border under its parent. Target: `.kanban-card.subtask-card` (App.css:1593).
9. **colour** (tab row): native project tabs are outlined buttons: a solid edge border, `--text` label, about 4px radius, no fill. The active "Board" tab gets only a cyan border. Web tabs use an `rgba(cyan,.08)` fill, `--muted` label, `--border` outline and `--r-sm` (8px). The active tab is `--cyan` text with a cyan border and an 8px `--cyan-dim` glow. Target: `.tabs button` (App.css:1400), `.tabs button.active` (App.css:1418).
10. **layout** (add task): native "Add task" is styled as just another tab, packed at the end of the row. Web's "add task" is pushed to the far right (margin-left: auto) in `--cyan` with a `--border-bright` outline. Target: `.tabs .tabs-action` (App.css:1412).
11. **type** (project heading): native title is about 20px weight 400 with no description line. Web h1 is 1.5rem/600 in `--text-h`, followed on the same baseline by a muted "no description — click to add" inline edit. Native also has no "Hide subtasks" checkbox row. Target: `h1` (index.css:183), `.project-heading` (App.css:1286).
12. **borders** (inputs): native textareas and inputs use an opaque teal `--panel-raised`-like fill with a solid edge border. The focused textarea gets a 2px solid cyan frame. Web inputs sit on `--surface-field` with `--ring` (.45 alpha 1px shadow). On focus they switch to `--ring-focus`, a cyan .6 ring with an 18px glow. Target: `input, select, textarea` (index.css:249), `:focus` (index.css:268).
13. **colour** (buttons): native Save / Create / Close are outlined, transparent, white-text buttons; the full-width Save looks like an input, and both create buttons render greyed. Web buttons are `--cyan` text on an `rgba(cyan,.08)` fill, `--r-sm`, 0.9rem/500. The primary "create" is cyan; the secondary is the muted disabled pair. Target: `button` (index.css:215), `button:disabled` (index.css:233).
14. **hover/focus** (cards, code-confirmed): native shows the selected card with a brighter white border, and there is no hover state. Web cards go to `--surface-hover` on hover, with a focus ring via `:has(a:focus-visible)`. Web has no persistent selected-card state. Target: `.kanban-card:hover` (App.css:1573), `.kanban-card:has(a:focus-visible)` (App.css:8412).
15. **icons** (close): native closes with a text "Close" button. Web uses a cyan ✕ icon button in the panel head. Target: `.panel-head` (App.css:986), `.panel-close` (App.css:992).

Light spot-check: matches the dark findings. Native light cards keep a solid blue-grey outline on near-white with no `--surface-raised` fill and no left `--edge-cyan`. Web light columns are tinted `--surface` boxes with cyan-link titles and the red / amber priority badges.

## Inbox + KB

Pair: `dark/inbox-native.png` / `dark/inbox-web.png`; extras: `inbox--kb`; light: `light/inbox-*.png`.

1. **layout** (KB): native Knowledge base is just an "All (0)" chip, a Refresh button and a muted "No notes." line. Web has a stat grid (0 notes / 0 added or updated this week / lookup hit-rate card), an "Ask" panel with an input and an Ask button, and a "Topics" panel with its explanation and an inset "The knowledge base is empty." empty state. Target: `.kb-stats` (App.css:14870), `.kb-stat` (App.css:14871), `.kb-stat-value` (App.css:14880) 2rem/600, `.kb-ask` (App.css:14835), `.kb-page .kb-panel` (App.css:14834).
2. **colour** (inbox item): native renders the item transparent, with a solid 1px edge border all round, a cyan left bar and about 4px corners. Web renders a task-summary item with a green 8% tint over `--panel`, no outer border, `--r-md` (12px) corners, and a 3px `--cyan` left edge for unread. Target: `.inbox-item.inbox-kind-task-summary` (App.css:567), `.inbox-item.unread` (App.css:539), `.card-list li` (App.css:1078).
3. **type** (inbox origin/meta): native's first line is "#1326 Draft the onboarding checklist · Visual audit 16337" at 15px `--text`, and the meta "#10 · task-summary · 2026-11-20 04:33:29 · unread" is all one muted 15px line. Web's origin is a quiet 0.8rem/600 `--muted` "Visual audit 16337 · Draft the onboarding checklist" (project first). Its meta line sits below the preview: "task summary" in `--green`, "sent …" muted, "unread" in `--cyan`. Target: `.inbox-origin` (App.css:518), `.inbox-kind-task-summary .inbox-kind` (App.css:581), `.inbox-unread` (App.css:548).
4. **layout** (inbox row controls): native has no disclosure caret and no play button on the row. Web puts a ▸ disclosure on the left and a ▶ playback button on the right of each row, plus a "read all aloud" button above the list. Target: `.inbox-item-row` (App.css:606), `.inbox-disclosure` (App.css:620), `.inbox-playback` (App.css:656), `.inbox-readall` (App.css:646).
5. **type** (heading + intro): native heading is "Inbox" about 20px/400 with no explanation. Web h1 is "Inbox · New" at 1.5rem/600 `--text-h`, followed by a muted explanatory paragraph ("Update requests agents send to the shared inbox…"). Target: `h1` (index.css:183), `.muted` (App.css:1063).
6. **colour** (filter tabs): native shows "New (1) / Read (0) / Archived (0)" as outlined `--text` buttons with counts, the active one cyan-bordered only. Web shows "New / Read / Archived" without counts, using the `.tabs` treatment: muted text on an `rgba(cyan,.08)` fill, with the active tab in `--cyan` with a cyan border and glow. The KB's "All (0)" / "Refresh" have the same gap. Target: `.tabs button` (App.css:1400), `.tabs button.active` (App.css:1418).
7. **type** (preview): native's preview is a bold 15px `--text-h` line. Web's preview is the 600-weight unread preview at about 1rem, clamped to 3 lines. Visually close; native's spacing is tighter (about 30px line pitch with no gap block) than web's 0.5rem column gaps. Target: `.inbox-item.unread .inbox-preview` (App.css:544), `.inbox-item-main` (App.css:612).
8. **empty state** (KB): native's "No notes." is a bare muted 15px line left-aligned under the buttons. Web's empty state sits inside the Topics panel as an inset `--surface` box with a left accent, muted text, following the style guide's muted-empty rule. Target: `.kb-page .kb-panel` (App.css:14834) / docs/style-guide.md empty states.
9. **hover/focus** (inbox item, code-confirmed): native has no hover change on the item. Web cards brighten to `--border-bright` with a 10px `rgba(cyan,.1)` glow on hover. Target: `.card-list li:hover` (App.css:1087).

Light spot-check: matches the dark findings. Web light shows the task-summary item as a green-tinted card with "task summary" in green and "unread" in `--cyan`. Native light keeps a plain white card with a solid blue-grey outline and a dark-teal left bar.

## CC (dashboard, session, project dashboard)

Pair: `dark/cc-native.png` / `dark/cc-web.png`; extras: `cc--sessions`, `cc--session`, `cc--project-dashboard`; light: `light/cc-*.png`.

Note: session counts, token totals and which live sessions are listed differ between the two shots (11 vs 7 live, task-2935 vs naru at the top). That is timing/data, not a gap. The web Main panel is about 630px wide, so its responsive single-column fallbacks (`.cc-top` at <=1100px, App.css:2946) apply there and not in native's roughly 1030px pane.

1. **borders** (panels and tiles): every native container (KPI tile, Live Sessions, Subscription Limits, Sessions table, Details, Token composition, Activity, Timeline, Models, Daily token usage) is a 1px solid edge rgb(42,106,138) outline on the page black with about 6px corners. In web they are filled boxes with a transparent border and 12px corners: `--surface` for panels, `--surface-raised` for tiles. Web never draws outlines. Target: `.cc-panel` (frontend/src/App.css:3113) / `.cc-kpi` (frontend/src/App.css:3066) / `--surface`, `--surface-raised`, `--r-md`.
2. **type** (KPI tiles): in the native overview the value is about 20px regular in `--text`, the label 14px `--text` and the sub muted. In the native session detail the label is on top and the bold value is under it. Web uses one order everywhere: value 1.5rem/600 in `--text-h`, then a .72rem label in `--cyan`, then a .75rem `--muted` sub. Target: `.cc-kpi-value` (frontend/src/App.css:3073), `.cc-kpi-label` (frontend/src/App.css:3081), `.cc-kpi-sub` (frontend/src/App.css:3087).
3. **layout** (header and timeframe): native has a plain 20px "Dashboard" title and a row of 7 outlined buttons (7 days ... Current 7D CC session, Refresh) above the tabs. Web has an `h1` "CC Dashboard" (1.5rem/600 `--text-h`) with a single "30 days" `<select>` on the same row, right-aligned, and no Refresh button. Target: `.cc-head` (frontend/src/App.css:3028) / `.cc-window-select` (frontend/src/App.css:3046) / global `select` (index.css:249).
4. **colour** (tabs, hover/focus): native Overview/Skills & Agents/Projects/Sessions (and the project tabs) are identical outlined buttons in `--text`, and the active tab is barely set apart. Web unselected tabs have `--muted` text on a `--border` edge, and the active tab has `--cyan` text, a `--cyan` border and an 8px `--cyan-dim` glow. Target: `.tabs button` (frontend/src/App.css:1400), `.tabs button.active` (frontend/src/App.css:1418).
5. **layout** (overview order and intro): native puts the KPI strip first, then Live Sessions (2fr) beside Subscription Limits. Web opens with the muted intro "Telemetry from Claude Code session transcripts. Costs are estimates from a static price table.", then the `.cc-top` row (Live + Subscription), and the KPI strip comes after. Native shows "30d · updated HH:MM:SS UTC" in place of the intro. Target: `.cc-top` (frontend/src/App.css:2933) / `.cc-kpis` (frontend/src/App.css:3059) / `.muted` (frontend/src/App.css:1063).
6. **layout** (live session cards): native cards are full-width with a solid outline on all four sides and an 8px square status marker. Web cards use `--surface-raised`, 12px corners and no outline except a 2px left border (`--amber` idle, `--green` active), in an auto-fill grid with a 280px minimum. The marker is a 9px round `.live-dot` with a glow. Target: `.cc-live-card` (frontend/src/App.css:3252), `.cc-live-card.active` (frontend/src/App.css:3260), `.live-dot` (frontend/src/App.css:3179).
7. **type** (live card header and stats): the native header is one 16px `--text` string joined with " · " (project · branch · subagent · models · ago), and the stats are one muted 13px "73 msgs · 8.67M tok · $3.02". The web header is .78rem: project bold `--text-h`, a magenta "subagent" `.cc-badge` chip, models `--muted` .72rem, and the age pushed right. Web stats are .74rem `--muted` with the numbers as `em` in `--text` 600, a .9rem gap and no dots. Target: `.cc-live-card-top` (frontend/src/App.css:3264), `.cc-live-project` (frontend/src/App.css:3273), `.cc-badge` (frontend/src/App.css:3310), `.cc-live-stats` (frontend/src/App.css:3326).
8. **colour** (spark bars): the native bars are a pale green (about #6fd884) and a mustard (about #e8c64a), drawn as wide blocks about 30px tall. Web sparks use `--green` #2bff9c and `--amber` #ffb444 in a 34px-high spark. Target: `.spark` (frontend/src/App.css:3320) / `--green`, `--amber`.
9. **colour** (Live Sessions meta and minute picker): native "1 active 11 live 1.30M/min $7.21" is 16px `--text`, and the 15m/1h buttons are outlined. Web meta is .8rem `--muted` with the values as `strong` in `--text-h`. The active 15m button is filled `--cyan` with `--bg` text and a 10px glow. A green `.live-dot` sits before the "Live Sessions" `h2`. Target: `.cc-live-meta` (frontend/src/App.css:3163), `.cc-window button.active` (frontend/src/App.css:3051), `.cc-live-head h2` (frontend/src/App.css:3156).
10. **type** (subagent line): native is a single muted line, "implementer · /execute-naru-task · sonnet-5-5 · 7.42M tok · 5s ago". Web puts a dashed `--border` top rule above it and builds the line from a green dot, the name in 600 `--text`, the skill in `--cyan`, and muted tokens and age right-aligned. Target: `.cc-live-subs` (frontend/src/App.css:3342), `.cc-live-sub` (frontend/src/App.css:3351), `.cc-live-sub-skill` (frontend/src/App.css:3371).
11. **type** (Sessions table): native cells are about 15px, the headers about 15px `--muted`, rows about 35px high with solid edge dividers, and "Started" is cut to "2026-11-20 04...". Web body text is .82rem with .7rem `--cyan` normal-weight headers, cell padding .35rem .6rem, `--hairline` row rules, `white-space: nowrap` (full timestamps, with the table scrolling instead) and a `--grid-line` row hover (hover state confirmed from code). Target: `.cc-table` (frontend/src/App.css:3570), `.cc-table th` (frontend/src/App.css:3584), `.cc-table tbody tr:hover` (frontend/src/App.css:3605).
12. **layout** (session detail header): native shows an outlined "← Back" button, bold "Session 12c48f29 · naru", and Detail/Timeline/Refresh buttons. Web has a "← Sessions" link in `--cyan` .8rem and an `h1` "Session 12c48f29" at 1.1rem. Its meta row is a magenta `naru` `.cc-badge`, the branch in mono `--green` and "04:28 → 04:33". "Timeline →" is a cyan link and there is no Refresh. Target: `.cc-graph-head` (frontend/src/App.css:8444), `.cc-graph-back` (frontend/src/App.css:8457), `.cc-graph-meta` (frontend/src/App.css:8463), `.cc-graph-branch` (frontend/src/App.css:8477).
13. **layout** (token composition and legend): native draws a horizontal stacked bar with 8px square swatches and 15px labels. Web draws a donut beside a .8rem legend list with 11px swatches (2px corners). The native legend colours (light blue, pink-violet, pale green, mustard) also differ from web's `--cyan`/`--magenta`/`--green`/`--amber`. Target: `.cc-donut-wrap` (frontend/src/App.css:3529), `.cc-legend-list` (frontend/src/App.css:3536), `.swatch` (frontend/src/App.css:3522).
14. **type** (Details list): native labels are about 15px muted and values about 15px `--text`. Web labels (`dt`) are .72rem `--muted` and values (`dd`) .82rem `--text-h`, in a max-content/1fr grid with a .3rem 1rem gap. This is from code: the web Details block is below the fold in the shot. Target: `.cc-details` (frontend/src/App.css:8868), `.cc-details dt` (frontend/src/App.css:8876), `.cc-details dd` (frontend/src/App.css:8881).
15. **empty state** (project dashboard): for Models, native prints "No usage." at 16px `--text` and web draws an empty donut ring. Daily token usage in native is a tall empty outlined box with a caption reading "cache up to 0 · in/out up to 0". Native also has no project heading: web shows "Visual audit 16337" with a muted "no description — click to add" beside it, and the "add task" `.tabs-action` button on the right of the tab row in `--cyan` with a `--border-bright` edge. Target: `.project-heading` (frontend/src/App.css:1286), `.tabs .tabs-action` (frontend/src/App.css:1412); empty text per the style guide (muted .8rem, centred).

Light spot-check: every dark gap above appears in light too. Native keeps white panels with solid blue outlines where web uses tinted `--surface` fills without outlines. Native bars are a darker green and ochre, not web's light-theme `--green`/`--amber`. Native's active 15m is outlined where web fills it with the light `--cyan` (#00668a). No light-only gap seen.

## Live (hub, ambient, agent watcher)

Pair: `dark/live-native.png` / `dark/live-web.png`; extras: `live--ambient`, `live--agent-watcher`; light: none.

Note: the web live conversation is its Chat panel plus the Whiteboard panel (the Main panel in `live-web.png` shows the CC dashboard), so the native Live screen is compared against those two. In `live--agent-watcher-web.png` the orbit map is not visible: the panel is about 300px wide and the floating queue covers the canvas. That is a capture limit, not a gap.

1. **empty state** (Live transcript): native draws a full-height empty box with nothing in it. Web shows a muted "Nothing said yet. Press Attach to begin." at the top of the transcript, with .75rem padding. Target: `.live-transcript` (frontend/src/App.css:10774) / `.muted` (frontend/src/App.css:1063).
2. **borders** (Live transcript box): native outlines the transcript in a 1px solid edge rgb(42,106,138) with about 4px corners, spanning the whole pane. Web's transcript has no border and sits directly on the panel (`--panel`). Target: `.live-chat-body` (frontend/src/App.css:10984) / `.live-transcript` (frontend/src/App.css:10774).
3. **type** (Live status line): native shows "No live conversation" at 16px `--text` with an outlined "Start" button inline. Web shows "Not live. Press Attach to start a conversation." on a single ellipsised line, .75rem in `--muted`. The start control is "Attach", a cyan text button on an rgba(cyan,.08) fill. Target: `.live-head-status` (frontend/src/App.css:10719) / `button` (index.css:215).
4. **layout** (Live whiteboard): native Live has only the session line and the transcript. Web pairs the conversation with the whiteboard, which has a page pager (‹ 10/10 ›), "more", pin, edit, zoom −/100%/+ and fullscreen controls over the board stage. Target: `LiveBoardPanel` (components/LiveBoardPanel.tsx) / `.live-board-stage`.
5. **type** (Ambient heading): native "Ambient" is about 20px regular. Web `h1` is 1.5rem/600 in `--text-h`, with the 9px `.live-dot.off` (`--border-bright`) inside it, before the word. Target: `.ambient-head h1` (frontend/src/App.css:15250) / `.live-dot.off` (frontend/src/App.css:3200).
6. **layout** (Ambient status row): native puts the dot and "Not listening · last 2 minutes, not saved" on their own row under the title. Web puts the status beside the h1 on one baseline-aligned row with a .9rem gap, muted. Target: `.ambient-head` (frontend/src/App.css:15243).
7. **empty state** (Ambient error copy): native prints the raw request prefix, "http://127.0.0.1:7771/api/live/ambient/log: HTTP 503: Speech isn't available: ...". Web shows only the sentence ("Speech isn't available: naru-audio isn't running at ... `brew services start naru-audio`."), muted and not red, because the log is expected to be unreachable while off. Target: `.ambient-view` (frontend/src/App.css:15234) / `.muted` (frontend/src/App.css:1063).
8. **layout** (Agent watcher queue items): native queue items are plain 16px text rows with no background. Web items are chips: `--surface-raised`, 8px corners, a 6px inset left bar in the project colour plus a 2px inset ring of it at 45%, .875rem/600, and `--surface-hover` on hover. Blocked items drop to opacity .55. Target: `.orbit-item` (frontend/src/App.css:14742), `.orbit-item:hover` (frontend/src/App.css:14758), `.orbit-item.blocked` (frontend/src/App.css:14768).
9. **type** (Agent watcher queue groups and title): native group names are 16px regular in the project colour with a 3px coloured bar in front, and "Queue (256)" is 16px regular. Web group `h3` is .85rem/800 in `color-mix(--proj 65%, --text)` with no bar, and the title is 1.1rem/700. Target: `.orbit-group h3` (frontend/src/App.css:14731), `.orbit-panel-title` (frontend/src/App.css:14702).
10. **borders** (Agent watcher queue panel): native draws the queue as a dropdown-like box with a solid 1px edge outline and small corners. Web uses a borderless r-md (12px) card filled with `--surface` over `--bg`, with a `0 2px 10px rgba(0,0,0,.18)` shadow and .7rem .8rem padding. Target: `.orbit-queue` (frontend/src/App.css:14637), `.orbit-queue, .orbit-stats` (frontend/src/App.css:14652).
11. **layout** (Agent watcher System stats): native runs one horizontal row inside a full-width outlined box: muted regular labels, thin cyan sparklines for every stat, and values in `--text`. Web stacks the stats vertically in a card up to 22rem wide, on a 2.75rem/1fr/2.75rem grid. Names are 700 `--muted`, and each stat has its own colour on the 2.5px spark and on its 800-weight value (CPU `--green`, MEM `--cyan`, GPU `--violet`, DISK `--amber`). Target: `.orbit-stat` (frontend/src/App.css:14778), `.orbit-stat.cpu`-`.disk` (frontend/src/App.css:14786-14789), `.orbit-stat-now` (frontend/src/App.css:14813), `.orbit-spark polyline` (frontend/src/App.css:14806).
12. **colour** (Agent watcher disk meter): native draws a cyan fill inside an outlined track. Web uses a .6rem pill with an rgba(muted,.3) track and an `--amber` fill. Target: `.orbit-meter` (frontend/src/App.css:14819), `.orbit-meter > span` (frontend/src/App.css:14826).
13. **borders** (Agent watcher canvas): native frames the orbit in a 1px solid edge outline. Web's canvas has no border or background and the map runs out to the panel edges. Target: `.agent-watch-canvas` (frontend/src/App.css:14408).
14. **type** (Agent watcher orbit labels): native draws the 256 queued nodes' labels as light-grey text with no halo. They stack into an unreadable smear around the ring ("Spi", "Nati" overprinted). Web orbit text is `--text` with a 6px `--bg` stroke halo (paint-order stroke). This is from code: the web orbit is hidden in the shot. Web also has +/−/Fit zoom buttons at top-left (`.orbit-zoom`), which native lacks. Target: `.orbit text` (frontend/src/App.css:14449), `.orbit-zoom` (frontend/src/App.css:14429).

Light spot-check: not shot.

## Settings (project + global prefs)

Pair: `dark/settings-native.png` / `dark/settings-web.png`; extras: `settings--prefs`, `settings--appearance`; light: `light/settings--prefs-*.png`.

1. **colour** (tabs): native view tabs (project Dashboard…Settings and global Hooks…System) all use white `--text-h` labels in solid bright edge-colour outlines, and the active tab differs only by a faint fill. Web unselected tabs use `--muted` text on the button's `rgba(cyan,.08)` tint with a `--border` outline, and the active tab gets `--cyan` text, a `--cyan` border and an 8px `--cyan-dim` glow. Target: `.tabs button` (frontend/src/App.css:1400), `.tabs button.active` (frontend/src/App.css:1418), `button` (frontend/src/index.css:215).
2. **colour** (buttons): native action buttons ("Choose folder…", "Archive project", "Duplicate", "Delete", "Import skin…") are outlined white-text chips with no fill. Web buttons have `--cyan` text on an `rgba(cyan,.08)` fill with a transparent border, r-sm, .3rem .9rem padding and 500 weight. "Delete" on a theme or skin is red (`button.danger`). Target: `button` (frontend/src/index.css:215) / `button.danger` (frontend/src/index.css:239) / `.theme-duplicate` (frontend/src/App.css:14174).
3. **layout** (appearance): native lists themes as one row each: a name button, a 50px inline swatch strip and a Duplicate button, with no card. Web shows each theme as a card: `--surface` background, `--ring`, r-md, .6rem padding, a 7rem x 2.2rem swatch (r-sm) above the name. The cards wrap with a .75rem gap, the selected card gets `--ring-focus` on `--surface-raised`, and Duplicate sits under the card at .75rem. Skin choices (Waveform/Face/Blob and custom skins) use the same cards on web, each with a 4rem live preview. Native shows plain buttons with no previews ("The previews are not drawn here"). Target: `.theme-picker` (frontend/src/App.css:14037), `.theme-option` (frontend/src/App.css:14044), `.theme-option.selected` (frontend/src/App.css:14056), `.theme-swatch` (frontend/src/App.css:14071), `.mark-skin-picker .theme-option` (frontend/src/App.css:14153), `.mark-skin-preview` (frontend/src/App.css:14158).
4. **borders** (sections): native separates every section (project Settings sections, each hook command) with a full-width solid edge-colour 1px rule. Web has no rules: project sections are spaced by a 2.5rem gap, and each hook is a borderless `--surface` card (r-md, .75rem padding, 1rem top margin). Target: `.project-settings section + section` (frontend/src/App.css:1103), `.settings-command` (frontend/src/App.css:8920).
5. **type** (headings): native page title ("Settings", "Visual audit 16337") is about 20px regular, and section headings ("Project folder", "Hooks", "Theme") are about 18px regular in body colour. Web h1 is 1.5rem/600 and h2 is 1rem/600, both in `--text-h`. Target: `h1, h2` (frontend/src/index.css:176) / `.project-settings h2` (frontend/src/App.css:1107).
6. **type** (hook textarea): native's hook textarea draws command text in the sans font, about 13px, on a solid teal-filled box (cyan-tinted fill plus a solid edge border). Web uses `--font-mono` at .8rem in `--surface-field` with `--ring` and `--ring-focus` on focus. Target: `.settings-command-input` (frontend/src/App.css:8970) / `input, select, textarea` (frontend/src/index.css:249).
7. **type** (secondary text): native draws the blurb, the placeholder list ("{id} {name} {model}") and the "default in use:" line all at body size (about 15px), so each hook block is about 190px tall. Web uses small muted text: blurb .8rem, placeholders .72rem `--muted`, effective script .75rem. Native sets the config key next to the title ("queue-watcher") at body size; web uses .75rem `--muted`, with the title at 600 weight. Target: `.settings-command-blurb` (frontend/src/App.css:8946), `.settings-placeholders` (frontend/src/App.css:8989), `.settings-effective` (frontend/src/App.css:9010), `.settings-command-title` (frontend/src/App.css:8934), `.settings-command-key` (frontend/src/App.css:8941).
8. **type** (code spans): native shows inline code as raw backticks (`` `bash -c` ``, `` `serve --watch-queue` ``) in the body font. Web renders `code` chips: `--font-mono`, `--panel-raised` background, 6px radius, 1px 5px padding. Target: `code` (frontend/src/index.css:207).
9. **layout** (parent project): native lays out every project as a wrap of outlined chips (two rows here). Web uses one `<select>` (max 18rem) with a muted .8rem "parent project" label. Target: `.project-parent` (frontend/src/App.css:1031) / `.project-parent select` (frontend/src/App.css:1040).
10. **type** (folder value): native shows "no folder linked" in the muted sans font on its own line above the button. Web shows it in `--font-mono` at .85rem, inline with "choose folder…" in one flex row. Native project hints are body size; web uses .8rem. Target: `.dir-picker-value` (frontend/src/App.css:1148), `.dir-picker-field` (frontend/src/App.css:1141), `.project-settings .settings-hint` (frontend/src/App.css:1133).
11. **colour** (archive): native's Archive section shows "Archive project" as a full-strength outlined button. Web de-emphasises the destructive block with .8rem text at 0.6 opacity, rising to 1 on hover. Target: `.project-danger` (frontend/src/App.css:1050) / `.project-danger:hover` (frontend/src/App.css:1059).
12. **layout** (header): native has no "Restart server" button beside the global Settings title and no "Stored in `~/.mesa/config.json`" intro line. Web has a title row with a red `button.danger` at the far right. Target: `.settings-header` (frontend/src/App.css:8899).
13. **layout** (width): native settings content stretches to the full pane, about 1030px of text measure. Web caps the page at 60rem with 1rem padding. Target: `.settings-page` (frontend/src/App.css:8891).

Light spot-check: the same gaps appear in light (`light/settings--prefs-*`). The native hook textareas lose their teal fill and become white boxes with a solid blue-grey border, whereas web's inactive tabs are grey-tinted chips. The native tab and section rule colours are the edge colour, much stronger than web's `--border`/`--hairline`.

## Library (+ scripts)

Pair: `dark/library-native.png` / `dark/library-web.png`; extras: `library--scripts`; light: none.

1. **layout** (item rows): each native library item is a 2-line card. Line 1 has the name, scope, full path and a built-in badge; line 2 has "model: sonnet" and "edit" buttons. Each card is about 75px tall, so about 8 fit. Web uses one row per item: name, meta and truncating path on the left, with the model select, built-in badge and edit right-aligned on the same line. Each row is about 45px. Target: `.library-item-row` (frontend/src/App.css:11491), `.library-item-head` (frontend/src/App.css:11498), `.library-actions` (frontend/src/App.css:11560), `.library-path` (frontend/src/App.css:11524).
2. **borders** (cards): native cards have a solid 1px edge-colour border with about 6px radius on the page background. Web cards (`.card-list li`) use a borderless `--surface` fill with r-md and .5rem .75rem padding, and only get `--border-bright` plus a 10px cyan glow on hover. Target: `.card-list li` (frontend/src/App.css:1078) / `.card-list li:hover` (frontend/src/App.css:1087).
3. **colour** (model): native shows the model as a white outlined "model: sonnet/haiku/opus" button. Web shows a pill-shaped `<select>` coloured by model with a currentColor border: opus `--violet`, sonnet `--cyan`, haiku `--green`, fable `--magenta`. Target: `.library-model-badge` (frontend/src/App.css:11618), `.library-model-opus` (frontend/src/App.css:11627) through `.library-model-none` (frontend/src/App.css:11639).
4. **colour** (name): native item names are white at about 17px. Web names are `--cyan` in `--font-sans` at body size, ellipsised. Target: `.library-name` (frontend/src/App.css:11505).
5. **colour** (badges): native "built-in" is an outlined muted-text chip at body size. Web uses a .65rem `--amber` pill (999px) on `--surface-raised`, with no visible border. Target: `.library-badge` (frontend/src/App.css:11544).
6. **type** (meta): native "User · .claude/agents/x.md" is about 15px muted. Web meta is .75rem and the path truncates. Target: `.library-meta` (frontend/src/App.css:11514).
7. **colour** (buttons): native "+ new item", "sync", "edit" and "+ new script" are white-text outlined chips. Web buttons use `--cyan` text on an `rgba(cyan,.08)` fill. Native "+ new script" also stretches the full pane width (about 1028px) as an outlined bar, while web is content-width. Native also lacks the "export" and "import" buttons. Target: `button` (frontend/src/index.css:215).
8. **colour** (tabs): native's Claude Code/Scripts/Workflows tabs have white labels with outlines. Web shows unselected tabs in `--muted` and the active one with `--cyan` text, border and glow. Target: `.tabs button` (frontend/src/App.css:1400), `.tabs button.active` (frontend/src/App.css:1418).
9. **type** (group heading): native "Agent" group heading is about 18px in body colour. Web uses .85rem `--muted`. Target: `.library-group-title` (frontend/src/App.css:11479).
10. **type** (headings): native "Library" title is about 20px regular. Web h1 is 1.5rem/600 `--text-h`. The Scripts tab on native has no "Scripts" h2 heading, which web has. Target: `h1, h2` (frontend/src/index.css:176).
11. **type** (code spans): native intro text shows `.claude` and `{prompt:<name>}` as plain text, and the Scripts intro drops `~/.mesa/workspace`. Web renders these as mono `code` chips on `--panel-raised`. Target: `code` (frontend/src/index.css:207).

Light spot-check: not shot.

## Artifacts + workflows (+ canvas)

Pair: `dark/artifacts-native.png` / `dark/artifacts-web.png`; extras: `artifacts--workflows`, `artifacts--canvas`; light: `light/artifacts--canvas-*.png`.

Items 9-10 compare the `artifacts--canvas` pair (the builder opened through `workflows-item-<id>-name`).

1. **borders** (cards): the native artifact card and workflow row are boxes with a solid 1px edge-colour border on the page background. The workflow row is a full-width box about 100px tall. Web uses the borderless `--surface` `.card-list li` (r-md, .5rem .75rem padding), with `--border-bright` plus glow on hover. A selected artifact gets a `--cyan` border and glow. Target: `.card-list li` (frontend/src/App.css:1078), `.artifacts-list li.selected` (frontend/src/App.css:5392).
2. **layout** (artifact detail): native shows the "Select an artifact, or create one." hint as bare muted text beside "+ New artifact", at the top of the page. Web gives the right side a full-height detail pane: a `--surface` fill with r-md and .5rem .75rem padding, stretching the tab's height next to a 19rem list column. Target: `.artifacts-layout` (frontend/src/App.css:5372), `.artifacts-list-pane` (frontend/src/App.css:5380), `.artifacts-detail-pane` (frontend/src/App.css:5408).
3. **type** (artifact card): native card name is about 16px white, and its meta ("text/markdown · Draft the onboarding checklist") wraps onto 2 lines at about 16px muted in a 260px column. Web uses .85rem `--text-h` for the name and .75rem for the meta on one line, in a 19rem column. Target: `.artifacts-item-name` (frontend/src/App.css:5397), `.artifacts-item-meta` (frontend/src/App.css:5403).
4. **colour** (workflow actions): native's run, turn off, duplicate and delete are identical white outlined chips. On web, "run" is a filled `--wf-run` (#7c6cf0) pill with `--text-h` text and a play glyph, "turn off" and "duplicate" are cyan-tinted buttons, and "delete" is red `button.danger`. Target: `.workflow-run-btn` (frontend/src/App.css:1707), `button` (frontend/src/index.css:215), `button.danger` (frontend/src/index.css:239).
5. **colour** (workflow name): native renders the workflow name as an outlined button chip ("visual-audit-16337") in body colour. Web shows it as the row title: `--cyan` link text at 600 weight, no chip. Target: `.workflow-row-title` (frontend/src/App.css:1691).
6. **layout** (workflow row): native stacks name, meta and actions on 3 lines. Web lays out one flex row: the title and meta block grows, and the actions sit right with a 1rem gap and .5rem between them. Target: `.workflow-row` (frontend/src/App.css:1680), `.workflow-row-main` (frontend/src/App.css:1686), `.workflow-row-actions` (frontend/src/App.css:1700).
7. **colour** (create row): native's "new workflow name" field has a solid teal fill and solid edge border. Its "create" button is greyed (disabled-looking), and there is no "import…". Web has a `--surface-field` input with `--ring` (and `--ring-focus` on focus, confirmed in CSS), plus cyan "create" and "import…" buttons. Target: `input, select, textarea` (frontend/src/index.css:249), `input:focus` (frontend/src/index.css:268).
8. **colour** (tabs): native project tabs (Dashboard…Add task) have white labels with outlines, and "Add task" is styled as a tab. Web tabs are `--muted`, the active one gets `--cyan` text, border and glow, and "add task" is the cyan `.tabs-action` with `--border-bright`, pushed to the right edge. Target: `.tabs button` (frontend/src/App.css:1400), `.tabs .tabs-action` (frontend/src/App.css:1412), `.tabs button.active` (frontend/src/App.css:1418).
9. **layout** (canvas palette): native's palette is a bare column of outlined, identically styled buttons (Trigger, Schedule, … CLI tool) under muted group labels, not boxed, with no title and no icons; the canvas is a separate outlined box beside it. Web puts palette and canvas in one `--panel` box (r-lg, `--ring`) with a 9.5rem `--panel-raised` palette behind a hairline edge, a "NODES" title (.7rem, 2px tracking, muted), collapsible group headings and kind-coloured r-sm items with an icon (`--wf-trigger`, schedule amber-brown, …). Target: `.workflow-canvas` (frontend/src/App.css:1814), `.wf-palette` (frontend/src/App.css:1824), `.wf-palette-title` (frontend/src/App.css:1858), `.wf-palette-item` (frontend/src/App.css:1865), `.wf-kind-trigger` (frontend/src/App.css:1874).
10. **borders/type** (canvas nodes): native nodes are about 220px wide with a solid edge-colour border, a sentence-case title ("Start") on a flat kind-tinted header (dark red for the trigger) with no rule under it, no kind icon, and pin labels without types. Web nodes are 13.2rem on `--panel` with `--ring` and r-md; the 32px header is uppercase with a kind icon, a 2px `--cyan` bottom rule and a `color-mix` 28% kind fill; pins show their type in mono ("event string", red mono "failure"). Hover `--border-bright`, selected a 2px `--cyan` ring plus 16px glow (from CSS). The web canvas also has its zoom/fit buttons and auto layout / types chips inside the canvas; native has a separate `− 100% + fit Auto layout` button row above it. Target: `.wf-node` (frontend/src/App.css:1955), `.wf-node:hover` (frontend/src/App.css:1966), `.wf-node.selected` (frontend/src/App.css:1970), `.wf-node-head` (frontend/src/App.css:2026).
11. **type** (heading): native project title is about 20px regular. Web h1 is 1.5rem/600 `--text-h`, with a muted "no description — click to add" line that native lacks. Target: `h1, h2` (frontend/src/index.css:176), `.project-heading` (frontend/src/App.css:1286).

Light spot-check: `light/artifacts--canvas-*` shows the same gaps: native node headers take pale kind tints (pink trigger, pale blue cli) and solid blue-grey borders on palette items, tabs and buttons, much heavier than web's light chips (tint, no outline). Web's light canvas uses pale kind fills (`--wf-trigger` #d6dcf0, frontend/src/themes.css:41) and `--wf-run` #b8aef8 (frontend/src/themes.css:55).

## Files

Not audited here: the native Files tab is still being built (phase 9, tasks
2919-2926). Audited later by 9P13.

## Git

Not audited here: the native Git tab is a placeholder (phase 9). Audited
later by 9P13.

## Terminal

Not audited here: the native Terminal is a placeholder (phase 9). Audited
later by 9P13.
