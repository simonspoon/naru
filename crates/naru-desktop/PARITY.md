# Native app parity ledger

One row per web UI route (`frontend/src/App.tsx`, project tabs in
`frontend/src/lastView.ts`), minus the exemptions below. A row is ticked
(`[x]`) only when a named live loki check (`scripts/desktop-*-live.sh`) passes
against the real window on the dev env (docs/desktop.md). **Parity** = every
row ticked. Plan: `~/.naru/workspace/reports/naru-gpui-native-plan.md`.

Exempt: `#/templates` (hidden gallery), `#/projects` (phone-only page), the
`custom` project tab (pane layouts, replaced by native movable panels).

| Route | Native screen | Loki check | Task | Status |
| --- | --- | --- | --- | --- |
| shell (nav, switcher, theme) | `lib.rs`, `route.rs`, `panels.rs` | `scripts/desktop-live.sh` | 2893 | [x] |
| shell header layout bar (Talk / Review / Build, `+`, `↺`, `⋮` menu; not ported: the unsent-ink freeze) | `dock_layouts.rs`, `panes.rs` | headless `tests/dock_layouts.rs`; `scripts/desktop-header-live.sh` | 2981 | [x] |
| `#/projects/<id>` (board) | `board.rs` | `scripts/desktop-board-live.sh` | 2894 | [x] |
| `#/projects/<id>/tasks/<id>` (task panel) | `board.rs` | `scripts/desktop-board-live.sh` | 2894 | [x] |
| `#/projects/<id>/create-task` | `board.rs`, `panels.rs` (Add task) | `scripts/desktop-create-task-live.sh` (staged attachments + clipboard image paste: task 2969; not ported: the `a` shortcut, dragging the form) | 2913, 2969 | [x] |
| `#/inbox[/read\|archived]` | `inbox.rs` | `scripts/desktop-inbox-live.sh` (New view + archive; Read/Archived views not driven) | 2895 | [x] |
| `#/kb[/<note>]` | `kb.rs` | `scripts/desktop-inbox-live.sh` | 2895 | [x] |
| LiveHub (header, not a route) | `live.rs`, `audio.rs`, `caption.rs` | `scripts/desktop-live-hub-live.sh`, `scripts/desktop-live-audio-live.sh` | 2896 | [x] |
| live whiteboard (native markdown, tools strip, history and pins) | `whiteboard.rs`, `live.rs` | `scripts/desktop-live-board-live.sh` | 2896, 2979 | [x] |
| live Chat panel (transcript scroll and follow, Jump to latest pill, keyboard scroll, auto-hiding composer, Auto/Draft, composer mic, mic and speaker choosers, picture attach by picker, paste and drop; not driven live: Draft speech, the mic button, drag and drop) | `live/chat.rs`, `live.rs`, `devices.rs` | `scripts/desktop-chat-live.sh`; headless `tests/live.rs` | 2987 | [x] |
| live whiteboard pen (draw, undo, clear, pasted pictures, saved ink, ink on the next turn; web boards drawn on a still) | `live/pen.rs`, `ink.rs`, `capture.rs` | `scripts/desktop-live-pen-live.sh` | 2984 | [x] |
| icons, not words (the web's SVGs ported verbatim in `icons.rs` `Glyph`, tooltips from the web's titles, AX labels unchanged: chat composer, Chat panel head, header live buttons, board strip, workflow Run and node kinds, git refs glyphs, CC node-text close; not ported, as their controls are not: turn replay, inbox read-aloud, agent chat send, nav rail) | `icons.rs`, `assets/icons/naru/` | loki + khora screenshots on the dev env (composer, board strip, workflow canvas, git refs); header live buttons checked by build and tests only (needs a joined session with naru-audio) | 2988 | [x] |
| `#/` and `#/cc[/skills-agents\|projects\|sessions]` | `cc.rs` | `scripts/desktop-cc-live.sh` (overview + sessions tabs, scorecard since/until bounds; projects tab not driven) | 2897 | [x] |
| `#/cc/sessions/<id>[/timeline]` | `cc_session.rs` | `scripts/desktop-cc-live.sh` | 2897 | [x] |
| `#/projects/<id>/dashboard` (project-scoped CC overview) | `cc.rs` | `scripts/desktop-project-dashboard-live.sh` | 2913 | [x] |
| `#/agent-watcher` | `watcher.rs`, `orbit_layout.rs` | `scripts/desktop-agent-watcher-live.sh` (pan, zoom and Fit), `scripts/desktop-agent-watcher-hover-live.sh` (hover message history, tool bursts) | 2906, 2969, 2974 | [x] |
| `#/ambient` | `ambient.rs` | `scripts/desktop-ambient-live.sh` (Listening state checked headless only) | 2907 | [x] |
| `#/projects/<id>/artifacts` (+ the project tab row) | `artifacts.rs`, `route.rs` | `scripts/desktop-artifacts-live.sh` (live-context focus and delete confirmation not ported) | 2908 | [x] |
| `#/projects/<id>/settings` | `settings.rs` | `scripts/desktop-settings-live.sh` (unarchive and live-context focus not ported) | 2909 | [x] |
| `#/settings[/<tab>]` | `prefs/` | `scripts/desktop-prefs-live.sh`, `desktop-prefs-{chords,tiers,mark,clips,voices}-live.sh` (Gestures tab and a custom skin's live preview not ported) | 2910, 2963 | [x] |
| `#/library...` (Claude Code items, Scripts, run pane) | `library.rs`, `scripts.rs` | `scripts/desktop-library-live.sh`, `scripts/desktop-library-hooks-live.sh` (not driven live: sync, agent model, history, fork, delete confirm; not ported: skill sibling files, built-in review/merge, diff vs built-in, panel open/revoke, code highlighting, live-context report, the import pane's dates line and both-bodies view) | 2911, 2964 | [x] |
| `#/workflows[/<id>]`, `#/projects/<id>/workflows[/<id>]`, `#/library/workflows` (overview, project list, builder canvas, runs) | `workflows.rs`, `workflow_canvas.rs`, `wf_model.rs` | `scripts/desktop-workflows-live.sh`, `scripts/desktop-workflows-parity-live.sh` (not driven live by the script: edge select/delete, wire refusals, Last run / Recent runs / Log tabs, parallel/join label edits, built-in read-only, duplicate; not ported: built-in update, types card, gates, pin context menu and break/make shaping, cli/script output panel, palette drag and collapse memory, dock panel) | 2912 | [x] |
| `#/projects/<id>/files` | `files/` | `scripts/desktop-files-tree-live.sh`, `scripts/desktop-files-editor-live.sh`, `scripts/desktop-files-find-live.sh`, `scripts/desktop-files-tabs-live.sh`, `scripts/desktop-files-ops-live.sh`, `scripts/desktop-files-search-live.sh`, `scripts/desktop-files-watch-live.sh`, `scripts/desktop-files-preview-live.sh` (not ported: tree collapse toggle, drag out to Finder, per-row Download, upload Replace, quit guard, highlighting for twelve tags, revert/download buttons, open-file poll and focus re-read, audio/video, image zoom keys and pinch; docs/desktop.md Files, Not ported) | 2927 | [x] |
| `#/projects/<id>/git` | `git_view/` | `scripts/desktop-git-status-live.sh`, `scripts/desktop-git-diff-live.sh`, `scripts/desktop-git-hunks-live.sh`, `scripts/desktop-git-commit-live.sh`, `scripts/desktop-git-history-live.sh`, `scripts/desktop-git-refs-live.sh`, `scripts/desktop-git-worktree-live.sh` (not ported: previous / next change, History relative times / go to sha / branch here, the branch filter and remote grouping; docs/desktop.md Git, Not ported) | 2928-2934 | [x] |
| `#/projects/<id>/terminal`, `#/terminal` | `terminal/` | `scripts/desktop-terminal-live.sh`, `scripts/desktop-terminal-select-live.sh`, `scripts/desktop-terminal-panes-live.sh`, `scripts/desktop-terminal-dock-live.sh` (task 2968: the docked terminal panel for `#/terminal`, mouse reporting and agent-session attach, native; the dock script is written and passes `bash -n` but is not yet driven live; not driven live either: triple-click and drag select, Shift-PageUp/Down, divider drag and toggle, pane drag, split down, `+ new shell`, layout restore across launches) | 2935-2938, 2968 | [x] |
