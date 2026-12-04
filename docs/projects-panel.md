# Projects panel (naru task 2808)

A dock panel (`projects`, label **Projects**) listing only projects, as the
indented parent / sub-project tree, each row with four task counts. It sits
in the Panels list, the header `⋯` menu and the palette. It started as a companion to the
left sidebar, which naru task 3173 removed: it is now the project tree. Starts
closed in every preset; open it from the Panels list, the header `⋯` menu, or the palette's **Projects**
row (`#/projects`, a verb like `#/agent-watcher`: docked it reveals the panel
and puts the hash back; on the phone tier it is a page).

## A row

- The name, then **Back / Queue / Run / Done**: the project's tasks in
  `backlog`, `todo`, `in_progress` and `done` (subtasks included; cancelled
  not shown). Zeros are faded.
- After the name, the project's **id** (`#12`, muted) so it can be named by
  number, and, when the project's `local_path` repo has an `origin`, an amber
  **↑N** pill: N commits on its default branch not on `origin/<branch>` (what
  still needs pushing / deploying; naru task 3186). Zero, no repo or no
  origin show nothing.
- Between the id and the **↑N** pill, for a live (not archived) project whose `local_path` is a git
  checkout, its **branch** (muted mono, cut with an ellipsis past 9rem) and an
  amber **±N** when N paths are changed, untracked or conflicted (naru task
  3174), as the header chip shows for the open project. No checkout, no row
  text.
- **Long names** wrap to two lines (then an ellipsis); the indent is 0.9rem a
  level and the narrow count columns 2.1rem, so the name keeps its room. A name
  still clipped shows in full in a tooltip (`projects-panel-tip`, fixed so the
  row's overflow can't clip it) on hover and on keyboard focus; one that fits
  shows none (naru task 2809).
- **Counts on parents.** An open parent shows only its own counts (its
  children are on screen with theirs). A collapsed parent shows its own plus
  every descendant the panel lists, in italics, so collapsing never hides
  work. A hidden archived child adds nothing.
- **Running**: an amber pulse and dot when the shown `in_progress` count is
  above zero (for a collapsed parent, anything running under it).
- **Needs you**: a red pill (a red "!" when the panel is under 480px wide) when the shown counts hold an open `naru ask`
  question (kind `question`, status `open`, on one of its tasks; a question
  with no task belongs to no project) or a **bounced** task: one sitting in
  `backlog` whose newest status change was `in_progress` → `backlog`. Back to
  `todo` from `in_progress` is a retry and does not count.
- Click opens the project exactly as the palette does
  (`location.hash = projectHref(id)`, the project's remembered tab). The caret
  expands / collapses; the star pins / unpins.

## New project, and what the sidebar tree had that this does not

A **+ New project** button beside the filter opens the same create form as the
palette's command (naru task 3173). Gaps against the removed sidebar tree, not
built: no drag to **reorder or re-parent** (a project's `sort_order` and parent
are still editable from its Settings tab and `naru project update`). The
per-row git line came back in naru task 3174 (see A row).

## Sections, filter, archived

- **Pinned and recent** (above **All projects**): pinned projects in pin order,
  then up to three recently opened ones not pinned (`recentProjects.ts`, the
  open project first). No caret; a parent's counts follow its tree row (rolled
  up while collapsed there). Hidden while filtering.
- **Filter**: case-insensitive substring on the name; matches are shown with
  their ancestors for context, all expanded, own counts.
- **Show archived** (the footer switch, with "N hidden" while off): archived
  projects and anything under one are left out unless it is on; then they are
  listed in place, muted and italic. A row whose own project is archived has
  an **Unarchive** button (naru task 3208) that restores it and refetches the
  project list; a failure shows above the tree.

Pins, collapsed parents and the switch are per browser (localStorage keys
`naru-projects-panel-pinned`, `-collapsed`, `-archived`), like the recents.

## Keyboard

Tab reaches the filter, then the tree (one tab stop, roving focus), then the
switch. In the tree: ↑/↓ (or k/j) move, ← collapses or goes to the parent,
→ expands or goes to the first child, Enter or Space opens, `p` pins, `/`
goes to the filter, Home/End. In the filter: ↓ to the first row, Enter opens
the first row, Escape clears. Handled keys stop propagating, so the spatial nav
never sees them.

## Data

`GET /api/projects/counts` (`Store::project_counts`, `ProjectCounts`): one row
per project, archived included, with `backlog`, `todo`, `in_progress`, `done`,
`questions` and `bounced` for the project's own tasks. The panel polls it every
5 s, only while shown (a hidden panel renders nothing); the project list is
App's existing poll. Until the first counts fetch lands the cells are blank
(never a false 0); a failed fetch shows "Counts unavailable" above the list. Roll-ups are client-side (`projectsPanel.ts`, pure, with
vitest coverage). No CLI command: `naru task list`, `naru ask list` already
answer these per project.

`GET /api/projects/ahead` (`git::origin_ahead_of`, `ProjectAhead`): for each
project whose `local_path` is a folder, `{project_id, branch, ahead}`, where
`branch` is the one `refs/remotes/origin/HEAD` names, else `main`, else
`master` (it must exist locally and on origin) and `ahead` is
`git rev-list --count origin/<branch>..<branch>`. Refs only, as of the last
fetch: Naru never fetches. Projects with no repo, no origin or no such branch
are left out. The git calls run on up to eight threads, uncached; the panel
asks each time it opens (a hidden panel is unmounted), when the window
regains focus, and on its **↻** button beside the filter, never on a timer.

Separately from **↑N**, the branch and **±N** come from `GET /api/git-status` (`ProjectGitStatus`),
which App already polls every 10 s for the header chip and the status dots;
the panel takes App's rows as a prop and makes no request of its own. The
server caches each folder's `git status` for a short TTL, so the row adds no
git calls. A failed poll keeps the last rows (`useFetch`).
